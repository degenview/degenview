use super::view::{StepState, ToolStep};
use super::*;
use crate::service::llm::prefs::AiPrefs;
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
    no_tools: Arc<AtomicBool>,
    /// The chat each model was opened for.
    asked: Arc<Mutex<Vec<String>>>,
}

fn store() -> SharedStore {
    Arc::new(Mutex::new(Store::open_in_memory().expect("store")))
}

fn fixture_on(store: SharedStore) -> Fixture {
    let no_tools = Arc::new(AtomicBool::new(false));
    let refuse = no_tools.clone();
    let opened = Arc::new(AtomicUsize::new(0));
    let problem = Arc::new(Mutex::new(None));
    let turns: Arc<Mutex<VecDeque<Turn>>> = Arc::default();
    let counted = opened.clone();
    let queue = turns.clone();
    let check = problem.clone();
    let gate = problem.clone();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let chats = asked.clone();
    let host = DojiHost::new(
        store.clone(),
        Box::new(move |_mode| {
            if refuse.load(Ordering::Relaxed) {
                return Err("The tools would not start".to_owned());
            }
            counted.fetch_add(1, Ordering::Relaxed);
            let tools: Arc<dyn AssistantTools> = Arc::new(Tools {
                modes: Mutex::new(Vec::new()),
            });
            Ok(tools)
        }),
        Box::new(move |chat| {
            chats.lock().unwrap().push(chat.to_owned());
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
        no_tools,
        asked,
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
        matches!(&step.state, StepState::Done { ok: true, output, .. } if output == "degenview_list_charts done")
    );
}

#[test]
fn each_model_is_told_which_chat_it_answers() {
    let mut f = fixture();
    for words in ["one", "two"] {
        f.script(vec![Turn::Say("ok")]);
        f.host.send(words);
        finish(&mut f.host);
    }
    f.host.new_chat();
    f.script(vec![Turn::Say("ok")]);
    f.host.send("three");
    finish(&mut f.host);
    let asked = f.asked.lock().unwrap();
    assert_eq!(asked[0], asked[1]);
    assert_ne!(asked[1], asked[2]);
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
    assert_eq!(f.host.mode(), Mode::Act);
    f.host.set_mode(Mode::Ask);
    assert_eq!(store.lock().unwrap().doji_prefs().mode, Mode::Ask);
    f.host.set_disclosed();
    let again = fixture_on(store);
    assert_eq!(again.host.mode(), Mode::Ask);
    assert!(again.host.disclosed());
}

#[test]
fn the_prompt_says_what_may_change_and_what_day_it_is() {
    let ask = system_prompt(Mode::Ask);
    assert!(ask.contains("Mode: Ask"));
    assert!(ask.contains("Today is 20"), "{ask}");
    assert!(system_prompt(Mode::Act).contains("Mode: Act"));
}

// ---- through Claude Code ----

use crate::service::doji::claude::Status as ClaudeStatus;

/// What a fake Claude Code was started with and told.
#[derive(Default)]
struct Seen {
    starts: Vec<(String, String)>,
    messages: Vec<String>,
}

struct Fake {
    seen: Arc<Mutex<Seen>>,
    reply: Arc<Mutex<Result<&'static str, &'static str>>>,
}

impl ClaudeDriver for Fake {
    fn turn(
        &mut self,
        text: &str,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Progress),
    ) -> Result<Ended, ModelError> {
        self.seen.lock().unwrap().messages.push(text.to_owned());
        let reply = *self.reply.lock().unwrap();
        if text.ends_with("use a tool") {
            emit(Progress::ToolStarted {
                id: "t1".to_owned(),
                name: "degenview_add_drawings".to_owned(),
                input: String::new(),
            });
            emit(Progress::ToolDone {
                id: "t1".to_owned(),
                name: "degenview_add_drawings".to_owned(),
                ok: true,
                content: "drawn".to_owned(),
                images: 0,
            });
        }
        if text.ends_with("for ever") {
            for n in 0.. {
                if cancel.load(Ordering::Relaxed) {
                    return Err(ModelError::Cancelled);
                }
                emit(Progress::ToolStarted {
                    id: format!("t{n}"),
                    name: "degenview_list_charts".to_owned(),
                    input: String::new(),
                });
            }
        }
        match reply {
            Ok(reply) => {
                emit(Progress::Text(reply.to_owned()));
                Ok(Ended {
                    text: reply.to_owned(),
                    truncated: false,
                    limit: None,
                })
            }
            Err(message) => Err(ModelError::Failed(message.to_owned())),
        }
    }
}

struct Claude {
    f: Fixture,
    status: Arc<Mutex<ClaudeStatus>>,
    seen: Arc<Mutex<Seen>>,
    reply: Arc<Mutex<Result<&'static str, &'static str>>>,
}

fn claude_fixture() -> Claude {
    let f = fixture();
    let status = Arc::new(Mutex::new(ClaudeStatus::Ready {
        path: "/bin/claude".into(),
        version: (2, 1, 332),
    }));
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let reply = Arc::new(Mutex::new(Ok("Hi from Claude.")));
    let (read, record, answer) = (status.clone(), seen.clone(), reply.clone());
    let Fixture {
        host,
        store,
        opened,
        problem,
        turns,
        no_tools,
        asked,
    } = f;
    let host = host.with_claude(ClaudeLink {
        status: Box::new(move || read.lock().unwrap().clone()),
        start: Box::new(move |request| {
            record
                .lock()
                .unwrap()
                .starts
                .push((request.model.clone(), request.system_prompt.clone()));
            Ok(Box::new(Fake {
                seen: record.clone(),
                reply: answer.clone(),
            }))
        }),
    });
    Claude {
        f: Fixture {
            host,
            store,
            opened,
            problem,
            turns,
            no_tools,
            asked,
        },
        status,
        seen,
        reply,
    }
}

#[test]
fn claude_code_answers_when_it_is_the_source_and_the_key_is_not_asked_for() {
    let mut c = claude_fixture();
    // No API key anywhere: only the API source minds.
    *c.f.problem.lock().unwrap() = Some(Problem::Model);
    c.f.host.set_source(Source::ClaudeCode);
    assert_eq!(c.f.host.problem(), None);
    c.f.host.send("hello");
    finish(&mut c.f.host);
    assert_eq!(
        c.f.host.view().items,
        [
            Item::User("hello".to_owned()),
            Item::Assistant("Hi from Claude.".to_owned())
        ]
    );
    assert_eq!(c.f.host.conversation.messages.len(), 2);
    assert_eq!(c.seen.lock().unwrap().starts.len(), 1);
}

#[test]
fn the_process_is_kept_for_a_follow_up_and_ends_with_the_chat() {
    let mut c = claude_fixture();
    c.f.host.set_source(Source::ClaudeCode);
    c.f.host.send("one");
    finish(&mut c.f.host);
    c.f.host.send("two");
    finish(&mut c.f.host);
    assert_eq!(c.seen.lock().unwrap().starts.len(), 1);
    assert_eq!(c.seen.lock().unwrap().messages, ["one", "two"]);
    c.f.host.new_chat();
    c.f.host.send("three");
    finish(&mut c.f.host);
    assert_eq!(c.seen.lock().unwrap().starts.len(), 2);
    assert_eq!(c.seen.lock().unwrap().messages[2], "three");
}

#[test]
fn a_new_process_is_told_what_was_said_and_a_failed_one_is_replaced() {
    let mut c = claude_fixture();
    c.f.host.set_source(Source::ClaudeCode);
    c.f.host.send("one");
    finish(&mut c.f.host);
    // A change of mode starts over with the chat so far.
    c.f.host.set_mode(Mode::Ask);
    c.f.host.send("two");
    finish(&mut c.f.host);
    {
        let seen = c.seen.lock().unwrap();
        assert_eq!(seen.starts.len(), 2);
        let told = &seen.messages[1];
        assert!(
            told.contains("User: one") && told.contains("You: Hi from Claude."),
            "{told}"
        );
        assert!(told.ends_with("two"), "{told}");
    }
    // A turn that fails ends the process: the next message starts another.
    *c.reply.lock().unwrap() = Err("limit reached");
    c.f.host.send("three");
    finish(&mut c.f.host);
    assert!(matches!(
        c.f.host.view().items.last(),
        Some(Item::Notice(Notice::Failed(message))) if message == "limit reached"
    ));
    *c.reply.lock().unwrap() = Ok("Back.");
    c.f.host.send("four");
    finish(&mut c.f.host);
    // The failure was on the second process; the fourth message is on a third.
    assert_eq!(c.seen.lock().unwrap().starts.len(), 3);
}

#[test]
fn where_claude_code_cannot_run_the_key_answers_a_saved_choice_of_it() {
    let mut c = claude_fixture();
    c.f.host.set_source(Source::ClaudeCode);
    *c.status.lock().unwrap() = ClaudeStatus::Unavailable;
    assert!(!c.f.host.has_claude());
    assert_eq!(c.f.host.source(), Source::Api);
    assert!(!c.f.host.engine_label().starts_with("Claude Code"));
    assert_eq!(c.f.host.problem(), None);
}

#[test]
fn each_claude_state_is_a_problem_to_fix_first() {
    let mut c = claude_fixture();
    c.f.host.set_source(Source::ClaudeCode);
    for (status, problem) in [
        (ClaudeStatus::Checking, Problem::ClaudeChecking),
        (ClaudeStatus::Missing, Problem::ClaudeMissing),
        (ClaudeStatus::TooOld((2, 0, 0)), Problem::ClaudeOld),
        (ClaudeStatus::SignedOut, Problem::ClaudeSignedOut),
        (ClaudeStatus::OtherRoute, Problem::ClaudeOtherRoute),
    ] {
        *c.status.lock().unwrap() = status;
        assert_eq!(c.f.host.problem(), Some(problem.clone()));
        assert!(!problem.is_in_settings());
        c.f.host.send("hello");
        assert!(!c.f.host.is_running());
    }
    assert!(c.seen.lock().unwrap().starts.is_empty());
}

#[test]
fn the_source_and_its_disclosure_are_saved_apart() {
    let mut c = claude_fixture();
    c.f.host.set_disclosed();
    assert!(c.f.host.disclosed());
    c.f.host.set_source(Source::ClaudeCode);
    c.f.host.set_claude_model("opus");
    // What was read about the API key says nothing of Claude Code.
    assert!(!c.f.host.disclosed());
    c.f.host.set_disclosed();
    // The source and model are Settings' own, which Pine Studio reads too.
    let chosen = AiPrefs::load(&c.f.store.lock().unwrap());
    assert!(chosen.claude_code);
    assert_eq!(chosen.claude_model, "opus");
    let saved = c.f.store.lock().unwrap().doji_prefs();
    assert!(saved.disclosed && saved.claude_disclosed);
    c.f.host.set_source(Source::Api);
    assert!(c.f.host.disclosed());
    // The model is passed on to the process.
    c.f.host.set_source(Source::ClaudeCode);
    c.f.host.send("hello");
    finish(&mut c.f.host);
    assert_eq!(c.seen.lock().unwrap().starts[0].0, "opus");
}

fn scratch_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("doji-attach-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_chosen_text_file_goes_with_the_message_and_is_kept_with_the_chat() {
    let mut f = fixture();
    f.host.set_disclosed();
    f.script(vec![Turn::Say("Two columns.")]);
    let path = scratch_file("levels.csv", b"a,b\n1,2\n");
    f.host.attach_path(&path);
    assert_eq!(f.host.attachments().len(), 1);
    assert!(f.host.attach_error().is_none());
    *f.host.draft() = "what is in this?".to_owned();
    f.host.send_draft();
    // The chips are taken into the message.
    assert!(f.host.attachments().is_empty());
    finish(&mut f.host);
    assert_eq!(
        f.host.view().items[..2],
        [
            Item::Attached(vec![("levels.csv".to_owned(), 8)]),
            Item::User("what is in this?".to_owned())
        ]
    );
    // The model is sent the file; the title is what was typed.
    let sent = f.host.conversation.messages[0].text_with_files();
    assert!(sent.contains("<attached_file name=\"levels.csv\">\na,b\n1,2"));
    let saved = f.store.lock().unwrap().doji_history();
    assert_eq!(saved.chats()[0].title, "what is in this?");
    // And it is still there when the chat is opened again.
    assert_eq!(
        View::of(&f.host.conversation).items[0],
        f.host.view().items[0]
    );
}

#[test]
fn a_file_that_is_not_text_or_too_large_is_refused_and_never_attached() {
    let mut f = fixture();
    f.host
        .attach_path(&scratch_file("chart.png", &[0x89, b'P', 0, 1]));
    assert!(f.host.attachments().is_empty());
    assert_eq!(
        f.host.attach_error(),
        Some(&AttachError::NotText("chart.png".to_owned()))
    );
    let big = vec![b'x'; degenview_doji::chat::MAX_FILE_BYTES + 1];
    f.host.attach_path(&scratch_file("big.txt", &big));
    assert!(matches!(
        f.host.attach_error(),
        Some(AttachError::TooLarge { .. })
    ));
    // A folder or a missing path is not a file either.
    f.host.attach_path(&std::env::temp_dir());
    assert!(f.host.attachments().is_empty());
    // A good file clears the message.
    f.host.attach_path(&scratch_file("ok.txt", b"hello"));
    assert!(f.host.attach_error().is_none());
    assert_eq!(f.host.attachments().len(), 1);
    f.host.remove_attachment(0);
    assert!(f.host.attachments().is_empty());
}

#[test]
fn files_alone_do_not_send_and_a_run_takes_no_files() {
    let mut f = fixture();
    f.host.set_disclosed();
    f.script(vec![Turn::Wait]);
    f.host.attach_path(&scratch_file("a.txt", b"x"));
    f.host.send_draft();
    assert!(!f.host.is_running());
    assert_eq!(f.host.attachments().len(), 1);
    *f.host.draft() = "go".to_owned();
    f.host.send_draft();
    assert!(f.host.is_running());
    f.host.attach_path(&scratch_file("b.txt", b"y"));
    assert!(f.host.attachments().is_empty());
    f.host.stop();
    finish(&mut f.host);
}

#[test]
fn settings_hears_of_claude_code_only_where_it_can_run() {
    let c = claude_fixture();
    assert!(matches!(
        c.f.host.claude_status(),
        Some(ClaudeStatus::Ready { .. })
    ));
    *c.status.lock().unwrap() = ClaudeStatus::SignedOut;
    assert_eq!(c.f.host.claude_status(), Some(ClaudeStatus::SignedOut));
    *c.status.lock().unwrap() = ClaudeStatus::Unavailable;
    assert_eq!(c.f.host.claude_status(), None);
    assert_eq!(fixture().host.claude_status(), None);
}

#[test]
fn a_switch_made_elsewhere_is_followed_and_ends_a_process_that_missed_an_exchange() {
    let mut c = claude_fixture();
    let choose = |claude_code| {
        let store = c.f.store.lock().unwrap();
        let mut prefs = AiPrefs::load(&store);
        prefs.claude_code = claude_code;
        prefs.save(&store).unwrap();
    };
    choose(true);
    assert_eq!(c.f.host.source(), Source::ClaudeCode);
    c.f.host.send("one");
    finish(&mut c.f.host);
    choose(false);
    assert_eq!(c.f.host.source(), Source::Api);
    *c.f.turns.lock().unwrap() = vec![Turn::Say("By key.")].into();
    c.f.host.send("two");
    finish(&mut c.f.host);
    choose(true);
    c.f.host.send("three");
    finish(&mut c.f.host);
    let seen = c.seen.lock().unwrap();
    assert_eq!(seen.starts.len(), 2);
    assert!(
        seen.messages[1].contains("You: By key."),
        "{}",
        seen.messages[1]
    );
}

#[test]
fn a_claude_turns_tool_calls_are_kept_in_the_chat() {
    let mut c = claude_fixture();
    c.f.host.set_source(Source::ClaudeCode);
    c.f.host.send("use a tool");
    finish(&mut c.f.host);
    let shown = c.f.host.view().items.clone();
    assert_eq!(View::of(&c.f.host.conversation).items.len(), shown.len());
    assert!(
        matches!(&shown[1], Item::Tool(step) if step.name == "degenview_add_drawings"),
        "{shown:?}"
    );
}

#[test]
fn a_claude_turn_that_keeps_calling_tools_is_stopped_at_the_step_limit() {
    let mut c = claude_fixture();
    c.f.host.set_source(Source::ClaudeCode);
    c.f.host.send("loop for ever");
    finish(&mut c.f.host);
    assert_eq!(
        c.f.host.view().items.last(),
        Some(&Item::Notice(Notice::StepLimit))
    );
}

#[test]
fn a_message_that_did_not_go_out_stays_in_the_box() {
    let mut f = fixture();
    f.no_tools.store(true, Ordering::Relaxed);
    f.host.set_disclosed();
    f.host.draft().push_str("keep me");
    f.host.send_draft();
    assert!(!f.host.is_running());
    assert_eq!(f.host.draft().as_str(), "keep me");
}
