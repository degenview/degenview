use super::*;
use crate::chat::{Image, ProviderData, ToolCall, ToolResult};
use serde_json::json;

fn call(id: &str) -> ToolCall {
    ToolCall {
        id: id.to_owned(),
        name: "degenview_get_candles".to_owned(),
        input: json!({}),
    }
}

fn answer(id: &str, size: usize, pictures: usize) -> ToolResult {
    ToolResult {
        id: id.to_owned(),
        content: "x".repeat(size),
        images: (0..pictures)
            .map(|_| Image {
                media_type: "image/png".to_owned(),
                data: "A".repeat(80_000),
            })
            .collect(),
        is_error: false,
    }
}

fn thought(text: &str) -> Option<ProviderData> {
    Some(ProviderData {
        source: "s".to_owned(),
        this_turn_only: true,
        data: json!([{"type": "thinking", "thinking": text}]),
    })
}

/// A call with its answer, the call's turn carrying provider data.
fn step(chat: &mut Conversation, id: &str, size: usize, pictures: usize) {
    chat.push(Message::assistant("", &[call(id)]).with_provider(thought(id)));
    chat.push(Message::tool_results(vec![answer(id, size, pictures)]));
}

fn results(chat: &Conversation) -> Vec<&ToolResult> {
    chat.messages
        .iter()
        .flat_map(|m| &m.blocks)
        .filter_map(|b| match b {
            Block::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn sent_bytes(chat: &Conversation) -> usize {
    results(chat).iter().map(|r| r.content.len()).sum()
}

#[test]
fn a_short_chat_is_sent_as_it_is() {
    let mut chat = Conversation::default();
    chat.push(Message::user("go"));
    step(&mut chat, "a", 5_000, 1);
    assert_eq!(chat.for_sending(), chat);
}

#[test]
fn old_large_results_give_way_and_calls_keep_their_answers() {
    let mut chat = Conversation::default();
    chat.push(Message::user("go"));
    for n in 0..10 {
        step(&mut chat, &format!("c{n}"), 60_000, 0);
    }
    let sent = chat.for_sending();
    assert!(sent.is_consistent());
    assert_eq!(sent.messages.len(), chat.messages.len());
    assert!(sent_bytes(&sent) <= MAX_SENT_BYTES);
    let kept = results(&sent);
    assert_eq!(kept[0].content, REMOVED_RESULT);
    // The newest answer is what the model is about to read.
    assert_eq!(kept[9].content.len(), 60_000);
    // The chat itself is untouched.
    assert_eq!(results(&chat)[0].content.len(), 60_000);
}

#[test]
fn what_is_left_out_stays_out_and_grows_in_lumps() {
    let mut chat = Conversation::default();
    chat.push(Message::user("go"));
    let mut before: Vec<String> = Vec::new();
    let mut changes = 0;
    for n in 0..20 {
        step(&mut chat, &format!("c{n}"), 30_000, 0);
        let sent = chat.for_sending();
        let now: Vec<String> = results(&sent)
            .iter()
            .filter(|r| r.content == REMOVED_RESULT)
            .map(|r| r.id.clone())
            .collect();
        assert!(now.starts_with(&before), "{before:?} then {now:?}");
        changes += usize::from(now != before);
        before = now;
    }
    // 600 KB of answers, 100 KB at a time: a few changes, not one with every call.
    assert!((1..=4).contains(&changes), "{changes}");
}

#[test]
fn only_the_newest_pictures_are_sent() {
    let mut chat = Conversation::default();
    chat.push(Message::user("go"));
    for n in 0..7 {
        step(&mut chat, &format!("c{n}"), 10, 1);
    }
    let sent = chat.for_sending();
    let pictured: Vec<&str> = results(&sent)
        .iter()
        .filter(|r| !r.images.is_empty())
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(pictured, ["c4", "c5", "c6"]);
    assert!(results(&sent)[0].content.ends_with(REMOVED_PICTURE));
}

#[test]
fn whole_old_exchanges_go_when_replacing_results_is_not_enough() {
    let mut chat = Conversation::default();
    for n in 0..6 {
        chat.push(Message::user(format!("q{n} {}", "w".repeat(90_000))));
        step(&mut chat, &format!("c{n}"), 2_000, 0);
        chat.push(Message::assistant("done", &[]));
    }
    let sent = chat.for_sending();
    assert!(sent.is_consistent());
    assert!(sent.messages[0].is_typed());
    assert!(sent.messages.len() < chat.messages.len());
    assert!(
        sent.messages[sent.messages.len() - 4]
            .text()
            .starts_with("q5")
    );
}

#[test]
fn a_declined_exchange_is_kept_and_not_sent() {
    let mut chat = Conversation::default();
    chat.push(Message::user("first"));
    chat.push(Message::assistant("yes", &[]));
    chat.push(Message::user("declined"));
    step(&mut chat, "a", 10, 0);
    chat.refuse_last_exchange();
    chat.push(Message::user("third"));
    let sent = chat.for_sending();
    let texts: Vec<String> = sent.messages.iter().map(Message::text).collect();
    assert_eq!(texts, ["first", "yes", "third"]);
    assert_eq!(chat.messages.len(), 6);
    let back: Conversation = serde_json::from_str(&serde_json::to_string(&chat).unwrap()).unwrap();
    assert_eq!(back.for_sending(), sent);
}

#[test]
fn what_an_older_version_stored_and_providers_refuse_is_mended() {
    let mut broken = call("a");
    broken.input = Value::Null;
    let chat = Conversation {
        messages: vec![
            Message::user("go"),
            Message::assistant("", &[broken]),
            Message::tool_results(vec![answer("a", 1, 0)]),
            // An empty reply, stored before such a message was refused.
            Message::assistant("", &[]),
            Message::user("again"),
        ],
    };
    for mended in [chat.for_sending(), chat.repaired()] {
        assert_eq!(mended.messages.len(), 4);
        let Block::ToolUse(call) = &mended.messages[1].blocks[0] else {
            panic!("no call");
        };
        assert_eq!(call.input, json!({}));
    }
}

#[test]
fn turn_bound_data_goes_back_only_within_its_turn() {
    let mut chat = Conversation::default();
    chat.push(Message::user("first"));
    step(&mut chat, "a", 10, 0);
    chat.push(Message::user("second"));
    step(&mut chat, "b", 10, 0);
    step(&mut chat, "c", 10, 0);
    let sent = chat.for_sending();
    let data: Vec<bool> = sent
        .messages
        .iter()
        .filter(|m| m.role == Role::Assistant)
        .map(|m| m.provider.is_some())
        .collect();
    assert_eq!(data, [false, true, true]);
}

#[test]
fn turn_bound_data_is_left_out_once_what_preceded_it_has_changed() {
    let mut chat = Conversation::default();
    chat.push(Message::user("go"));
    for n in 0..8 {
        step(&mut chat, &format!("c{n}"), 60_000, 0);
    }
    let sent = chat.for_sending();
    let assistants: Vec<&Message> = sent
        .messages
        .iter()
        .filter(|m| m.role == Role::Assistant)
        .collect();
    let kept: Vec<bool> = assistants.iter().map(|m| m.provider.is_some()).collect();
    // An unbroken run up to the latest, and not the whole turn: its first answers are now gone.
    let first = kept.iter().position(|k| *k).expect("the latest is kept");
    assert!(first > 0 && kept[first..].iter().all(|k| *k), "{kept:?}");
    // Each kept turn is preceded by exactly what preceded it when it was made.
    for (at, message) in sent.messages.iter().enumerate() {
        if message.provider.is_some() {
            let then = Conversation {
                messages: chat.messages[..at].to_vec(),
            };
            let strip = |messages: &[Message]| {
                let mut copy = messages.to_vec();
                copy.iter_mut().for_each(|m| m.provider = None);
                copy
            };
            assert_eq!(
                strip(&then.for_sending().messages),
                strip(&sent.messages[..at])
            );
        }
    }
}

#[test]
fn a_dropped_exchange_does_not_count_its_pictures_as_text_removed() {
    let mut chat = Conversation::default();
    for n in 0..2 {
        chat.push(Message::user(format!("q{n}")));
        step(&mut chat, &format!("c{n}"), 10, 40);
    }
    chat.push(Message::user("w".repeat(MAX_SENT_BYTES)));
    chat.push(Message::assistant("done", &[]));
    chat.push(Message::user("last"));
    let sent = chat.for_sending();
    // Forty pictures weigh 400 KB, but pictures are not what is over the budget here.
    assert_eq!(
        sent.messages.last().map(Message::text),
        Some("last".to_owned())
    );
    assert_eq!(sent.messages.len(), 1);
}
