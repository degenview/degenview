use super::*;
use crate::service::llm::{ChatMessage, ToolImage, ToolResult, ToolSpec};

fn request() -> ChatRequest {
    ChatRequest {
        model: "gpt-5".to_owned(),
        system: "sys".to_owned(),
        messages: vec![ChatMessage::user("hi"), ChatMessage::assistant("yo")],
        max_tokens: 100,
        tools: Vec::new(),
    }
}

fn feed(decoder: &mut ResponsesDecoder, data: &str) -> Result<Step, LlmError> {
    decoder.feed(&Event {
        name: None,
        data: data.to_owned(),
    })
}

fn body(request: &ChatRequest) -> Value {
    let wire = build("https://api.openai.com/v1/", Some("k"), request);
    assert_eq!(wire.url, "https://api.openai.com/v1/responses");
    assert!(
        wire.headers
            .contains(&("authorization".into(), "Bearer k".into()))
    );
    serde_json::from_slice(&wire.body).unwrap()
}

#[test]
fn the_request_is_a_stateless_stream_with_the_system_prompt_as_instructions() {
    let body = body(&request());
    assert_eq!(body["instructions"], "sys");
    assert_eq!(body["stream"], true);
    assert_eq!(body["store"], false);
    assert_eq!(body["max_output_tokens"], 100);
    assert_eq!(body["input"][0], json!({"role": "user", "content": "hi"}));
    assert_eq!(body["input"][1]["role"], "assistant");
    // No `reasoning_effort` and no chat-completions fields: that is what the endpoint refused.
    assert!(body.get("reasoning_effort").is_none());
    assert!(body.get("messages").is_none() && body.get("max_completion_tokens").is_none());
    assert!(body.get("tools").is_none());
}

#[test]
fn tools_are_flat_functions_and_calls_and_answers_are_items() {
    let mut request = request();
    request.tools = vec![ToolSpec {
        name: "list".to_owned(),
        description: "d".to_owned(),
        schema: json!({"type": "object"}),
    }];
    request.messages = vec![
        ChatMessage::user("go"),
        ChatMessage {
            role: Role::Assistant,
            content: "Looking.".to_owned(),
            tool_calls: vec![ToolCall {
                id: "c1".to_owned(),
                name: "list".to_owned(),
                input: json!({"a": 1}),
                malformed: None,
            }],
            tool_results: Vec::new(),
            provider: None,
        },
        ChatMessage {
            role: Role::User,
            content: String::new(),
            tool_calls: Vec::new(),
            tool_results: vec![ToolResult {
                id: "c1".to_owned(),
                content: "boom".to_owned(),
                is_error: true,
                images: vec![ToolImage {
                    media_type: "image/png".to_owned(),
                    data: "AAAA".to_owned(),
                }],
            }],
            provider: None,
        },
    ];
    let body = body(&request);
    assert_eq!(
        body["tools"][0],
        json!({"type": "function", "name": "list", "description": "d",
               "parameters": {"type": "object"}})
    );
    let input = body["input"].as_array().unwrap();
    assert_eq!(
        input[1],
        json!({"role": "assistant", "content": "Looking."})
    );
    assert_eq!(
        input[2],
        json!({"type": "function_call", "call_id": "c1", "name": "list", "arguments": "{\"a\":1}"})
    );
    assert_eq!(
        input[3],
        json!({"type": "function_call_output", "call_id": "c1", "output": "Error: boom"})
    );
    assert_eq!(input[4]["content"][1]["type"], "input_image");
    assert_eq!(
        input[4]["content"][1]["image_url"],
        "data:image/png;base64,AAAA"
    );
}

#[test]
fn a_call_without_words_adds_no_empty_assistant_message() {
    let mut request = request();
    request.messages = vec![ChatMessage {
        role: Role::Assistant,
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c".to_owned(),
            name: "t".to_owned(),
            input: json!({}),
            malformed: None,
        }],
        tool_results: Vec::new(),
        provider: None,
    }];
    let body = body(&request);
    assert_eq!(body["input"].as_array().unwrap().len(), 1);
    assert_eq!(body["input"][0]["type"], "function_call");
}

#[test]
fn text_deltas_stream_and_completed_ends_the_reply() {
    let mut decoder = ResponsesDecoder::default();
    let delta = r#"{"type":"response.output_text.delta","delta":"Hel"}"#;
    assert!(matches!(feed(&mut decoder, delta), Ok(Step::Text(text)) if text == "Hel"));
    let created = r#"{"type":"response.created","response":{}}"#;
    assert!(matches!(feed(&mut decoder, created), Ok(Step::Skip)));
    assert_eq!(decoder.finished(), None);
    let done = r#"{"type":"response.completed","response":{"status":"completed"}}"#;
    assert!(matches!(feed(&mut decoder, done), Ok(Step::End)));
    assert_eq!(decoder.finished(), Some(false));
}

#[test]
fn a_call_is_built_from_its_item_and_its_argument_deltas() {
    let mut decoder = ResponsesDecoder::default();
    for chunk in [
        r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"call_9","name":"degenview_list_charts","arguments":""}}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"workspace"}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":1,"delta":"_id\":\"1\"}"}"#,
        r#"{"type":"response.completed","response":{}}"#,
    ] {
        feed(&mut decoder, chunk).unwrap();
    }
    let calls = decoder.take_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].id.as_str(), calls[0].name.as_str()),
        ("call_9", "degenview_list_charts")
    );
    assert_eq!(calls[0].input, json!({"workspace_id": "1"}));
}

#[test]
fn the_finished_item_has_the_last_word_on_the_arguments_and_calls_keep_their_order() {
    let mut decoder = ResponsesDecoder::default();
    for chunk in [
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","call_id":"a","name":"one","arguments":""}}"#,
        r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"b","name":"two","arguments":""}}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"x\":"}"#,
        r#"{"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","call_id":"b","name":"two","arguments":"{\"x\":2}"}}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"message","content":[]}}"#,
        r#"{"type":"response.completed","response":{}}"#,
    ] {
        feed(&mut decoder, chunk).unwrap();
    }
    let calls = decoder.take_calls();
    assert_eq!(
        calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert_eq!(calls[1].input, json!({"x": 2}));
}

#[test]
fn an_incomplete_reply_is_truncated_only_at_the_token_limit() {
    let mut decoder = ResponsesDecoder::default();
    let cut = r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}"#;
    assert!(matches!(feed(&mut decoder, cut), Ok(Step::End)));
    assert_eq!(decoder.finished(), Some(true));
    let mut decoder = ResponsesDecoder::default();
    let filtered = r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"content_filter"}}}"#;
    assert_eq!(
        feed(&mut decoder, filtered).err(),
        Some(LlmError::Refused("content_filter".to_owned()))
    );
}

#[test]
fn failures_are_the_providers_words() {
    let mut decoder = ResponsesDecoder::default();
    let failed = r#"{"type":"response.failed","response":{"error":{"message":"overloaded"}}}"#;
    assert!(feed(&mut decoder, failed).is_err());
    let error = r#"{"type":"error","message":"bad"}"#;
    assert!(feed(&mut decoder, error).is_err());
}

const REASONED: &str = r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[],"encrypted_content":"SECRET"}}"#;
const CALLED: &str = r#"{"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"c1","name":"list","arguments":"{}"}}"#;
const COMPLETED: &str = r#"{"type":"response.completed","response":{}}"#;

fn data_of(chunks: &[&str]) -> Option<Value> {
    let mut decoder = ResponsesDecoder::default();
    for chunk in chunks {
        feed(&mut decoder, chunk).unwrap();
    }
    decoder.take_data()
}

#[test]
fn reasoning_goes_back_with_its_call_in_the_order_it_came() {
    let data = data_of(&[REASONED, CALLED, COMPLETED]).unwrap();
    assert_eq!(data[0]["encrypted_content"], "SECRET");
    assert_eq!(data[1]["type"], "function_call");
    let mut request = request();
    request.messages = vec![
        ChatMessage::user("go"),
        ChatMessage::assistant_calling(
            "",
            vec![ToolCall {
                id: "c1".to_owned(),
                name: "list".to_owned(),
                input: json!({}),
                malformed: None,
            }],
        )
        .with_provider(Some(crate::service::llm::ProviderData {
            source: "s".to_owned(),
            this_turn_only: false,
            data: data.clone(),
        })),
    ];
    let body = body(&request);
    assert_eq!(body["input"][1], data[0]);
    assert_eq!(body["input"][2], data[1]);
    assert_eq!(body["input"].as_array().unwrap().len(), 3);
}

#[test]
fn items_that_cannot_go_back_are_not_kept() {
    // Without the encrypted form there is nothing stored on their side to refer to.
    let bare = r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[]}}"#;
    assert_eq!(data_of(&[bare, CALLED, COMPLETED]), None);
    // Nothing to keep for a model that does not reason.
    assert_eq!(data_of(&[CALLED, COMPLETED]), None);
    // A cut reply's call is not run.
    let cut = r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}"#;
    assert_eq!(data_of(&[REASONED, CALLED, cut]), None);
}
