//! Doji's own loop, driven by a scripted model, using the real tools through the in-process session:
//! the whole way from a model's tool call to the stub app and back, with the checks in between.

use super::{ALL, Harness};
use crate::mcp::doji_tools::DojiTools;
use crate::model::mcp::default_in_app_permissions;
use degenview_doji::agent::{self, Model, ModelError, Reply, Stop, ToolHost, ToolSpec};
use degenview_doji::chat::{Block, Conversation, Message, Mode, ToolCall};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

static NOT_CANCELLED: AtomicBool = AtomicBool::new(false);

/// A model that says what it was told to, and remembers what it was shown.
struct Script {
    turns: Mutex<VecDeque<Reply>>,
    /// The tool names offered at each turn.
    offered: Mutex<Vec<Vec<String>>>,
    /// The conversation at each turn.
    asked: Mutex<Vec<Conversation>>,
}

impl Script {
    fn new(turns: Vec<Reply>) -> Self {
        Self {
            turns: Mutex::new(turns.into()),
            offered: Mutex::new(Vec::new()),
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl Model for Script {
    fn turn(
        &self,
        _system: &str,
        conversation: &Conversation,
        tools: &[ToolSpec],
        _cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError> {
        self.offered
            .lock()
            .unwrap()
            .push(tools.iter().map(|tool| tool.name.clone()).collect());
        self.asked.lock().unwrap().push(conversation.clone());
        let reply = self.turns.lock().unwrap().pop_front().expect("a turn");
        on_text(&reply.text);
        Ok(reply)
    }
}

fn say(text: &str) -> Reply {
    Reply {
        text: text.to_owned(),
        calls: Vec::new(),
        stop: Stop::End,
    }
}

fn call(id: &str, name: &str, input: Value) -> Reply {
    Reply {
        text: String::new(),
        calls: vec![ToolCall {
            id: id.to_owned(),
            name: name.to_owned(),
            input,
        }],
        stop: Stop::ToolUse,
    }
}

fn harness() -> Harness {
    let harness = Harness::start(&[("c1", "tok", ALL)]);
    harness.shared.set_in_app(default_in_app_permissions());
    harness
}

fn tools(harness: &Harness, mode: Mode) -> DojiTools {
    DojiTools::new(harness.in_app(mode.into_in_app()), mode)
}

trait IntoInApp {
    fn into_in_app(self) -> crate::model::mcp::InAppMode;
}

impl IntoInApp for Mode {
    fn into_in_app(self) -> crate::model::mcp::InAppMode {
        match self {
            Mode::Ask => crate::model::mcp::InAppMode::Ask,
            Mode::Act => crate::model::mcp::InAppMode::Act,
        }
    }
}

fn run(model: &Script, tools: &DojiTools, chat: &mut Conversation) -> agent::Ended {
    agent::run(model, tools, "system", chat, &NOT_CANCELLED, &mut |_| {}).expect("a run")
}

fn answers(chat: &Conversation) -> Vec<(String, bool)> {
    chat.messages
        .iter()
        .flat_map(|m| &m.blocks)
        .filter_map(|block| match block {
            Block::ToolResult(result) => Some((result.content.clone(), result.is_error)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_model_reads_the_app_through_the_real_server() {
    let harness = harness();
    let tools = tools(&harness, Mode::Ask);
    let model = Script::new(vec![
        call("a", "degenview_list_workspaces", json!({})),
        say("One workspace is open."),
    ]);
    let mut chat = Conversation {
        messages: vec![Message::user("what is open?")],
    };
    let ended = run(&model, &tools, &mut chat);
    assert_eq!(ended.text, "One workspace is open.");
    assert!(chat.is_consistent());
    let answered = answers(&chat);
    assert_eq!(answered.len(), 1);
    assert!(!answered[0].1, "{answered:?}");
    assert!(answered[0].0.contains("Unnamed"), "{answered:?}");
}

#[test]
fn ask_offers_only_tools_that_look_and_act_offers_what_is_granted() {
    let harness = harness();
    let ask = tools(&harness, Mode::Ask).specs();
    let ask: Vec<&str> = ask.iter().map(|tool| tool.name.as_str()).collect();
    assert!(ask.contains(&"degenview_list_workspaces"));
    assert!(ask.contains(&"degenview_get_economic_events"));
    assert!(!ask.contains(&"degenview_add_indicator"));

    let act = tools(&harness, Mode::Act).specs();
    let act: Vec<&str> = act.iter().map(|tool| tool.name.as_str()).collect();
    assert!(act.contains(&"degenview_add_indicator"));
    // Off by default: never shown to the model, so it cannot be tempted.
    assert!(!act.contains(&"degenview_place_paper_order"));
    assert!(!act.contains(&"degenview_list_portfolios"));
    // Every description and schema made it through.
    assert!(
        tools(&harness, Mode::Act)
            .specs()
            .iter()
            .all(|tool| !tool.description.is_empty() && tool.input_schema.is_object())
    );
}

#[test]
fn switching_the_mode_changes_the_next_list_and_the_next_call() {
    let harness = harness();
    let tools = tools(&harness, Mode::Ask);
    assert_eq!(tools.mode(), Mode::Ask);
    let arguments = json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema"});
    let model = Script::new(vec![
        call("a", "degenview_add_indicator", arguments.clone()),
        say("I may not."),
    ]);
    let mut chat = Conversation {
        messages: vec![Message::user("add an EMA")],
    };
    run(&model, &tools, &mut chat);
    // A model that calls a tool it was not offered is refused, and told how to be allowed.
    let refused = answers(&chat);
    assert!(refused[0].1, "{refused:?}");
    assert!(refused[0].0.contains("Act mode"), "{refused:?}");
    assert!(harness.indicators.lock().unwrap().is_empty());

    tools.set_mode(Mode::Act);
    assert_eq!(tools.mode(), Mode::Act);
    let model = Script::new(vec![
        call("b", "degenview_add_indicator", arguments),
        say("Added."),
    ]);
    let mut chat = Conversation {
        messages: vec![Message::user("add an EMA")],
    };
    run(&model, &tools, &mut chat);
    assert!(!answers(&chat)[0].1, "{:?}", answers(&chat));
    assert_eq!(harness.indicators.lock().unwrap().len(), 1);
}

#[test]
fn arguments_that_are_not_an_object_are_sent_back_to_the_model() {
    let harness = harness();
    let tools = tools(&harness, Mode::Ask);
    let model = Script::new(vec![
        call("a", "degenview_list_workspaces", Value::Null),
        say("Sorry."),
    ]);
    let mut chat = Conversation {
        messages: vec![Message::user("go")],
    };
    run(&model, &tools, &mut chat);
    let answered = answers(&chat);
    assert!(answered[0].1);
    assert!(answered[0].0.contains("JSON object"));
}

#[test]
fn a_change_that_needs_the_users_yes_waits_for_it_inside_the_run() {
    let harness = harness();
    harness.require_confirmation(false);
    let tools = tools(&harness, Mode::Act);
    let model = Script::new(vec![
        call(
            "a",
            "degenview_remove_chart",
            json!({"workspace_id": "1", "chart_id": "2"}),
        ),
        say("Removed."),
    ]);
    let mut chat = Conversation {
        messages: vec![Message::user("remove the chart")],
    };
    let ended = std::thread::scope(|scope| {
        let run = scope.spawn(|| run(&model, &tools, &mut chat));
        let until = Instant::now() + Duration::from_secs(5);
        let question = loop {
            if let Some(view) = harness.confirmations().pending(Instant::now()).first() {
                break view.id;
            }
            assert!(Instant::now() < until, "a question opens");
            std::thread::sleep(Duration::from_millis(5));
        };
        harness.confirmations().approve(Instant::now(), question);
        run.join().unwrap()
    });
    assert_eq!(ended.text, "Removed.");
    assert_eq!(harness.draw_calls(), ["remove_chart"]);
    assert!(!answers(&chat)[0].1);
}
