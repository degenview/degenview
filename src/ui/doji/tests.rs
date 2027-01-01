use super::*;
use crate::host::doji::{AssistantTools, Problem};
use crate::i18n::{Locale, with_locale};
use crate::mcp::confirm::{Operation, Summary};
use crate::model::doji::Source;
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
        Box::new(|_| Ok(Box::new(Says("Hi there.")))),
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
    // A new chat may act, so it offers things to do.
    let words = Screen::words(&settle(&mut screen, &mut f));
    for word in [
        "Doji",
        "Ask",
        "Act",
        "Draw support and resistance on the focused chart",
        "Draw the trades from my CSV file on this chart",
    ] {
        assert!(words.iter().any(|text| text == word), "{word}: {words:?}");
    }
    f.host.set_mode(Mode::Ask);
    let words = Screen::words(&settle(&mut screen, &mut f));
    assert!(
        words
            .iter()
            .any(|text| text == "What is on my charts right now?"),
        "{words:?}"
    );
}

#[test]
fn what_is_sent_is_said_when_the_box_is_turned_to_and_only_once() {
    let mut f = fixture();
    // A host whose user has not read it: one with its own store.
    f.host = DojiHost::new(
        Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        Box::new(|_| Err("not needed".into())),
        Box::new(|_| Ok(Box::new(Says("x")))),
        Box::new(|| None),
        Arc::new(|| {}),
    );
    f.host.set_open(true);
    let mut clicker = Clicker::new(SCREEN);
    let mut body = |ui: &mut egui::Ui| {
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    };
    let said = |clicker: &Clicker| clicker.words().iter().any(|text| text == "Before you ask");
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    assert!(!said(&clicker), "not for having the window open");
    clicker.click_text("Ask for something to be done", &mut body);
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    assert!(said(&clicker), "{:?}", clicker.words());
    clicker.click_text("Got it", &mut body);
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    assert!(!said(&clicker), "{:?}", clicker.words());
}

#[test]
fn a_message_typed_without_a_click_says_what_is_sent_and_waits() {
    let mut f = fixture();
    f.host = DojiHost::new(
        Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        Box::new(|_| Err("not needed".into())),
        Box::new(|_| Ok(Box::new(Says("x")))),
        Box::new(|| None),
        Arc::new(|| {}),
    );
    f.host.set_open(true);
    *f.host.draft() = "hello".into();
    let mut screen = Screen::new(SCREEN);
    let words = Screen::words(&settle(&mut screen, &mut f));
    assert!(
        words.iter().any(|text| text == "Before you ask"),
        "{words:?}"
    );
    f.host.send_draft();
    assert!(!f.host.is_running(), "nothing goes out before Got it");
    assert_eq!(f.host.draft().as_str(), "hello", "what was typed stays");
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

/// The user switches the source in the middle of a long chat and the new one has no key: the card
/// that says so is under the chat, in reach, not at the top of a scrolled-away transcript.
#[test]
fn the_setup_card_stays_in_reach_under_a_long_chat() {
    let mut f = fixture();
    for index in 0..14 {
        f.host.send(&format!("question number {index}"));
        let until = Instant::now() + Duration::from_secs(5);
        while f.host.is_running() {
            f.host.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    *f.problem.lock().unwrap() = Some(Problem::Key(crate::service::llm::ProviderKind::OpenAi));
    let mut clicker = Clicker::new(SCREEN);
    let mut asked = Output::default();
    let mut body = |ui: &mut egui::Ui| {
        asked.open_settings |= show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]).open_settings;
    };
    for _ in 0..4 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click_text("Open Settings", &mut body);
    drop(body);
    assert!(asked.open_settings);
}

#[test]
fn a_long_chat_stays_at_its_end_when_a_question_is_pinned_under_it() {
    let mut f = fixture();
    let finish = |f: &mut Fixture| {
        let until = Instant::now() + Duration::from_secs(5);
        while f.host.is_running() {
            f.host.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    for index in 0..14 {
        f.host.send(&format!("question number {index}"));
        finish(&mut f);
    }
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    // Sent from the box, as a person does, and then a question opens under the chat.
    f.host.draft().push_str("the last question");
    f.state.scroll_to_end = true;
    f.host.send_draft();
    let mut asked = Output::default();
    frame(&mut screen, &mut f, Vec::new(), &[], &mut asked);
    finish(&mut f);
    let open = [pending(7, true)];
    let mut last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    for _ in 0..6 {
        last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    }
    let sent = Screen::rect_of(&last, "the last question").expect("the message");
    let answer = Screen::rect_of(&last, "Allow Once").expect("the question");
    assert!(sent.bottom() < answer.top() - 40.0, "{sent:?} {answer:?}");
}

#[test]
fn the_scroll_bar_of_a_long_chat_scrolls_and_does_not_resize_the_window() {
    let mut f = fixture();
    for index in 0..14 {
        f.host.send(&format!("question number {index}"));
        let until = Instant::now() + Duration::from_secs(5);
        while f.host.is_running() {
            f.host.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    let window = placement::rect(area(), &f.host.window());
    // The bar as it is drawn: the narrow, tall strip at the right of the window.
    let bar = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(shape)
                if shape.rect.width() < 6.0
                    && shape.rect.height() > 20.0
                    && shape.rect.center().x > window.center().x =>
            {
                Some(shape.rect)
            }
            _ => None,
        })
        .expect("the scroll bar");
    // Its outer edge, next to the one that resizes the window.
    let at = pos2(bar.right() - 0.5, bar.center().y);
    drag(&mut screen, &mut f, at, at - vec2(40.0, 200.0));
    assert_eq!(placement::rect(area(), &f.host.window()), window);
    let after = settle(&mut screen, &mut f);
    assert!(
        Screen::words(&after) != Screen::words(&output)
            || Screen::rect_of(&after, "question number 13")
                != Screen::rect_of(&output, "question number 13"),
        "the chat did not move"
    );
}

#[test]
fn a_message_is_sent_with_the_button_and_answered_in_the_chat() {
    let mut f = fixture();
    *f.host.draft() = "hello doji".into();
    // With as many files as a message takes, the button is still there to be clicked.
    for index in 0..degenview_doji::chat::MAX_FILES {
        let name = format!("my_trades_of_the_year_{index}.csv");
        f.host.attach_path(&temp_file(&name, b"a\n"));
    }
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
fn a_full_message_in_the_least_window_leaves_the_setup_button_to_click() {
    let mut f = fixture();
    f.host.set_placement(crate::model::doji::WindowPrefs {
        open: true,
        x: 0.0,
        y: 0.0,
        width: placement::MIN.x,
        height: placement::MIN.y,
        ..crate::model::doji::WindowPrefs::default()
    });
    *f.problem.lock().unwrap() = Some(Problem::Key(crate::service::llm::ProviderKind::OpenAi));
    for index in 0..degenview_doji::chat::MAX_FILES {
        let name = format!("my_trades_of_the_year_{index}.csv");
        f.host.attach_path(&temp_file(&name, b"a\n"));
    }
    let mut asked = false;
    let mut clicker = Clicker::new(SCREEN);
    let mut body = |ui: &mut egui::Ui| {
        asked |= show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]).open_settings;
    };
    for _ in 0..4 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click_text("Open Settings", &mut body);
    assert!(asked);
}

#[test]
fn a_click_on_a_waiting_question_does_not_reach_the_chat_behind_it() {
    let mut f = fixture();
    f.host.set_placement(crate::model::doji::WindowPrefs {
        open: true,
        x: 0.0,
        y: 0.0,
        width: placement::MIN.x,
        height: placement::MIN.y,
        ..crate::model::doji::WindowPrefs::default()
    });
    f.host.attach_path(&temp_file("levels.csv", b"a\n"));
    let waiting = [pending(1, true)];
    let mut clicker = Clicker::new(SCREEN);
    {
        let mut body = |ui: &mut egui::Ui| {
            show(ui.ctx(), &mut f.host, &mut f.state, area(), &waiting);
        };
        for _ in 0..4 {
            clicker.frame(Vec::new(), &mut body);
        }
        // The question's title, where a suggestion of the empty chat would lie under it.
        clicker.click_text(
            "Allow \u{201c}Doji\u{201d} to delete a price alert?",
            &mut body,
        );
    }
    assert!(f.host.draft().is_empty(), "{:?}", f.host.draft());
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
    // On the screen for long enough to be read.
    for _ in 0..8 {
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

/// Two questions are two cards. Once the lower one is answered the other stands where it was, and the
/// second click of a double click must not allow that one too.
#[test]
fn a_double_click_allows_one_question_and_not_the_next_that_takes_its_place() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    let mut open = vec![pending(7, true), pending(8, true)];
    let mut answers = Vec::new();
    let mut run = |open: &mut Vec<PendingView>, events: Vec<egui::Event>| {
        let mut asked = Output::default();
        let drawn = frame(&mut screen, &mut f, events, open, &mut asked);
        if let Some(answer) = asked.answer {
            let (Answer::Allow(id) | Answer::Deny(id)) = answer;
            open.retain(|view| view.id != id);
            answers.push(answer);
        }
        (drawn, answers.clone())
    };
    for _ in 0..8 {
        run(&mut open, Vec::new());
    }
    let lowest = |drawn: &egui::FullOutput| {
        crate::ui::render_tests::painted_texts(drawn)
            .into_iter()
            .filter(|text| text.galley.text() == "Allow Once")
            .map(|text| text.visual_bounding_rect())
            .max_by(|one, other| one.top().total_cmp(&other.top()))
            .expect("a question")
    };
    let at = lowest(&run(&mut open, Vec::new()).0).center();
    let moved = || egui::Event::PointerMoved(at);
    run(&mut open, vec![moved(), press(at, true)]);
    let one = vec![Answer::Allow(8)];
    assert_eq!(run(&mut open, vec![press(at, false)]).1, one);
    // The panel takes the height of the one card left.
    for _ in 0..2 {
        run(&mut open, Vec::new());
    }
    let moved_to = lowest(&run(&mut open, Vec::new()).0);
    assert!(moved_to.contains(at), "{moved_to:?} is not at {at:?}");
    run(&mut open, vec![press(at, true)]);
    assert_eq!(run(&mut open, vec![press(at, false)]).1, one);
    for _ in 0..8 {
        run(&mut open, Vec::new());
    }
    run(&mut open, vec![press(at, true)]);
    let both = vec![Answer::Allow(8), Answer::Allow(7)];
    assert_eq!(run(&mut open, vec![press(at, false)]).1, both);
}

#[test]
fn a_question_is_asked_over_the_list_of_earlier_chats_too() {
    let mut f = fixture();
    f.host.set_history_open(true);
    let mut screen = Screen::new(SCREEN);
    let mut asked = Output::default();
    let open = [pending(9, true)];
    let mut last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    for _ in 0..3 {
        last = frame(&mut screen, &mut f, Vec::new(), &open, &mut asked);
    }
    assert!(Screen::words(&last).iter().any(|text| text == "Allow Once"));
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

/// Only the window in front shows an outside client's dialog, so Doji's own window must while it
/// has the focus, or the question runs out unseen.
#[test]
fn a_question_of_an_outside_client_is_asked_in_dojis_own_window_while_it_is_in_front() {
    let mut f = fixture();
    // The smallest the window of its own can be made.
    let size = egui::Vec2::from(MIN_WINDOW);
    let screen = Screen::new(size);
    let open = [pending(8, false)];
    let mut drawn = |focused: bool| {
        let mut last = None;
        for _ in 0..3 {
            let raw = egui::RawInput {
                viewports: std::iter::once((
                    egui::ViewportId::ROOT,
                    egui::ViewportInfo {
                        focused: Some(focused),
                        ..Default::default()
                    },
                ))
                .collect(),
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = screen.ctx.run_ui(raw, |ui| {
                show_window(ui, &mut f.host, &mut f.state, &open);
            });
            // Only the words are read, so the textures it asked for are never made.
            out.textures_delta.clear();
            last = Some(out);
        }
        last.expect("three frames ran")
    };
    assert!(
        !Screen::words(&drawn(false))
            .iter()
            .any(|text| text == "Allow Once")
    );
    let asked = drawn(true);
    let window = Rect::from_min_size(egui::Pos2::ZERO, size);
    for answer in ["Allow Once", "Deny"] {
        let at = Screen::rect_of(&asked, answer).expect("the dialog offers both answers");
        assert!(window.contains_rect(at), "{answer} at {at:?} in {window:?}");
    }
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
        ..crate::model::doji::WindowPrefs::default()
    });
    let mut screen = Screen::new(SCREEN);
    let output = with_locale(Locale::PSEUDO, || settle(&mut screen, &mut f));
    let words = Screen::words(&output);
    let engine = format!(
        "OpenAI \u{00B7} {}",
        crate::service::llm::ProviderKind::OpenAi.default_model()
    );
    let loose = Screen::untranslated(&words, &["Doji", &engine]);
    assert!(loose.is_empty(), "not through tr!: {loose:?}");
    assert!(
        Screen::truncated_text(&output).is_empty(),
        "cut short: {:?}",
        Screen::truncated_text(&output)
    );
}

/// A signed-out Claude Code and nothing read yet: both rows that can stand over the box.
fn first_use_fixture() -> Fixture {
    let mut f = fixture();
    f.host = DojiHost::new(
        Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        Box::new(|_| Err("not needed".into())),
        Box::new(|_| Ok(Box::new(Says("x")))),
        Box::new(|| None),
        Arc::new(|| {}),
    )
    .with_claude(crate::host::doji::ClaudeLink {
        status: Box::new(|| crate::service::doji::claude::Status::SignedOut),
        start: Box::new(|_| Err("not started in this test".to_owned())),
    });
    f.host.set_source(Source::ClaudeCode);
    f.host.set_open(true);
    f
}

#[test]
fn an_empty_chat_opens_at_its_top_with_rows_over_the_box() {
    let mut f = first_use_fixture();
    *f.host.draft() = "BTC".into();
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    let header = placement::rect(area(), &f.host.window()).top() + HEADER;
    let greeting = Screen::rect_of(&output, "Hi, I'm Doji").expect("the greeting");
    assert!(greeting.top() >= header, "{greeting:?} under {header}");
}

#[test]
fn the_command_to_sign_in_is_copied_from_its_row() {
    let mut f = first_use_fixture();
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    let line = Screen::words(&output)
        .into_iter()
        .find(|word| word.starts_with("Sign in to Claude Code"))
        .expect("the row");
    let row = Screen::rect_of(&output, &line).expect("the row");
    // The button follows the words, a space along.
    let at = pos2(row.right() + 16.0, row.top() + 8.0);
    let mut asked = Output::default();
    let hover = vec![egui::Event::PointerMoved(at)];
    frame(&mut screen, &mut f, hover, &[], &mut asked);
    frame(&mut screen, &mut f, vec![press(at, true)], &[], &mut asked);
    let released = frame(&mut screen, &mut f, vec![press(at, false)], &[], &mut asked);
    assert!(
        released.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text == "claude auth login")
        }),
        "{:?}",
        released.platform_output.commands
    );
}

/// The window with Claude Code to choose from, set to it, and the engine under the title.
fn claude_fixture() -> Fixture {
    let mut f = fixture();
    let host = std::mem::replace(
        &mut f.host,
        DojiHost::new(
            f.store.clone(),
            Box::new(|_| {
                let tools: Arc<dyn AssistantTools> = Arc::new(NoTools);
                Ok(tools)
            }),
            Box::new(|_| Ok(Box::new(Says("Hi there.")))),
            Box::new(|| None),
            Arc::new(|| {}),
        ),
    );
    f.host = host.with_claude(crate::host::doji::ClaudeLink {
        status: Box::new(|| crate::service::doji::claude::Status::Ready {
            path: "/bin/claude".into(),
            version: (2, 1, 332),
        }),
        start: Box::new(|_| Err("not started in this test".to_owned())),
    });
    f.host.set_source(Source::ClaudeCode);
    f.host.set_disclosed();
    f.host.set_open(true);
    f
}

#[test]
fn the_engine_is_under_the_title_whole_at_the_least_size() {
    let mut f = claude_fixture();
    f.host.set_placement(crate::model::doji::WindowPrefs {
        open: true,
        x: 0.0,
        y: 0.0,
        width: placement::MIN.x,
        height: placement::MIN.y,
        ..crate::model::doji::WindowPrefs::default()
    });
    f.host.attach_path(&temp_file("a.txt", b"x"));
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    let words = Screen::words(&output);
    for whole in ["Claude Code", "Ask", "Act", "Send"] {
        assert!(words.iter().any(|w| w == whole), "{whole} in {words:?}");
    }
    // The menus left the box: only the switch, the paperclip and Send are in it.
    assert!(!words.iter().any(|w| w == "Default model"), "{words:?}");
    assert!(
        Screen::truncated_text(&output).is_empty(),
        "cut short: {:?}",
        Screen::truncated_text(&output)
    );
}

#[test]
fn the_title_and_engine_sit_in_the_middle_of_the_header() {
    let mut f = claude_fixture();
    let mut screen = Screen::new(SCREEN);
    let output = settle(&mut screen, &mut f);
    let card = placement::rect(area(), &f.host.window());
    let title = Screen::rect_of(&output, "Doji").expect("title");
    let engine = Screen::rect_of(&output, "Claude Code").expect("engine");
    let above = title.top() - card.top();
    let below = card.top() + HEADER - engine.bottom();
    assert!((above - below).abs() <= 2.0, "{above} above, {below} below");
}

#[test]
fn the_engine_under_the_title_opens_a_menu_of_sources_and_models() {
    let mut f = claude_fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let mut clicker = Clicker::new(SCREEN);
    let mut body = |ui: &mut egui::Ui| {
        let _ = show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click_text("Claude Code", &mut body);
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    let words = clicker.words();
    for row in ["API key", "Default model", "Sonnet", "Opus", "Haiku"] {
        assert!(words.iter().any(|w| w == row), "{row} in {words:?}");
    }
    clicker.click_text("Opus", &mut body);
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    drop(body);
    assert_eq!(f.host.claude_model(), "opus");
    assert_eq!(f.host.engine_label(), "Claude Code \u{00B7} opus");
}

#[test]
fn the_engines_menu_leads_to_settings_with_an_api_key_only() {
    const ROW: &str = "Change model in Settings\u{2026}";
    for source in [Source::ClaudeCode, Source::Api] {
        let mut f = claude_fixture();
        f.host.set_source(source);
        let engine = f.host.engine_label();
        let engine = if source == Source::Api {
            engine
        } else {
            "Claude Code".to_owned()
        };
        let mut screen = Screen::new(SCREEN);
        settle(&mut screen, &mut f);
        let mut clicker = Clicker::new(SCREEN);
        let asked = std::cell::Cell::new(false);
        let mut body = |ui: &mut egui::Ui| {
            let out = show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
            asked.set(asked.get() || out.open_settings);
        };
        for _ in 0..3 {
            clicker.frame(Vec::new(), &mut body);
        }
        clicker.click_text(&engine, &mut body);
        for _ in 0..3 {
            clicker.frame(Vec::new(), &mut body);
        }
        assert!(!asked.get());
        let words = clicker.words();
        if source == Source::ClaudeCode {
            assert!(!words.iter().any(|w| w == ROW), "{words:?}");
            continue;
        }
        // With `DEGENVIEW_GALLERY_DIR` set, the open menu is written out to look at.
        clicker.save("doji-engine-menu", &mut body);
        clicker.click_text(ROW, &mut body);
        assert!(asked.get());
        for _ in 0..3 {
            clicker.frame(Vec::new(), &mut body);
        }
        assert!(!clicker.popup_open(), "the menu closes behind it");
    }
}

fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("doji-ui-attach-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn chosen_files_show_as_pills_that_can_be_taken_back_and_a_refusal_says_why() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let bare = composer::height(&f.host, &f.state);
    f.host.attach_path(&temp_file("levels.csv", b"a,b\n1,2\n"));
    f.host
        .attach_path(&temp_file("picture.png", &[0x89, b'P', 0, 1]));
    assert!(
        composer::height(&f.host, &f.state) > bare,
        "the box grows for the row"
    );
    let output = settle(&mut screen, &mut f);
    let words = Screen::words(&output);
    assert!(words.iter().any(|w| w.contains("levels.csv")), "{words:?}");
    assert!(
        words
            .iter()
            .any(|w| w == "picture.png is not a text file, so Doji cannot read it."),
        "{words:?}"
    );
    f.host.remove_attachment(0);
    assert!(f.host.attachments().is_empty());
    assert_eq!(composer::height(&f.host, &f.state), bare);
}

#[test]
fn a_file_dropped_on_the_window_is_attached_and_one_dropped_elsewhere_is_not() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let file: egui::DroppedFileHandle = Arc::new(Dropped(temp_file("dropped.txt", b"hello")));
    // Outside the card: nothing happens.
    let rect = placement::rect(area(), &f.host.window());
    let away = pos2(rect.left() - 20.0, rect.top() - 20.0).max(pos2(1.0, 1.0));
    let _ = screen.run(vec![egui::Event::PointerMoved(away)], |ui| {
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    });
    assert!(f.host.attachments().is_empty());
    // Over it: attached.
    let at = rect.center();
    let _ = screen.run(vec![egui::Event::PointerMoved(at)], |ui| {
        ui.ctx()
            .input_mut(|input| input.raw.dropped_files = vec![file.clone()]);
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    });
    assert_eq!(f.host.attachments().len(), 1);
    assert_eq!(f.host.attachments()[0].name, "dropped.txt");
}

/// The chart behind reads whatever is dropped as a picture, so what Doji takes must be gone.
#[test]
fn what_is_dropped_on_the_window_is_not_left_for_the_chart() {
    let mut f = fixture();
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let file: egui::DroppedFileHandle = Arc::new(Dropped(temp_file("mine.txt", b"hello")));
    let at = placement::rect(area(), &f.host.window()).center();
    let mut left = None;
    let _ = screen.run(vec![egui::Event::PointerMoved(at)], |ui| {
        ui.ctx()
            .input_mut(|input| input.raw.dropped_files = vec![file.clone()]);
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
        left = Some(ui.input(|input| input.raw.dropped_files.len()));
    });
    assert_eq!(left, Some(0));
}

/// During a file drag the window system reports no pointer, so the desktop's cursor decides.
#[test]
fn a_dragged_file_is_where_the_desktop_cursor_is() {
    let inner = Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 600.0));
    let cursor = Some(pos2(400.0, 300.0));
    assert_eq!(
        drag_point(Some(inner), cursor, None),
        Some(pos2(300.0, 250.0))
    );
    let stale = Some(pos2(5.0, 5.0));
    assert_eq!(
        drag_point(Some(inner), cursor, stale),
        Some(pos2(300.0, 250.0))
    );
    assert_eq!(drag_point(None, cursor, stale), stale);
    assert_eq!(drag_point(Some(inner), None, None), None);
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
    // Files chosen for the next message, and one that was refused.
    f.host
        .attach_path(&temp_file("levels.csv", &b"time,close\n".repeat(900)));
    f.host.attach_path(&temp_file(
        "strategy.pine",
        b"//@version=6\nindicator(\"x\")\n",
    ));
    f.host
        .attach_path(&temp_file("chart.png", &[0x89, b'P', 0, 1]));
    *f.host.draft() = "Which levels in this file matter?".to_owned();
    let output = settle(&mut screen, &mut f);
    screen.save("doji-window-files", output);
    let mut claude = claude_fixture();
    *claude.host.draft() = "draw my buys on the chart".to_owned();
    let output = settle(&mut screen, &mut claude);
    let at = Screen::position_of(&output, "Claude Code").expect("the engine under the title");
    screen.save("doji-window-claude", output);
    // Signed out, and nothing read yet: both lines over the box, in both themes and at the least
    // size.
    let mut fresh = claude_fixture();
    fresh.host = DojiHost::new(
        Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        Box::new(|_| Err("not needed".into())),
        Box::new(|_| Ok(Box::new(Says("x")))),
        Box::new(|| None),
        Arc::new(|| {}),
    )
    .with_claude(crate::host::doji::ClaudeLink {
        status: Box::new(|| crate::service::doji::claude::Status::SignedOut),
        start: Box::new(|_| Err("not started in this test".to_owned())),
    });
    fresh.host.set_source(Source::ClaudeCode);
    fresh.host.set_open(true);
    let output = settle(&mut screen, &mut fresh);
    screen.save("doji-window-signed-out", output);
    *fresh.host.draft() = "draw my buys on the chart".to_owned();
    let output = settle(&mut screen, &mut fresh);
    screen.save("doji-window-first-use", output);
    for (name, app_theme) in [
        (
            "doji-window-first-use-light",
            crate::ui::theme::AppTheme::Light,
        ),
        (
            "doji-window-first-use-least",
            crate::ui::theme::AppTheme::Dark,
        ),
    ] {
        if name.ends_with("least") {
            fresh.host.set_placement(crate::model::doji::WindowPrefs {
                open: true,
                width: placement::MIN.x,
                height: placement::MIN.y,
                ..crate::model::doji::WindowPrefs::default()
            });
        }
        let mut themed = Screen::new(SCREEN);
        crate::ui::theme::apply(&themed.ctx, app_theme);
        let output = settle(&mut themed, &mut fresh);
        themed.save(name, output);
    }
    crate::ui::theme::apply(&screen.ctx, crate::ui::theme::AppTheme::Dark);
    // The menu of the engine, open.
    let mut asked = Output::default();
    let hover = vec![egui::Event::PointerMoved(at)];
    frame(&mut screen, &mut claude, hover, &[], &mut asked);
    frame(
        &mut screen,
        &mut claude,
        vec![press(at, true)],
        &[],
        &mut asked,
    );
    frame(
        &mut screen,
        &mut claude,
        vec![press(at, false)],
        &[],
        &mut asked,
    );
    let mut last = frame(&mut screen, &mut claude, Vec::new(), &[], &mut asked);
    for _ in 0..3 {
        last = frame(&mut screen, &mut claude, Vec::new(), &[], &mut asked);
    }
    screen.save("doji-window-claude-menu", last);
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

/// A chat with a section of tool calls in it.
fn tools_fixture() -> Fixture {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let mut host = DojiHost::new(
        store.clone(),
        Box::new(|_| {
            let tools: Arc<dyn AssistantTools> = Arc::new(Json);
            Ok(tools)
        }),
        Box::new(|_| {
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
    Fixture {
        host,
        state: State::default(),
        store,
        problem: Arc::default(),
    }
}

#[test]
fn a_place_picked_in_the_menu_moves_the_chat_between_frames() {
    use crate::model::doji::Dock;
    let mut f = tools_fixture();
    let mut clicker = Clicker::new(SCREEN);
    // The card and the sidebar in one frame, as a window of the app draws them. Both drawing the
    // chat would trip egui's debug assert on a widget id that changes layers.
    let mut app_window = |ui: &mut egui::Ui| {
        take_up_dock(&mut f.host, &mut f.state);
        let _ = show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
        let _ = show_sidebar(ui, &mut f.host, &mut f.state, &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut app_window);
    }
    clicker.click_text("Used 2 tools", &mut app_window);
    for place in ["Sidebar", "Floating window", "Sidebar", "Separate window"] {
        clicker.click("Where Doji sits", &mut app_window);
        clicker.click_text(place, &mut app_window);
        // The chat is the same one in the new place: what was opened in it stays open.
        if place != "Separate window" {
            let words = clicker.words();
            assert!(
                words.iter().any(|word| word == "List charts"),
                "{place}: {words:?}"
            );
        }
    }
    drop(app_window);
    assert_eq!(f.host.dock(), Dock::Window);
    let mut own_window = |ui: &mut egui::Ui| {
        let _ = show_window(ui, &mut f.host, &mut f.state, &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut own_window);
    }
    clicker.click("Where Doji sits", &mut own_window);
    clicker.click_text("Sidebar", &mut own_window);
    drop(own_window);
    assert_eq!(f.host.dock(), Dock::Sidebar);
}

/// Bubbles and the tool section, shut and opened:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib doji_tools_gallery -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn doji_tools_gallery() {
    let mut f = tools_fixture();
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

#[test]
fn the_card_shrinks_to_a_ball_and_a_click_on_the_ball_opens_it_again() {
    let mut f = fixture();
    let mut clicker = Clicker::new(SCREEN);
    let mut body = |ui: &mut egui::Ui| {
        show(ui.ctx(), &mut f.host, &mut f.state, area(), &[]);
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click("Shrink to a ball", &mut body);
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    // Only the ball is drawn: none of the chat's words.
    assert!(
        !clicker.words().iter().any(|text| text == "Send"),
        "{:?}",
        clicker.words()
    );
    drop(body);
    assert!(f.host.minimized());
    assert!(f.host.is_open());
    assert!(!f.host.shows_chat());
    assert!(f.store.lock().unwrap().doji_window().minimized);
    // The ball's centre, from where it was saved.
    let ball = placement::ball_rect(area(), &f.host.window());
    let at = ball.center();
    let mut screen = Screen::new(SCREEN);
    let mut asked = Output::default();
    frame(
        &mut screen,
        &mut f,
        vec![egui::Event::PointerMoved(at)],
        &[],
        &mut asked,
    );
    for events in [
        Vec::new(),
        vec![press(at, true)],
        vec![press(at, false)],
        Vec::new(),
    ] {
        frame(&mut screen, &mut f, events, &[], &mut asked);
    }
    assert!(!f.host.minimized());
    assert!(f.host.shows_chat());
}

#[test]
fn the_ball_is_dragged_and_keeps_its_place() {
    let mut f = fixture();
    f.host.set_minimized(true);
    let mut screen = Screen::new(SCREEN);
    settle(&mut screen, &mut f);
    let from = placement::ball_rect(area(), &f.host.window()).center();
    drag(&mut screen, &mut f, from, from - vec2(300.0, 200.0));
    let after = placement::ball_rect(area(), &f.host.window()).center();
    assert!((from.x - after.x - 300.0).abs() < 2.0, "{from:?} {after:?}");
    assert!((from.y - after.y - 200.0).abs() < 2.0, "{from:?} {after:?}");
    assert!(f.host.minimized(), "a drag is not a click");
}

#[test]
fn the_toolbar_button_brings_a_ball_back_to_a_card_and_then_hides_it() {
    let mut f = fixture();
    f.host.set_minimized(true);
    f.host.toggle();
    assert!(f.host.is_open() && !f.host.minimized());
    f.host.toggle();
    assert!(!f.host.is_open());
}

#[test]
fn the_places_are_saved_and_only_the_chosen_one_draws() {
    use crate::model::doji::Dock;
    let mut f = fixture();
    f.host.set_dock(Dock::Sidebar);
    assert_eq!(f.store.lock().unwrap().doji_window().dock, Dock::Sidebar);
    // The floating card draws nothing while the sidebar is the place.
    let mut screen = Screen::new(SCREEN);
    let floating = settle(&mut screen, &mut f);
    assert!(!Screen::words(&floating).iter().any(|text| text == "Send"));
    let mut asked = Output::default();
    let side = screen.run(Vec::new(), |ui| {
        let out = show_sidebar(ui, &mut f.host, &mut f.state, &[]);
        asked.open_settings |= out.open_settings;
    });
    assert!(Screen::words(&side).iter().any(|text| text == "Send"));
    // And the window of its own, filling what it is given.
    f.host.set_dock(Dock::Window);
    let own = screen.run(Vec::new(), |ui| {
        show_window(ui, &mut f.host, &mut f.state, &[]);
    });
    assert!(Screen::words(&own).iter().any(|text| text == "Send"));
    let sidebar_again = screen.run(Vec::new(), |ui| {
        show_sidebar(ui, &mut f.host, &mut f.state, &[]);
    });
    assert!(
        !Screen::words(&sidebar_again)
            .iter()
            .any(|text| text == "Send")
    );
}

/// The three places, shrunk and not: `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib
/// doji_docks_gallery -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn doji_docks_gallery() {
    use crate::model::doji::Dock;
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
    f.host.set_minimized(true);
    let ball = settle(&mut screen, &mut f);
    screen.save("doji-ball", ball);
    f.host.set_minimized(false);
    f.host.set_dock(Dock::Sidebar);
    let mut asked = Output::default();
    let mut last = screen.run(Vec::new(), |ui| {
        show_sidebar(ui, &mut f.host, &mut f.state, &[]);
    });
    for _ in 0..3 {
        last = screen.run(Vec::new(), |ui| {
            show_sidebar(ui, &mut f.host, &mut f.state, &[]);
        });
    }
    let _ = &mut asked;
    screen.save("doji-sidebar", last);
}

#[test]
fn the_typing_dots_rise_in_turn_and_rest() {
    use super::transcript::dot_lift;
    // Each dot rises and falls inside a beat and rests for the other half.
    let lifts = |dot| {
        (0..120)
            .map(|step| dot_lift(step as f64 * 0.01, dot))
            .collect::<Vec<_>>()
    };
    for dot in 0..3 {
        let lifts = lifts(dot);
        assert!(lifts.iter().all(|lift| (0.0..=1.0).contains(lift)));
        assert!(
            lifts.iter().any(|lift| *lift > 0.95),
            "dot {dot} never rises"
        );
        assert!(lifts.contains(&0.0), "dot {dot} never rests");
    }
    // The second dot is behind the first.
    let peak = |dot| lifts(dot).iter().position(|lift| *lift > 0.99).unwrap();
    assert!(peak(1) > peak(0));
    assert!(peak(2) > peak(1));
}

/// Doji is not granted paper trading, so nothing it says may promise an order.
#[test]
fn nothing_doji_says_promises_an_order_it_cannot_place() {
    use crate::model::mcp::{Permission, default_in_app_permissions};

    assert!(!default_in_app_permissions().contains(Permission::PaperOrdersPlace));

    let template = include_str!("../../../assets/locales/messages.pot");
    let promising: Vec<String> = template
        .split("\n\n")
        .filter(|entry| {
            entry.contains("#: src/ui/doji/") || entry.contains("#: src/ui/settings/ai.rs")
        })
        .map(|entry| {
            entry
                .lines()
                .filter(|line| !line.starts_with('#'))
                .map(|line| {
                    line.trim_start_matches("msgid ")
                        .trim_start_matches("msgstr ")
                })
                .map(|line| line.trim_matches('"'))
                .collect::<String>()
        })
        .filter(|message| {
            message
                .to_lowercase()
                .split(|letter: char| !letter.is_alphabetic())
                .any(|word| matches!(word, "order" | "orders"))
        })
        .collect();
    assert_eq!(promising, Vec::<String>::new());
}
