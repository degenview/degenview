use super::*;
use crate::service::llm::mock::{MockProvider, Scripted};
use degenview_doji::chat::{Image, Message, ToolResult};
use serde_json::json;
use std::sync::Arc;

fn conversation(with_picture: bool) -> Conversation {
    let call = ToolCall {
        id: "t1".to_owned(),
        name: "degenview_get_chart_snapshot".to_owned(),
        input: json!({"chart_id": "2"}),
    };
    let mut result = ToolResult {
        id: "t1".to_owned(),
        content: "snapshot".to_owned(),
        images: Vec::new(),
        is_error: false,
    };
    if with_picture {
        result.images.push(Image {
            media_type: "image/png".to_owned(),
            data: "QUJD".to_owned(),
        });
    }
    Conversation {
        messages: vec![
            Message::user("look at the chart"),
            Message::assistant("Looking.", &[call]),
            Message::tool_results(vec![result]),
        ],
    }
}

fn spec() -> ToolSpec {
    ToolSpec {
        name: "degenview_list_charts".to_owned(),
        description: "Lists charts.".to_owned(),
        input_schema: json!({"type": "object"}),
    }
}

/// The mock, kept by the test while the model owns a handle on it, so it can read what was sent.
struct Shared(Arc<MockProvider>);

impl LlmProvider for Shared {
    fn stream_chat(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<crate::service::llm::Done, LlmError> {
        self.0.stream_chat(request, cancel, on_text)
    }

    fn stream_turn(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<crate::service::llm::TurnReply, LlmError> {
        self.0.stream_turn(request, cancel, on_text)
    }

    fn stream_turn_keeping(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<
        (
            crate::service::llm::TurnReply,
            Option<crate::service::llm::ProviderData>,
        ),
        LlmError,
    > {
        self.0.stream_turn_keeping(request, cancel, on_text)
    }

    fn list_models(&self) -> Result<Vec<String>, LlmError> {
        self.0.list_models()
    }
}

fn model(
    kind: ProviderKind,
    turns: Vec<Result<Scripted, LlmError>>,
) -> (ApiModel, Arc<MockProvider>) {
    let provider = Arc::new(MockProvider::turns(turns));
    let model = ApiModel::new(Box::new(Shared(provider.clone())), "m-1".to_owned(), kind);
    (model, provider)
}

#[test]
fn a_turn_sends_the_conversation_the_tools_and_the_system_prompt() {
    let (model, seen) = model(
        ProviderKind::Anthropic,
        vec![Ok(Scripted::say("Two charts."))],
    );
    let mut heard = String::new();
    let reply = model
        .turn(
            "You are Doji.",
            &conversation(true),
            &[spec()],
            &AtomicBool::new(false),
            &mut |piece| heard.push_str(piece),
        )
        .unwrap();
    assert_eq!(reply.text, "Two charts.");
    assert_eq!(reply.stop, Stop::End);
    assert_eq!(heard, "Two charts.");
    let requests = seen.requests.lock().unwrap();
    let request = &requests[0];
    assert_eq!(request.model, "m-1");
    assert_eq!(request.system, "You are Doji.");
    assert_eq!(request.tools.len(), 1);
    assert_eq!(request.tools[0].name, "degenview_list_charts");
    assert_eq!(request.tools[0].schema, json!({"type": "object"}));
    // user, the assistant's call, the answer
    assert_eq!(request.messages.len(), 3);
    assert_eq!(request.messages[0].content, "look at the chart");
    assert_eq!(request.messages[1].tool_calls[0].id, "t1");
    assert_eq!(
        request.messages[1].tool_calls[0].input,
        json!({"chart_id": "2"})
    );
    let answer = &request.messages[2].tool_results[0];
    assert_eq!(answer.id, "t1");
    assert_eq!(answer.images.len(), 1);
}

#[test]
fn a_server_of_the_users_own_gets_no_pictures_and_the_model_is_told() {
    let (model, seen) = model(ProviderKind::Compatible, vec![Ok(Scripted::say("ok"))]);
    model
        .turn(
            "s",
            &conversation(true),
            &[],
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let requests = seen.requests.lock().unwrap();
    let answer = &requests[0].messages[2].tool_results[0];
    assert!(answer.images.is_empty());
    assert!(answer.content.contains("picture"), "{}", answer.content);
}

#[test]
fn a_call_comes_back_with_its_arguments_and_the_turn_says_it_wants_the_answer() {
    let (model, _) = model(
        ProviderKind::OpenAi,
        vec![Ok(Scripted::call(
            "c1",
            "degenview_list_charts",
            json!({"workspace_id": "1"}),
        ))],
    );
    let reply = model
        .turn(
            "s",
            &conversation(false),
            &[spec()],
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(reply.stop, Stop::ToolUse);
    assert_eq!(reply.calls.len(), 1);
    assert_eq!(reply.calls[0].input, json!({"workspace_id": "1"}));
}

fn detailed(model: &ApiModel, conversation: &Conversation) -> Turn {
    model
        .turn_detailed(
            "s",
            conversation,
            &[spec()],
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap()
}

#[test]
fn a_call_whose_arguments_were_not_an_object_keeps_an_empty_one_and_says_why() {
    let mut turn = Scripted::call("c1", "degenview_list_charts", json!({}));
    turn.calls[0].malformed = Some("not an object".to_owned());
    let (model, _) = model(ProviderKind::OpenAi, vec![Ok(turn)]);
    let turn = detailed(&model, &conversation(false));
    // Stored and replayed as it is, so it must be something every provider takes.
    assert_eq!(turn.reply.calls[0].input, json!({}));
    assert_eq!(
        turn.malformed,
        vec![Malformed {
            id: "c1".to_owned(),
            why: "not an object".to_owned()
        }]
    );
}

#[test]
fn the_providers_data_comes_with_the_turn_and_goes_back_with_it() {
    let data = crate::service::llm::ProviderData {
        source: "s".to_owned(),
        this_turn_only: true,
        data: json!([{"type": "thinking"}]),
    };
    let mut scripted = Scripted::say("ok");
    scripted.data = Some(data.clone());
    let (model, seen) = model(ProviderKind::Anthropic, vec![Ok(scripted)]);
    let mut chat = conversation(false);
    chat.messages[1].provider = Some(data.clone());
    assert_eq!(detailed(&model, &chat).provider, Some(data.clone()));
    assert_eq!(
        seen.requests.lock().unwrap()[0].messages[1].provider,
        Some(data)
    );
}

#[test]
fn a_refusal_is_a_turn_of_its_own_kind() {
    let (model, _) = model(
        ProviderKind::Anthropic,
        vec![Err(LlmError::Refused("cyber".to_owned()))],
    );
    let turn = detailed(&model, &conversation(false));
    assert_eq!(turn.reply.stop, Stop::Refused);
    assert!(turn.reply.text.contains("cyber"), "{}", turn.reply.text);
    assert!(turn.reply.calls.is_empty());
}

#[test]
fn a_long_chat_is_cut_before_it_is_sent() {
    let (model, seen) = model(ProviderKind::OpenAi, vec![Ok(Scripted::say("ok"))]);
    let mut chat = Conversation::default();
    chat.push(Message::user("go"));
    for n in 0..10 {
        let call = ToolCall {
            id: format!("c{n}"),
            name: "degenview_get_candles".to_owned(),
            input: json!({}),
        };
        chat.push(Message::assistant("", std::slice::from_ref(&call)));
        chat.push(Message::tool_results(vec![ToolResult {
            id: call.id,
            content: "x".repeat(60_000),
            images: Vec::new(),
            is_error: false,
        }]));
    }
    detailed(&model, &chat);
    let requests = seen.requests.lock().unwrap();
    let answers: Vec<&str> = requests[0]
        .messages
        .iter()
        .flat_map(|m| &m.tool_results)
        .map(|r| r.content.as_str())
        .collect();
    assert_eq!(answers.len(), 10);
    assert_eq!(answers[0], degenview_doji::chat::REMOVED_RESULT);
    assert_eq!(answers[9].len(), 60_000);
}

#[test]
fn errors_read_as_a_person_would_and_a_stop_is_a_stop() {
    let (model, _) = model(
        ProviderKind::Anthropic,
        vec![
            Err(LlmError::Auth {
                message: "invalid x-api-key".to_owned(),
                request_id: Some("req_1".to_owned()),
            }),
            Err(LlmError::Cancelled),
        ],
    );
    let ask = || {
        model.turn(
            "s",
            &conversation(false),
            &[],
            &AtomicBool::new(false),
            &mut |_| {},
        )
    };
    let ModelError::Failed(text) = ask().unwrap_err() else {
        panic!("not a failure");
    };
    assert!(text.contains("The API key was rejected"), "{text}");
    assert!(text.contains("req_1"), "{text}");
    assert_eq!(ask().unwrap_err(), ModelError::Cancelled);
}

#[test]
fn a_reply_cut_by_the_token_limit_is_one() {
    let mut turn = Scripted::say("and then");
    turn.truncated = true;
    let (model, _) = model(ProviderKind::OpenAi, vec![Ok(turn)]);
    let reply = model
        .turn(
            "s",
            &conversation(false),
            &[],
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(reply.stop, Stop::MaxTokens);
}
