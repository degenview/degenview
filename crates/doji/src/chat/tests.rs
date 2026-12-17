use super::*;
use serde_json::json;

fn call(id: &str) -> ToolCall {
    ToolCall {
        id: id.to_owned(),
        name: "degenview_list_charts".to_owned(),
        input: json!({}),
    }
}

fn answer(id: &str, content: &str) -> ToolResult {
    ToolResult {
        id: id.to_owned(),
        content: content.to_owned(),
        images: Vec::new(),
        is_error: false,
    }
}

fn exchange(question: &str, size: usize) -> Vec<Message> {
    vec![
        Message::user(question),
        Message::assistant("looking", &[call("t")]),
        Message::tool_results(vec![answer("t", &"x".repeat(size))]),
        Message::assistant("done", &[]),
    ]
}

#[test]
fn the_title_is_the_first_question_on_one_short_line() {
    let mut chat = Conversation::default();
    assert_eq!(chat.title(), "");
    chat.push(Message::user(
        "\n  Mark the support levels on BTCUSDT and then explain which one looks weakest today\nthanks",
    ));
    let title = chat.title();
    assert!(title.ends_with('…'));
    assert!(title.starts_with("Mark the support levels on BTCUSDT"));
    assert!(title.chars().count() <= TITLE_CHARS + 1);
    assert!(!title.contains('\n'));
}

#[test]
fn a_tool_answer_is_not_something_the_user_typed() {
    assert!(Message::user("hi").is_typed());
    assert!(!Message::tool_results(vec![answer("t", "ok")]).is_typed());
    assert!(!Message::assistant("hi", &[]).is_typed());
}

#[test]
fn an_assistant_message_leaves_out_empty_text() {
    let message = Message::assistant("  ", &[call("a")]);
    assert_eq!(message.blocks.len(), 1);
    assert!(matches!(message.blocks[0], Block::ToolUse(_)));
}

#[test]
fn a_call_without_an_answer_is_inconsistent_and_repair_answers_it() {
    let chat = Conversation {
        messages: vec![
            Message::user("go"),
            Message::assistant("", &[call("a"), call("b")]),
            Message::tool_results(vec![answer("a", "ok")]),
        ],
    };
    assert!(!chat.is_consistent());
    let fixed = chat.repaired();
    assert!(fixed.is_consistent());
    // Both answers sit in the one message after the call, in the order the provider needs them.
    assert_eq!(fixed.messages.len(), 3);
    let ids: Vec<&str> = fixed.messages[2]
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::ToolResult(r) => Some(r.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"a") && ids.contains(&"b"));
}

#[test]
fn a_chat_that_ended_on_a_call_gets_a_message_with_the_answer() {
    let chat = Conversation {
        messages: vec![Message::user("go"), Message::assistant("", &[call("a")])],
    };
    let fixed = chat.repaired();
    assert!(fixed.is_consistent());
    assert_eq!(fixed.messages.len(), 3);
    let Block::ToolResult(result) = &fixed.messages[2].blocks[0] else {
        panic!("not an answer");
    };
    assert!(result.is_error);
    assert_eq!(result.content, INTERRUPTED);
}

#[test]
fn an_answer_without_its_call_is_dropped() {
    let chat = Conversation {
        messages: vec![
            Message::user("go"),
            Message::tool_results(vec![answer("gone", "ok")]),
            Message::assistant("fine", &[]),
        ],
    };
    assert!(!chat.is_consistent());
    let fixed = chat.repaired();
    assert!(fixed.is_consistent());
    assert_eq!(fixed.messages.len(), 2);
}

#[test]
fn a_consistent_chat_is_left_alone() {
    let chat = Conversation {
        messages: exchange("hi", 10),
    };
    assert!(chat.is_consistent());
    assert_eq!(chat.repaired(), chat);
}

#[test]
fn trimming_drops_the_oldest_exchanges_whole() {
    let mut messages = exchange("first", 5_000);
    messages.extend(exchange("second", 5_000));
    messages.extend(exchange("third", 100));
    let chat = Conversation { messages };
    // The first alone goes when the rest fits; both go when it does not.
    assert_eq!(chat.trimmed(6_000).messages[0].text(), "second");
    let cut = chat.trimmed(3_000);
    assert!(cut.is_consistent());
    assert_eq!(cut.messages[0].text(), "third");
    // Nothing is cut when it fits.
    assert_eq!(chat.trimmed(1_000_000), chat);
}

#[test]
fn trimming_keeps_the_last_exchange_however_long() {
    let mut messages = exchange("first", 100);
    messages.extend(exchange("second", 50_000));
    let cut = Conversation { messages }.trimmed(1_000);
    assert_eq!(cut.messages[0].text(), "second");
    assert!(cut.is_consistent());
}

#[test]
fn saving_drops_pictures_but_keeps_the_words() {
    let mut result = answer("t", "a chart");
    result.images.push(Image {
        media_type: "image/png".to_owned(),
        data: "AAAA".to_owned(),
    });
    let chat = Conversation {
        messages: vec![
            Message::user("look"),
            Message::assistant("", &[call("t")]),
            Message::tool_results(vec![result]),
        ],
    };
    let saved = chat.without_images();
    let Block::ToolResult(kept) = &saved.messages[2].blocks[0] else {
        panic!("not an answer");
    };
    assert_eq!(kept.content, "a chart");
    assert!(kept.images.is_empty());
    assert!(!serde_json::to_string(&saved).unwrap().contains("AAAA"));
}

#[test]
fn a_conversation_reads_back_as_it_was_written() {
    let chat = Conversation {
        messages: exchange("hi", 3),
    };
    let json = serde_json::to_string(&chat).unwrap();
    assert_eq!(serde_json::from_str::<Conversation>(&json).unwrap(), chat);
}

#[test]
fn the_mode_is_act_until_chosen_and_saved_in_words() {
    assert_eq!(Mode::default(), Mode::Act);
    assert_eq!(serde_json::to_string(&Mode::Ask).unwrap(), "\"ask\"");
    assert_eq!(serde_json::to_string(&Mode::Act).unwrap(), "\"act\"");
}
