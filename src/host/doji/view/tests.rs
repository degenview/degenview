use super::*;
use degenview_doji::chat::{Message, ToolCall, ToolResult};
use serde_json::json;

fn call(id: &str) -> ToolCall {
    ToolCall {
        id: id.to_owned(),
        name: "degenview_list_charts".to_owned(),
        input: json!({"workspace_id": "1"}),
    }
}

fn answer(id: &str, content: &str, is_error: bool) -> ToolResult {
    ToolResult {
        id: id.to_owned(),
        content: content.to_owned(),
        images: Vec::new(),
        is_error,
    }
}

#[test]
fn a_saved_chat_reads_as_what_was_said_and_what_was_called() {
    let chat = Conversation {
        messages: vec![
            Message::user("what is open?"),
            Message::assistant("Let me look.", &[call("a"), call("b")]),
            Message::tool_results(vec![
                answer("a", "{\"charts\": []}\nmore", false),
                answer("b", "PERMISSION_DENIED: turn it on", true),
            ]),
            Message::assistant("Nothing is open.", &[]),
        ],
    };
    let view = View::of(&chat);
    assert_eq!(view.items.len(), 5);
    assert_eq!(view.items[0], Item::User("what is open?".to_owned()));
    assert_eq!(view.items[1], Item::Assistant("Let me look.".to_owned()));
    let Item::Tool(first) = &view.items[2] else {
        panic!("not a step");
    };
    assert_eq!(first.name, "degenview_list_charts");
    assert_eq!(
        first.state,
        StepState::Done {
            ok: true,
            output: "{\"charts\": []}\nmore".to_owned(),
            images: 0
        }
    );
    let Item::Tool(second) = &view.items[3] else {
        panic!("not a step");
    };
    assert!(matches!(&second.state, StepState::Done { ok: false, .. }));
    assert_eq!(
        view.items[4],
        Item::Assistant("Nothing is open.".to_owned())
    );
}

#[test]
fn a_call_id_used_again_later_keeps_its_own_answer() {
    let turn = |content: &str| {
        let call = ToolCall {
            id: "call_0".into(),
            name: "degenview_list_charts".into(),
            input: json!({}),
        };
        [
            Message::assistant("", &[call]),
            Message::tool_results(vec![ToolResult {
                id: "call_0".into(),
                content: content.into(),
                images: Vec::new(),
                is_error: false,
            }]),
        ]
    };
    let mut chat = Conversation::default();
    for message in turn("first").into_iter().chain(turn("second")) {
        chat.push(message);
    }
    let outputs: Vec<String> = View::of(&chat)
        .items
        .into_iter()
        .filter_map(|item| match item {
            Item::Tool(ToolStep {
                state: StepState::Done { output, .. },
                ..
            }) => Some(output),
            _ => None,
        })
        .collect();
    assert_eq!(outputs, ["first", "second"]);
}

#[test]
fn a_declined_question_still_says_so_when_the_chat_is_opened_again() {
    let mut question = Message::user("no");
    question.refused = true;
    let mut chat = Conversation::default();
    chat.push(question);
    assert_eq!(
        View::of(&chat).items,
        [Item::User("no".to_owned()), Item::Notice(Notice::Declined)]
    );
}

#[test]
fn a_run_builds_the_transcript_as_it_reports() {
    let mut view = View::default();
    view.apply(Progress::Text("Let me ".to_owned()));
    view.apply(Progress::Text("look.".to_owned()));
    assert_eq!(view.streaming, "Let me look.");
    view.apply(Progress::Said("Let me look.".to_owned()));
    assert!(view.streaming.is_empty());
    view.apply(Progress::ToolStarted {
        id: "a".to_owned(),
        name: "degenview_list_charts".to_owned(),
        input: "{}".to_owned(),
    });
    assert!(matches!(
        &view.items[1],
        Item::Tool(ToolStep {
            state: StepState::Running,
            ..
        })
    ));
    view.apply(Progress::ToolDone {
        id: "a".to_owned(),
        name: "degenview_list_charts".to_owned(),
        ok: true,
        content: "two charts".to_owned(),
        images: 1,
    });
    assert!(matches!(
        &view.items[1],
        Item::Tool(ToolStep {
            state: StepState::Done {
                ok: true,
                images: 1,
                ..
            },
            ..
        })
    ));
    view.apply(Progress::Text("Two.".to_owned()));
    view.finish(&Ended {
        text: "Two.".to_owned(),
        truncated: false,
        limit: None,
    });
    assert_eq!(view.items.len(), 3);
    assert!(view.streaming.is_empty());
}

#[test]
fn limits_and_cuts_are_noticed() {
    let mut view = View::default();
    view.finish(&Ended {
        text: String::new(),
        truncated: true,
        limit: Some(Limit::Steps),
    });
    assert_eq!(
        view.items,
        [
            Item::Notice(Notice::Truncated),
            Item::Notice(Notice::StepLimit)
        ]
    );
}

#[test]
fn stopping_keeps_what_had_arrived_and_ends_what_was_running() {
    let mut view = View::default();
    view.apply(Progress::ToolStarted {
        id: "a".to_owned(),
        name: "x".to_owned(),
        input: "{}".to_owned(),
    });
    view.apply(Progress::Text("Half of an ans".to_owned()));
    view.end_with(Notice::Stopped);
    assert!(matches!(
        &view.items[0],
        Item::Tool(ToolStep {
            state: StepState::Done { ok: false, .. },
            ..
        })
    ));
    assert_eq!(view.items[1], Item::Assistant("Half of an ans".to_owned()));
    assert_eq!(view.items[2], Item::Notice(Notice::Stopped));
    assert!(view.streaming.is_empty());
}

#[test]
fn a_long_answer_is_cut_for_the_window() {
    let long = "x".repeat(OUTPUT_CHARS + 300);
    let kept = output(&long);
    assert_eq!(kept.chars().count(), OUTPUT_CHARS + 1);
    assert!(kept.ends_with('…'));
    assert_eq!(output("short"), "short");
}
