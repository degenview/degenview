use super::view::{StepState, ToolStep};
use super::*;
use crate::store::Store;
use degenview_doji::agent::{Reply, Stop, ToolOutcome, ToolSpec};
use degenview_doji::chat::ToolCall;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

/// Answers from a script. A turn of `Wait` holds until the request is stopped.
enum Turn {
    Say(&'static str),
    Call(&'static str, &'static str),
    Fail(&'static str),
    Wait,
}

struct Script {
    turns: Mutex<VecDeque<Turn>>,
}

impl Model for Script {
    fn turn(
        &self,
        _system: &str,
        _conversation: &Conversation,
        _tools: &[ToolSpec],
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<agent::Reply, ModelError> {
        let turn = self.turns.lock().unwrap().pop_front().expect("a turn");
        match turn {
            Turn::Say(text) => {
                on_text(text);
                Ok(Reply {
                    text: text.to_owned(),
                    calls: Vec::new(),
                    stop: Stop::End,
                })
            }
            Turn::Call(id, name) => Ok(Reply {
                text: String::new(),
                calls: vec![ToolCall {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    input: json!({}),
                }],
                stop: Stop::ToolUse,
            }),
            Turn::Fail(message) => Err(ModelError::Failed(message.to_owned())),
            Turn::Wait => {
                let until = Instant::now() + Duration::from_secs(5);
                while !cancel.load(Ordering::Relaxed) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(ModelError::Cancelled)
            }
        }
    }
}

struct Tools {
    modes: Mutex<Vec<Mode>>,
}

impl ToolHost for Tools {
    fn specs(&self) -> Vec<ToolSpec> {
        Vec::new()
    }

    fn run(&self, call: &ToolCall, _cancel: &AtomicBool) -> ToolOutcome {
        ToolOutcome {
            content: format!("{} done", call.name),
            ..ToolOutcome::default()
        }
    }
}

impl AssistantTools for Tools {
    fn set_mode(&self, mode: Mode) {
        self.modes.lock().unwrap().push(mode);
    }
}

struct Fixture {
    host: DojiHost,
    store: SharedStore,
    opened: Arc<AtomicUsize>,
    problem: Arc<Mutex<Option<Problem>>>,
    turns: Arc<Mutex<VecDeque<Turn>>>,
}

fn store() -> SharedStore {
    Arc::new(Mutex::new(Store::open_in_memory().expect("store")))
}

fn fixture_on(store: SharedStore) -> Fixture {
    let opened = Arc::new(AtomicUsize::new(0));
    let problem = Arc::new(Mutex::new(None));
    let turns: Arc<Mutex<VecDeque<Turn>>> = Arc::default();
    let counted = opened.clone();
    let queue = turns.clone();
    let check = problem.clone();
    let gate = problem.clone();
    let host = DojiHost::new(
        store.clone(),
        Box::new(move |_mode| {
            counted.fetch_add(1, Ordering::Relaxed);
            let tools: Arc<dyn AssistantTools> = Arc::new(Tools {
                modes: Mutex::new(Vec::new()),
            });
            Ok(tools)
        }),
        Box::new(move || {
            if let Some(problem) = gate.lock().unwrap().clone() {
                return Err(problem);
            }
            let turns = std::mem::take(&mut *queue.lock().unwrap());
            Ok(Box::new(Script {
                turns: Mutex::new(turns),
            }))
        }),
        Box::new(move || check.lock().unwrap().clone()),
        Arc::new(|| {}),
    );
    Fixture {
        host,
        store,
        opened,
        problem,
        turns,
    }
}

fn fixture() -> Fixture {
    fixture_on(store())
}

fn finish(host: &mut DojiHost) {
    let until = Instant::now() + Duration::from_secs(5);
    while host.is_running() {
        host.poll();
        assert!(Instant::now() < until, "the request ends");
        std::thread::sleep(Duration::from_millis(2));
    }
}

impl Fixture {
    fn script(&self, turns: Vec<Turn>) {
        *self.turns.lock().unwrap() = turns.into();
    }
}

#[test]
fn a_question_is_answered_and_kept() {
    let mut f = fixture();
    f.script(vec![Turn::Say("Hello.")]);
    f.host.send("  hi  ");
    assert!(f.host.is_running());
    finish(&mut f.host);
    assert_eq!(
        f.host.view().items,
        [
            Item::User("hi".to_owned()),
            Item::Assistant("Hello.".to_owned())
        ]
    );
    assert!(f.host.view().streaming.is_empty());
    // Kept across a restart.
    let saved = f.store.lock().unwrap().doji_history();
    assert_eq!(saved.chats().len(), 1);
    assert_eq!(saved.chats()[0].title, "hi");
}

#[test]
fn nothing_is_sent_for_an_empty_message_or_while_a_request_runs() {
    let mut f = fixture();
    f.script(vec![Turn::Wait]);
    f.host.send("   ");
    assert!(!f.host.is_running());
    f.host.send("one");
    f.host.send("two");
    assert_eq!(f.host.view().items, [Item::User("one".to_owned())]);
    f.host.stop();
    finish(&mut f.host);
}

#[test]
fn tools_are_called_and_shown_as_steps() {
    let mut f = fixture();
    f.script(vec![
        Turn::Call("a", "degenview_list_charts"),
        Turn::Say("Done."),
    ]);
    f.host.send("what is open?");
    finish(&mut f.host);
    let items = &f.host.view().items;
    assert_eq!(items.len(), 3);
    let Item::Tool(step) = &items[1] else {
        panic!("not a step: {items:?}");
    };
    assert_eq!(step.name, "degenview_list_charts");
    assert!(
        matches!(&step.state, StepState::Done { ok: true, summary, .. } if summary == "degenview_list_charts done")
    );
}

#[test]
fn the_tools_are_opened_once_and_only_when_needed() {
    let mut f = fixture();
    assert_eq!(f.opened.load(Ordering::Relaxed), 0);
    f.script(vec![Turn::Say("a")]);
    f.host.send("one");
    finish(&mut f.host);
    f.script(vec![Turn::Say("b")]);
    f.host.send("two");
    finish(&mut f.host);
    assert_eq!(f.opened.load(Ordering::Relaxed), 1);
}

#[test]
fn a_missing_key_says_so_and_sends_nothing() {
    let mut f = fixture();
    *f.problem.lock().unwrap() = Some(Problem::Key(ProviderKind::Anthropic));
    assert_eq!(
        f.host.problem(),
        Some(Problem::Key(ProviderKind::Anthropic))
    );
    f.host.send("hello");
    assert!(!f.host.is_running());
    assert_eq!(
        f.host.view().items,
        [Item::Notice(Notice::Setup(
            "Add your Anthropic API key in Settings ▸ AI.".to_owned()
        ))]
    );
    assert_eq!(f.opened.load(Ordering::Relaxed), 0);
    assert!(f.store.lock().unwrap().doji_history().chats().is_empty());
}

#[test]
fn a_failure_is_shown_and_the_chat_goes_on_afterwards() {
    let mut f = fixture();
    f.script(vec![Turn::Fail("The API key was rejected")]);
    f.host.send("hello");
    finish(&mut f.host);
    assert_eq!(
        f.host.view().items.last(),
        Some(&Item::Notice(Notice::Failed(
            "The API key was rejected".to_owned()
        )))
    );
    f.script(vec![Turn::Say("Back.")]);
    f.host.send("again");
    finish(&mut f.host);
    assert_eq!(
        f.host.view().items.last(),
        Some(&Item::Assistant("Back.".to_owned()))
    );
}

#[test]
fn stopping_keeps_the_chat_whole_and_usable() {
    let mut f = fixture();
    f.script(vec![Turn::Call("a", "x"), Turn::Wait]);
    f.host.send("go");
    let until = Instant::now() + Duration::from_secs(5);
    while !f.host.view().items.iter().any(|item| {
        matches!(
            item,
            Item::Tool(ToolStep {
                state: StepState::Done { .. },
                ..
            })
        )
    }) {
        f.host.poll();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    f.host.stop();
    assert!(f.host.is_stopping());
    finish(&mut f.host);
    assert_eq!(
        f.host.view().items.last(),
        Some(&Item::Notice(Notice::Stopped))
    );
    assert!(!f.host.is_running());
    // The next question goes out on a chat in which every call has its answer.
    f.script(vec![Turn::Say("Ready.")]);
    f.host.send("next");
    finish(&mut f.host);
    assert_eq!(
        f.host.view().items.last(),
        Some(&Item::Assistant("Ready.".to_owned()))
    );
}

#[test]
fn chats_are_listed_reopened_and_deleted() {
    let mut f = fixture();
    f.script(vec![Turn::Say("A.")]);
    f.host.send("first question");
    finish(&mut f.host);
    let first = f.host.chat_id().to_owned();
    f.host.new_chat();
    assert!(f.host.view().items.is_empty());
    assert_ne!(f.host.chat_id(), first);
    f.script(vec![Turn::Say("B.")]);
    f.host.send("second question");
    finish(&mut f.host);
    let titles: Vec<&str> = f
        .host
        .history()
        .chats()
        .iter()
        .map(|chat| chat.title.as_str())
        .collect();
    assert_eq!(titles, ["second question", "first question"]);

    f.host.open_chat(&first);
    assert_eq!(f.host.chat_id(), first);
    assert_eq!(
        f.host.view().items,
        [
            Item::User("first question".to_owned()),
            Item::Assistant("A.".to_owned())
        ]
    );
    f.host.delete_chat(&first);
    assert!(f.host.view().items.is_empty());
    assert_eq!(f.host.history().chats().len(), 1);
    f.host.clear_history();
    assert!(f.store.lock().unwrap().doji_history().chats().is_empty());
}

#[test]
fn a_new_session_finds_the_chats_of_the_last() {
    let store = store();
    {
        let mut f = fixture_on(store.clone());
        f.script(vec![Turn::Say("Kept.")]);
        f.host.send("remember this");
        finish(&mut f.host);
    }
    let mut f = fixture_on(store);
    assert_eq!(f.host.history().chats().len(), 1);
    // A new session starts on an empty chat; the old one is one click away.
    assert!(f.host.view().items.is_empty());
    let id = f.host.history().chats()[0].id.clone();
    f.host.open_chat(&id);
    assert_eq!(f.host.view().items.len(), 2);
    f.script(vec![Turn::Say("Still here.")]);
    f.host.send("and now");
    finish(&mut f.host);
    assert_eq!(f.host.history().chats().len(), 1, "the same chat went on");
}

#[test]
fn the_mode_is_remembered_and_reaches_the_tools() {
    let store = store();
    let mut f = fixture_on(store.clone());
    assert_eq!(f.host.mode(), Mode::Ask);
    f.host.set_mode(Mode::Act);
    assert_eq!(store.lock().unwrap().doji_prefs().mode, Mode::Act);
    f.host.set_disclosed();
    let again = fixture_on(store);
    assert_eq!(again.host.mode(), Mode::Act);
    assert!(again.host.disclosed());
}

#[test]
fn the_prompt_says_what_may_change_and_what_day_it_is() {
    let ask = system_prompt(Mode::Ask);
    assert!(ask.contains("Mode: Ask"));
    assert!(ask.contains("Today is 20"), "{ask}");
    assert!(system_prompt(Mode::Act).contains("Mode: Act"));
}
