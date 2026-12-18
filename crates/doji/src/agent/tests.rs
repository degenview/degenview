use super::*;
use crate::chat::Block;
use serde_json::json;
use std::cell::RefCell;
use std::collections::VecDeque;

struct Scripted {
    turns: RefCell<VecDeque<Result<Reply, ModelError>>>,
    /// The conversation each turn was asked with.
    asked: RefCell<Vec<Conversation>>,
}

impl Scripted {
    fn new(turns: Vec<Result<Reply, ModelError>>) -> Self {
        Self {
            turns: RefCell::new(turns.into()),
            asked: RefCell::new(Vec::new()),
        }
    }
}

impl Model for Scripted {
    fn turn(
        &self,
        _system: &str,
        conversation: &Conversation,
        _tools: &[ToolSpec],
        _cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError> {
        self.asked.borrow_mut().push(conversation.clone());
        let reply = self
            .turns
            .borrow_mut()
            .pop_front()
            .expect("the model was asked more often than scripted");
        if let Ok(reply) = &reply {
            for word in reply.text.split_inclusive(' ') {
                on_text(word);
            }
        }
        reply
    }
}

fn say(text: &str) -> Result<Reply, ModelError> {
    Ok(Reply {
        text: text.to_owned(),
        calls: Vec::new(),
        stop: Stop::End,
    })
}

fn call(id: &str, name: &str, input: Value) -> ToolCall {
    ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    }
}

fn calling(text: &str, calls: Vec<ToolCall>) -> Result<Reply, ModelError> {
    Ok(Reply {
        text: text.to_owned(),
        calls,
        stop: Stop::ToolUse,
    })
}

struct Tools {
    ran: RefCell<Vec<String>>,
    /// Name that answers with an error.
    fails: Option<&'static str>,
    cancels: Option<&'static AtomicBool>,
}

impl Tools {
    fn new() -> Self {
        Self {
            ran: RefCell::new(Vec::new()),
            fails: None,
            cancels: None,
        }
    }
}

impl ToolHost for Tools {
    fn specs(&self) -> Vec<ToolSpec> {
        Vec::new()
    }

    fn run(&self, call: &ToolCall, _cancel: &AtomicBool) -> ToolOutcome {
        self.ran.borrow_mut().push(call.id.clone());
        if let Some(flag) = self.cancels {
            flag.store(true, Ordering::Relaxed);
        }
        if self.fails == Some(call.name.as_str()) {
            return ToolOutcome::error("PERMISSION_DENIED");
        }
        ToolOutcome {
            content: format!("{} ok", call.name),
            ..ToolOutcome::default()
        }
    }
}

fn start(question: &str) -> Conversation {
    Conversation {
        messages: vec![Message::user(question)],
    }
}

fn go(
    model: &Scripted,
    tools: &Tools,
    chat: &mut Conversation,
    cancel: &AtomicBool,
) -> (Result<Ended, ModelError>, Vec<Progress>) {
    let mut seen = Vec::new();
    let result = run(model, tools, "system", chat, cancel, &mut |p| seen.push(p));
    (result, seen)
}

#[test]
fn it_answers_without_tools() {
    let model = Scripted::new(vec![say("Hello there")]);
    let mut chat = start("hi");
    let (result, seen) = go(&model, &Tools::new(), &mut chat, &AtomicBool::new(false));
    let ended = result.unwrap();
    assert_eq!(ended.text, "Hello there");
    assert_eq!(ended.limit, None);
    assert!(!ended.truncated);
    assert_eq!(chat.messages.len(), 2);
    assert!(chat.is_consistent());
    let streamed: String = seen
        .iter()
        .filter_map(|p| match p {
            Progress::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, "Hello there");
}

#[test]
fn it_runs_tools_until_the_model_is_done() {
    let model = Scripted::new(vec![
        calling(
            "Let me look.",
            vec![call("a", "degenview_list_charts", json!({}))],
        ),
        say("Two charts."),
    ]);
    let tools = Tools::new();
    let mut chat = start("what is open?");
    let (result, seen) = go(&model, &tools, &mut chat, &AtomicBool::new(false));
    assert_eq!(result.unwrap().text, "Two charts.");
    assert_eq!(*tools.ran.borrow(), vec!["a"]);
    // user, assistant + call, answer, assistant
    assert_eq!(chat.messages.len(), 4);
    assert!(chat.is_consistent());
    // The second turn saw the answer.
    let second = &model.asked.borrow()[1];
    assert!(matches!(
        &second.messages[2].blocks[0],
        Block::ToolResult(r) if r.content == "degenview_list_charts ok"
    ));
    let kinds: Vec<&str> = seen
        .iter()
        .map(|p| match p {
            Progress::Text(_) => "text",
            Progress::Said(_) => "said",
            Progress::ToolStarted { .. } => "start",
            Progress::ToolDone { .. } => "done",
        })
        .collect();
    assert_eq!(kinds.iter().filter(|k| **k == "said").count(), 1);
    let start = kinds.iter().position(|k| *k == "start").unwrap();
    let done = kinds.iter().position(|k| *k == "done").unwrap();
    assert!(start < done);
}

#[test]
fn a_tool_error_goes_back_to_the_model_to_read() {
    let model = Scripted::new(vec![
        calling("", vec![call("a", "degenview_add_drawings", json!({}))]),
        say("I may not draw."),
    ]);
    let mut tools = Tools::new();
    tools.fails = Some("degenview_add_drawings");
    let mut chat = start("draw");
    let (result, seen) = go(&model, &tools, &mut chat, &AtomicBool::new(false));
    assert_eq!(result.unwrap().text, "I may not draw.");
    assert!(seen.iter().any(|p| matches!(
        p,
        Progress::ToolDone { ok: false, content, .. } if content == "PERMISSION_DENIED"
    )));
    let Block::ToolResult(result) = &chat.messages[2].blocks[0] else {
        panic!("no answer");
    };
    assert!(result.is_error);
}

#[test]
fn several_calls_in_a_turn_are_all_answered_in_order() {
    let model = Scripted::new(vec![
        calling(
            "",
            vec![call("a", "one", json!({})), call("b", "two", json!({}))],
        ),
        say("ok"),
    ]);
    let tools = Tools::new();
    let mut chat = start("go");
    go(&model, &tools, &mut chat, &AtomicBool::new(false))
        .0
        .unwrap();
    assert_eq!(*tools.ran.borrow(), vec!["a", "b"]);
    assert_eq!(chat.messages[2].blocks.len(), 2);
}

#[test]
fn the_same_call_again_and_again_ends_the_run() {
    let same = || calling("", vec![call("x", "poll", json!({"id": 1}))]);
    let mut turns = Vec::new();
    for n in 0..MAX_REPEATS + 2 {
        turns.push(match same() {
            Ok(mut r) => {
                r.calls[0].id = format!("c{n}");
                Ok(r)
            }
            e => e,
        });
    }
    let model = Scripted::new(turns);
    let tools = Tools::new();
    let mut chat = start("go");
    let (result, _) = go(&model, &tools, &mut chat, &AtomicBool::new(false));
    assert_eq!(result.unwrap().limit, Some(Limit::Repeating));
    // The third was not run, but it is answered.
    assert_eq!(tools.ran.borrow().len(), MAX_REPEATS - 1);
    assert!(chat.is_consistent());
}

#[test]
fn a_long_run_stops_at_the_step_limit_with_the_work_kept() {
    let turns = (0..10)
        .map(|n| calling("", vec![call(&format!("c{n}"), "look", json!({"n": n}))]))
        .collect();
    let model = Scripted::new(turns);
    let mut chat = start("go");
    let mut seen = Vec::new();
    let result = run_with(
        &model,
        &Tools::new(),
        "s",
        &mut chat,
        &AtomicBool::new(false),
        4,
        &mut |p| seen.push(p),
    );
    assert_eq!(result.unwrap().limit, Some(Limit::Steps));
    assert_eq!(model.asked.borrow().len(), 4);
    assert!(chat.is_consistent());
}

#[test]
fn stopping_before_a_turn_asks_nothing() {
    let model = Scripted::new(vec![]);
    let mut chat = start("go");
    let (result, _) = go(&model, &Tools::new(), &mut chat, &AtomicBool::new(true));
    assert_eq!(result.unwrap_err(), ModelError::Cancelled);
    assert_eq!(chat.messages.len(), 1);
}

#[test]
fn stopping_while_calls_are_pending_answers_the_rest() {
    static STOP: AtomicBool = AtomicBool::new(false);
    let model = Scripted::new(vec![calling(
        "",
        vec![call("a", "one", json!({})), call("b", "two", json!({}))],
    )]);
    let mut tools = Tools::new();
    tools.cancels = Some(&STOP);
    let mut chat = start("go");
    let (result, _) = go(&model, &tools, &mut chat, &STOP);
    assert_eq!(result.unwrap_err(), ModelError::Cancelled);
    // `a` ran (and asked to stop); `b` did not, but is answered, so the chat can go on.
    assert_eq!(*tools.ran.borrow(), vec!["a"]);
    assert!(chat.is_consistent());
    let Block::ToolResult(second) = &chat.messages[2].blocks[1] else {
        panic!("no answer");
    };
    assert_eq!(second.content, NOT_RUN_STOPPED);
}

#[test]
fn a_model_that_fails_leaves_the_chat_as_it_was_asked() {
    let model = Scripted::new(vec![Err(ModelError::Failed("rate limited".to_owned()))]);
    let mut chat = start("go");
    let (result, _) = go(&model, &Tools::new(), &mut chat, &AtomicBool::new(false));
    assert_eq!(
        result.unwrap_err(),
        ModelError::Failed("rate limited".to_owned())
    );
    assert_eq!(chat.messages.len(), 1);
}

#[test]
fn a_reply_cut_by_the_token_limit_says_so() {
    let model = Scripted::new(vec![Ok(Reply {
        text: "and then".to_owned(),
        calls: Vec::new(),
        stop: Stop::MaxTokens,
    })]);
    let mut chat = start("go");
    let ended = go(&model, &Tools::new(), &mut chat, &AtomicBool::new(false))
        .0
        .unwrap();
    assert!(ended.truncated);
}

#[test]
fn pictures_from_a_tool_reach_the_chat_and_the_progress() {
    struct Snap;
    impl ToolHost for Snap {
        fn specs(&self) -> Vec<ToolSpec> {
            Vec::new()
        }
        fn run(&self, _: &ToolCall, _: &AtomicBool) -> ToolOutcome {
            ToolOutcome {
                content: "snapshot".to_owned(),
                images: vec![Image {
                    media_type: "image/png".to_owned(),
                    data: "AAAA".to_owned(),
                }],
                is_error: false,
            }
        }
    }
    let model = Scripted::new(vec![
        calling(
            "",
            vec![call("a", "degenview_get_chart_snapshot", json!({}))],
        ),
        say("A range."),
    ]);
    let mut chat = start("look");
    let mut seen = Vec::new();
    run(
        &model,
        &Snap,
        "s",
        &mut chat,
        &AtomicBool::new(false),
        &mut |p| seen.push(p),
    )
    .unwrap();
    assert!(
        seen.iter()
            .any(|p| matches!(p, Progress::ToolDone { images: 1, .. }))
    );
    let Block::ToolResult(result) = &chat.messages[2].blocks[0] else {
        panic!("no answer");
    };
    assert_eq!(result.images.len(), 1);
}

#[test]
fn looking_again_after_each_change_is_not_repeating() {
    let turn =
        |n: usize, name: &str, input: Value| calling("", vec![call(&format!("c{n}"), name, input)]);
    let look = || json!({"chart_id": "1"});
    let model = Scripted::new(vec![
        turn(0, "draw", json!({"n": 0})),
        turn(1, "snapshot", look()),
        turn(2, "fix", json!({"n": 1})),
        turn(3, "snapshot", look()),
        turn(4, "fix", json!({"n": 2})),
        turn(5, "snapshot", look()),
        say("Placed."),
    ]);
    let tools = Tools::new();
    let mut chat = start("draw it");
    let (result, _) = go(&model, &tools, &mut chat, &AtomicBool::new(false));
    assert_eq!(result.unwrap().limit, None);
    assert_eq!(tools.ran.borrow().len(), 6);
}

#[test]
fn what_was_said_before_the_call_that_ends_a_loop_is_reported_once() {
    let turns = (0..MAX_REPEATS)
        .map(|n| calling("Looking.", vec![call(&format!("c{n}"), "poll", json!({}))]))
        .collect();
    let model = Scripted::new(turns);
    let mut chat = start("go");
    let (result, seen) = go(&model, &Tools::new(), &mut chat, &AtomicBool::new(false));
    assert_eq!(result.unwrap().text, "");
    let said = seen
        .iter()
        .filter(|p| matches!(p, Progress::Said(_)))
        .count();
    assert_eq!(said, MAX_REPEATS);
}

/// A model that says more about its turns than a `Reply` holds.
struct Detailed(RefCell<VecDeque<Turn>>);

impl Model for Detailed {
    fn turn(
        &self,
        _: &str,
        _: &Conversation,
        _: &[ToolSpec],
        _: &AtomicBool,
        _: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError> {
        unreachable!("the loop asks for the detailed turn")
    }

    fn turn_detailed(
        &self,
        _: &str,
        _: &Conversation,
        _: &[ToolSpec],
        _: &AtomicBool,
        _: &mut dyn FnMut(&str),
    ) -> Result<Turn, ModelError> {
        Ok(self.0.borrow_mut().pop_front().expect("a scripted turn"))
    }
}

fn run_detailed(
    turns: Vec<Turn>,
    tools: &Tools,
    chat: &mut Conversation,
) -> Result<Ended, ModelError> {
    let model = Detailed(RefCell::new(turns.into()));
    run(
        &model,
        tools,
        "s",
        chat,
        &AtomicBool::new(false),
        &mut |_| {},
    )
}

#[test]
fn the_providers_data_stays_on_the_turn_it_came_with() {
    let data = |note: &str| {
        Some(crate::chat::ProviderData {
            source: "s".to_owned(),
            this_turn_only: false,
            data: json!(note),
        })
    };
    let mut first = Turn::from(calling("", vec![call("a", "one", json!({}))]).unwrap());
    first.provider = data("first");
    let mut last = Turn::from(say("done").unwrap());
    last.provider = data("last");
    let mut chat = start("go");
    run_detailed(vec![first, last], &Tools::new(), &mut chat).unwrap();
    assert_eq!(chat.messages[1].provider, data("first"));
    assert_eq!(chat.messages[3].provider, data("last"));
}

#[test]
fn a_call_that_could_not_be_read_is_answered_and_not_run() {
    let mut first = Turn::from(calling("", vec![call("a", "one", json!({}))]).unwrap());
    first.malformed = vec![Malformed {
        id: "a".to_owned(),
        why: "The arguments were not valid JSON.".to_owned(),
    }];
    let tools = Tools::new();
    let mut chat = start("go");
    run_detailed(
        vec![first, Turn::from(say("sorry").unwrap())],
        &tools,
        &mut chat,
    )
    .unwrap();
    assert!(tools.ran.borrow().is_empty());
    let Block::ToolResult(result) = &chat.messages[2].blocks[0] else {
        panic!("no answer");
    };
    assert!(result.is_error);
    assert_eq!(result.content, "The arguments were not valid JSON.");
}

#[test]
fn a_declined_request_fails_and_is_not_sent_again() {
    let model = Scripted::new(vec![
        calling("", vec![call("a", "one", json!({}))]),
        Ok(Reply {
            text: "The request was declined".to_owned(),
            calls: Vec::new(),
            stop: Stop::Refused,
        }),
    ]);
    let mut chat = start("go");
    let (result, _) = go(&model, &Tools::new(), &mut chat, &AtomicBool::new(false));
    assert_eq!(
        result.unwrap_err(),
        ModelError::Failed("The request was declined".to_owned())
    );
    chat.push(Message::user("something else"));
    let sent = chat.for_sending();
    assert_eq!(sent.messages.len(), 1);
    assert_eq!(sent.messages[0].text(), "something else");
}
