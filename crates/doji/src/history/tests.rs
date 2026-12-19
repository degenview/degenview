use super::*;
use crate::chat::{Image, Message, ToolCall, ToolResult};
use serde_json::json;

fn chat(question: &str) -> Conversation {
    Conversation {
        messages: vec![Message::user(question), Message::assistant("answer", &[])],
    }
}

#[test]
fn chats_come_back_newest_first_and_an_update_replaces() {
    let mut history = History::default();
    history.put("a", &chat("first"), 10);
    history.put("b", &chat("second"), 20);
    history.put("a", &chat("first, again"), 30);
    let ids: Vec<&str> = history.chats().iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(history.get("a").unwrap().title, "first, again");
}

#[test]
fn the_oldest_chats_go_past_the_cap() {
    let mut history = History::default();
    for n in 0..MAX_CHATS + 5 {
        history.put(&format!("c{n}"), &chat("q"), n as i64);
    }
    assert_eq!(history.chats().len(), MAX_CHATS);
    assert!(history.get("c0").is_none());
    assert!(history.get(&format!("c{}", MAX_CHATS + 4)).is_some());
}

#[test]
fn an_empty_chat_is_not_kept() {
    let mut history = History::default();
    history.put("a", &Conversation::default(), 1);
    assert!(history.chats().is_empty());
}

#[test]
fn a_long_chat_is_cut_to_its_cap_and_keeps_its_last_exchange() {
    let mut messages = Vec::new();
    for n in 0..4 {
        messages.push(Message::user(format!("q{n}")));
        messages.push(Message::assistant(&"w".repeat(MAX_CHAT_BYTES / 3), &[]));
    }
    let mut history = History::default();
    history.put("a", &Conversation { messages }, 1);
    let kept = &history.get("a").unwrap().conversation;
    assert!(kept.messages.len() < 8);
    assert_eq!(kept.messages[kept.messages.len() - 2].text(), "q3");
}

#[test]
fn pictures_are_not_saved() {
    let call = ToolCall {
        id: "t".to_owned(),
        name: "degenview_get_chart_snapshot".to_owned(),
        input: json!({}),
    };
    let mut result = ToolResult {
        id: "t".to_owned(),
        content: "snapshot".to_owned(),
        images: Vec::new(),
        is_error: false,
    };
    result.images.push(Image {
        media_type: "image/png".to_owned(),
        data: "AAAA".to_owned(),
    });
    let conversation = Conversation {
        messages: vec![
            Message::user("look"),
            Message::assistant("", &[call]),
            Message::tool_results(vec![result]),
            Message::assistant("a range", &[]),
        ],
    };
    let mut history = History::default();
    history.put("a", &conversation, 1);
    assert!(!history.save().contains("AAAA"));
}

#[test]
fn what_is_saved_reads_back() {
    let mut history = History::default();
    history.put("a", &chat("hello"), 5);
    assert_eq!(History::load(&history.save()).chats(), history.chats());
}

#[test]
fn a_chat_saved_mid_call_is_repaired_on_load() {
    let call = ToolCall {
        id: "t".to_owned(),
        name: "x".to_owned(),
        input: json!({}),
    };
    let broken = History {
        version: 1,
        chats: vec![Chat {
            id: "a".to_owned(),
            title: "t".to_owned(),
            updated_ms: 1,
            conversation: Conversation {
                messages: vec![Message::user("go"), Message::assistant("", &[call])],
            },
        }],
    };
    let loaded = History::load(&serde_json::to_string(&broken).unwrap());
    assert!(loaded.get("a").unwrap().conversation.is_consistent());
}

#[test]
fn unreadable_or_newer_data_is_an_empty_history() {
    assert!(History::load("").chats().is_empty());
    assert!(History::load("{\"chats\": 3}").chats().is_empty());
    assert!(
        History::load("{\"version\": 99, \"chats\": []}")
            .chats()
            .is_empty()
    );
}

#[test]
fn what_was_of_use_only_during_a_turn_is_not_saved() {
    let data = |this_turn_only| {
        Some(crate::chat::ProviderData {
            source: "s".to_owned(),
            this_turn_only,
            data: json!({"note": if this_turn_only { "turn" } else { "chat" }}),
        })
    };
    let mut conversation = chat("q");
    conversation.messages[1].provider = data(true);
    conversation.push(Message::user("and"));
    conversation.push(Message::assistant("more", &[]).with_provider(data(false)));
    let mut history = History::default();
    history.put("a", &conversation, 1);
    let saved = History::load(&history.save());
    let messages = &saved.get("a").unwrap().conversation.messages;
    assert_eq!(messages[1].provider, None);
    assert_eq!(messages[3].provider, data(false));
}
