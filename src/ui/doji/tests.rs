use super::*;
use crate::host::doji::{AssistantTools, Problem};
use crate::i18n::{Locale, with_locale};
use crate::mcp::confirm::{Operation, Summary};
use crate::store::{SharedStore, Store};
use crate::ui::render_tests::{Clicker, Screen};
use degenview_doji::agent::{Model, ModelError, Reply, Stop, ToolHost, ToolOutcome, ToolSpec};
use degenview_doji::chat::{Conversation, Mode, ToolCall};
use eframe::egui::{self, Rect, Vec2, pos2, vec2};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SCREEN: Vec2 = vec2(1_000.0, 800.0);

struct Says(&'static str);

impl Model for Says {
    fn turn(
        &self,
        _system: &str,
        _conversation: &Conversation,
        _tools: &[ToolSpec],
        _cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError> {
        on_text(self.0);
        Ok(Reply {
            text: self.0.to_owned(),
            calls: Vec::<ToolCall>::new(),
            stop: Stop::End,
        })
    }
}

struct NoTools;

impl ToolHost for NoTools {
    fn specs(&self) -> Vec<ToolSpec> {
        Vec::new()
    }
    fn run(&self, _call: &ToolCall, _cancel: &AtomicBool) -> ToolOutcome {
        ToolOutcome::default()
    }
}

impl AssistantTools for NoTools {
    fn set_mode(&self, _mode: Mode) {}
}

struct Fixture {
    host: DojiHost,
    state: State,
    store: SharedStore,
    problem: Arc<Mutex<Option<Problem>>>,
}

fn fixture() -> Fixture {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let problem: Arc<Mutex<Option<Problem>>> = Arc::default();
    let check = problem.clone();
    let mut host = DojiHost::new(
        store.clone(),
        Box::new(|_| {
            let tools: Arc<dyn AssistantTools> = Arc::new(NoTools);
            Ok(tools)
        }),
        Box::new(|| Ok(Box::new(Says("Hi there.")))),
        Box::new(move || check.lock().unwrap().clone()),
        Arc::new(|| {}),
    );
    host.set_disclosed();
    host.set_open(true);
    Fixture {
        host,
        state: State::default(),
        store,
        problem,
    }
}

fn area() -> Rect {
    Rect::from_min_size(pos2(0.0, 96.0), SCREEN - vec2(0.0, 96.0))
}

/// One frame of the window; what it asked for is added to `asked`.
fn frame(
    screen: &mut Screen,
    f: &mut Fixture,
    events: Vec<egui::Event>,
    pending: &[PendingView],
    asked: &mut Output,
) -> egui::FullOutput {
    screen.run(events, |ui| {
        let out = show(ui.ctx(), &mut f.host, &mut f.state, area(), pending);
        if out.answer.is_some() {
            asked.answer = out.answer;
        }
        asked.open_settings |= out.open_settings;
    })
}

fn settle(screen: &mut Screen, f: &mut Fixture) -> egui::FullOutput {
    let mut asked = Output::default();
    let mut last = frame(screen, f, Vec::new(), &[], &mut asked);
    for _ in 0..3 {
        last = frame(screen, f, Vec::new(), &[], &mut asked);
    }
    last
}

fn press(at: egui::Pos2, down: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: down,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Drags from `from` to `to` in steps, as a hand does.
fn drag(screen: &mut Screen, f: &mut Fixture, from: egui::Pos2, to: egui::Pos2) {
    let mut asked = Output::default();
    frame(
        screen,
        f,
        vec![egui::Event::PointerMoved(from)],
        &[],
        &mut asked,
    );
    frame(screen, f, vec![press(from, true)], &[], &mut asked);
    for step in 1..=6 {
        let at = from + (to - from) * (step as f32 / 6.0);
        frame(
            screen,
            f,
            vec![egui::Event::PointerMoved(at)],
            &[],
            &mut asked,
        );
    }
    frame(screen, f, vec![press(to, false)], &[], &mut asked);
    for _ in 0..2 {
        frame(screen, f, Vec::new(), &[], &mut asked);
    }
}

fn pending(id: u64, in_app: bool) -> PendingView {
    PendingView {
        id,
        client_name: "Doji".into(),
        in_app,
        summary: Summary::new(Operation::DeleteAlert, "BTC/USDT crosses above 70000"),
        expires_in: Duration::from_secs(100),
    }
}

#[test]
fn a_closed_window_draws_nothing() {
    let mut f = fixture();
    f.host.set_open(false);
    let mut screen = Screen::new(SCREEN);
    let words = Screen::words(&settle(&mut screen, &mut f));
    assert!(words.is_empty(), "{words:?}");
}

#[test]
fn an_open_window_offers_the_modes_and_things_to_try() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    let words = Screen::words(&settle(&mut screen, &mut f));
    for word in ["Doji", "Ask", "Act", "What is on my charts right now?"] {
        assert!(words.iter().any(|text| text == word), "{word}: {words:?}");
    }
    f.host.set_mode(Mode::Act);
    let words = Screen::words(&settle(&mut screen, &mut f));
    assert!(
        words
            .iter()
            .any(|text| text == "Draw support and resistance on the focused chart"),
        "{words:?}"
    );
}

#[test]
fn nothing_is_asked_until_the_user_has_read_what_is_sent() {
    let mut f = fixture();
    f.host.set_disclosed();
    let mut fresh = fixture();
    // A host whose user has not read the card: build one with its own store.
    fresh.host = DojiHost::new(
        Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        Box::new(|_| Err("not needed".into())),
        Box::new(|| Ok(Box::new(Says("x")))),
        Box::new(|| None),
        Arc::new(|| {}),
    );
    fresh.host.set_open(true);
    let mut screen = Screen::new(SCREEN);
    let words = Screen::words(&settle(&mut screen, &mut fresh));
    assert!(
        words.iter().any(|text| text == "Before you ask"),
        "{words:?}"
    );
    *fresh.host.draft() = "hello".into();
    fresh.host.send_draft();
    assert!(!fresh.host.is_running(), "nothing goes out before Got it");
    assert_eq!(fresh.host.draft().as_str(), "hello", "what was typed stays");
}

#[test]
fn a_missing_key_says_so_and_the_card_opens_settings() {
    let mut f = fixture();
    *f.problem.lock().unwrap() = Some(Problem::Key(crate::service::llm::ProviderKind::OpenAi));
    let mut clicker = Clicker::new(SCREEN);
    let mut asked = Output::default();
    let mut body = |ui: &mut egui::Ui| {
        asked.open_settings |= show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]).open_settings;
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    assert!(
        clicker
            .words()
            .iter()
            .any(|text| text == "Add your OpenAI API key in Settings ▸ AI."),
        "{:?}",
        clicker.words()
    );
    clicker.click_text("Open Settings", &mut body);
    drop(body);
    assert!(asked.open_settings);
}

#[test]
fn a_message_is_sent_with_the_button_and_answered_in_the_chat() {
    let mut f = fixture();
    *f.host.draft() = "hello doji".into();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let mut clicker = Clicker::new(SCREEN);
    {
        let mut body = |ui: &mut egui::Ui| {
            show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
        };
        for _ in 0..3 {
            clicker.frame(Vec::new(), &mut body);
        }
        clicker.click_text("Send", &mut body);
    }
    let until = Instant::now() + Duration::from_secs(5);
    while f.host.is_running() {
        let mut body = |ui: &mut egui::Ui| {
            show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
        };
        clicker.frame(Vec::new(), &mut body);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut body = |ui: &mut egui::Ui| {
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    let words = clicker.words();
    assert!(words.iter().any(|text| text == "hello doji"), "{words:?}");
    assert!(
        words.iter().any(|text| text.contains("Hi there.")),
        "{words:?}"
    );
    assert!(f.host.draft().is_empty());
    assert_eq!(f.store.lock().unwrap().doji_history().chats().len(), 1);
}

#[test]
fn the_header_drags_the_window_and_the_place_is_saved_on_release() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let start = placement::rect(area(), &f.host.window());
    let grip = pos2(start.center().x, start.min.y + 20.0);
    drag(&mut screen, &mut f, grip, grip - vec2(300.0, 250.0));
    let moved = placement::rect(area(), &f.host.window());
    assert!(moved.min.x < start.min.x - 200.0, "{start:?} -> {moved:?}");
    assert!(moved.min.y < start.min.y - 100.0, "{start:?} -> {moved:?}");
    assert_eq!(moved.size(), start.size());
    assert!(f.host.is_open());
    // Kept for the next launch.
    assert_eq!(f.store.lock().unwrap().doji_window(), f.host.window());
}

#[test]
fn a_corner_resizes_the_window_and_stops_at_the_least_size() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let start = placement::rect(area(), &f.host.window());
    let corner = start.left_top() + vec2(4.0, 4.0);
    drag(&mut screen, &mut f, corner, corner - vec2(60.0, 40.0));
    let grown = placement::rect(area(), &f.host.window());
    assert!(
        grown.width() > start.width() + 40.0,
        "{start:?} -> {grown:?}"
    );
    assert!(grown.height() > start.height() + 20.0);
    assert_eq!(grown.max, start.max, "the opposite corner stays");
    let corner = grown.left_top() + vec2(4.0, 4.0);
    drag(&mut screen, &mut f, corner, corner + vec2(900.0, 900.0));
    let least = placement::rect(area(), &f.host.window());
    assert_eq!(least.size(), placement::MIN);
}

#[test]
fn a_question_of_the_tools_is_asked_in_the_window_and_answered_there() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let mut clicker = Clicker::new(SCREEN);
    let open = [pending(7, true)];
    let answer = Mutex::new(None);
    let mut body = |ui: &mut egui::Ui| {
        if let Some(given) = show(ui.ctx(), &mut f.host, &mut f.state, area(), &open).answer {
            *answer.lock().unwrap() = Some(given);
        }
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    let words = clicker.words();
    assert!(
        words
            .iter()
            .any(|text| text.contains("Allow “Doji” to delete a price alert?")),
        "{words:?}"
    );
    clicker.click_text("Allow Once", &mut body);
    drop(body);
    assert_eq!(*answer.lock().unwrap(), Some(Answer::Allow(7)));
}

#[test]
fn a_question_of_an_outside_client_is_not_asked_in_the_window() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    let mut asked = Output::default();
    let open = [pending(8, false)];
    let mut last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    for _ in 0..3 {
        last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    }
    assert!(!Screen::words(&last).iter().any(|text| text == "Allow Once"));
}

#[test]
fn earlier_chats_are_listed_and_reopened() {
    let mut f = fixture();
    f.host.send("first question");
    let until = Instant::now() + Duration::from_secs(5);
    while f.host.is_running() {
        f.host.poll();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    f.host.new_chat();
    let mut clicker = Clicker::new(SCREEN);
    let mut body = |ui: &mut egui::Ui| {
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click("Earlier chats", &mut body);
    assert!(
        clicker.words().iter().any(|text| text == "first question"),
        "{:?}",
        clicker.words()
    );
    clicker.click_text("first question", &mut body);
    drop(body);
    assert!(!f.host.history_open());
    assert_eq!(f.host.view().items.len(), 2);
}

#[test]
fn closing_the_window_from_its_header_saves_that() {
    let mut f = fixture();
    let mut clicker = Clicker::new(SCREEN);
    let mut body = |ui: &mut egui::Ui| {
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click("Close Doji", &mut body);
    drop(body);
    assert!(!f.host.is_open());
    assert!(!f.store.lock().unwrap().doji_window().open);
}

#[test]
fn every_word_follows_the_language_and_fits_at_the_least_size() {
    let mut f = fixture();
    f.host.set_placement(crate::model::doji::WindowPrefs {
        open: true,
        x: 0.0,
        y: 0.0,
        width: placement::MIN.x,
        height: placement::MIN.y,
    });
    let mut screen = Screen::new(SCREEN);
    let output = with_locale(Locale::PSEUDO, || settle(&mut screen, &mut f));
    let words = Screen::words(&output);
    let loose = Screen::untranslated(&words, &["Doji"]);
    assert!(loose.is_empty(), "not through tr!: {loose:?}");
    assert!(
        Screen::truncated_text(&output).is_empty(),
        "cut short: {:?}",
        Screen::truncated_text(&output)
    );
}

/// The pictures of the window, for the gallery:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib doji_window_gallery -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn doji_window_gallery() {
    let mut f = fixture();
    f.host.set_mode(Mode::Act);
    f.host
        .send("Which of my charts is closest to its 50-day average?");
    let until = Instant::now() + Duration::from_secs(5);
    while f.host.is_running() {
        f.host.poll();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    screen.save("doji-window", output);
    // A fresh chat, with a question of the tools waiting.
    f.host.new_chat();
    let open = [pending(7, true)];
    let mut asked = Output::default();
    let mut last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    for _ in 0..3 {
        last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    }
    screen.save("doji-window-question", last);
    f.host.set_mode(Mode::Ask);
    let output = settle(&mut screen, &mut f);
    screen.save("doji-window-empty", output);
}

/// A model that calls two tools, then answers.
struct CallsThenSays {
    turns: Mutex<usize>,
}

impl Model for CallsThenSays {
    fn turn(
        &self,
        _system: &str,
        _conversation: &Conversation,
        _tools: &[ToolSpec],
        _cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError> {
        let mut turns = self.turns.lock().unwrap();
        *turns += 1;
        if *turns == 1 {
            return Ok(Reply {
                text: "Let me look at your charts.".to_owned(),
                calls: vec![
                    ToolCall {
                        id: "a".to_owned(),
                        name: "degenview_list_charts".to_owned(),
                        input: serde_json::json!({"workspace_id": "1"}),
                    },
                    ToolCall {
                        id: "b".to_owned(),
                        name: "degenview_add_drawings".to_owned(),
                        input: serde_json::json!({"chart_id": "1", "drawings": [{"kind": "horizontal_line", "price": 64250.5}]}),
                    },
                ],
                stop: Stop::ToolUse,
            });
        }
        let text = "BTC/USDT is closest to its 50-day average, about **1.2%** above it. I drew a line at 64,250.\n\n- ETH/USDT: 3.4% above\n- SOL/USDT: 7.9% below";
        on_text(text);
        Ok(Reply {
            text: text.to_owned(),
            calls: Vec::new(),
            stop: Stop::End,
        })
    }
}

struct Json;

impl ToolHost for Json {
    fn specs(&self) -> Vec<ToolSpec> {
        Vec::new()
    }
    fn run(&self, call: &ToolCall, _cancel: &AtomicBool) -> ToolOutcome {
        ToolOutcome {
            content: if call.name.ends_with("list_charts") {
                r#"{"charts":[{"chart_id":"1","symbol":"BTCUSDT","timeframe":"4h"},{"chart_id":"2","symbol":"ETHUSDT","timeframe":"1h"}]}"#
            } else {
                r#"{"chart_id":"1","drawing_ids":["1","2","3","4"],"drawings":[{"anchor_count":1,"anchors":[{"price":64250.5}]}]}"#
            }
            .to_owned(),
            ..ToolOutcome::default()
        }
    }
}

impl AssistantTools for Json {
    fn set_mode(&self, _mode: Mode) {}
}

/// Bubbles and the tool section, shut and opened:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib doji_tools_gallery -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn doji_tools_gallery() {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let mut host = DojiHost::new(
        store.clone(),
        Box::new(|_| {
            let tools: Arc<dyn AssistantTools> = Arc::new(Json);
            Ok(tools)
        }),
        Box::new(|| {
            Ok(Box::new(CallsThenSays {
                turns: Mutex::new(0),
            }))
        }),
        Box::new(|| None),
        Arc::new(|| {}),
    );
    host.set_disclosed();
    host.set_open(true);
    host.set_mode(Mode::Act);
    host.send("Which of my charts is closest to its 50-day average, and draw it?");
    let until = Instant::now() + Duration::from_secs(5);
    while host.is_running() {
        host.poll();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut f = Fixture {
        host,
        state: State::default(),
        store,
        problem: Arc::default(),
    };
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    screen.save("doji-tools-shut", output);
    if let Ok(clicks) = std::env::var("DOJI_CLICK") {
        // `x,y;x,y`: each is clicked in turn.
        for at in clicks.split(';') {
            let (x, y) = at.split_once(',').expect("x,y");
            let at = pos2(x.parse().unwrap(), y.parse().unwrap());
            let mut asked = Output::default();
            for second in 0..2 {
                let events = if second == 0 {
                    vec![
                        egui::Event::PointerMoved(at),
                        press(at, true),
                        press(at, false),
                    ]
                } else {
                    Vec::new()
                };
                frame(&mut screen, &mut f, events, &[], &mut asked);
            }
        }
        let output = settle(&mut screen, &mut f);
        screen.save("doji-tools-open", output);
    }
}
