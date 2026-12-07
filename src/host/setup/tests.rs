//! The assistant from look to close, on raw egui frames over an in-memory store and a look that
//! answers with a survey the test wrote: when it shows, what it records as shown, what each way of
//! closing it leaves, and what it hands the app.

use super::*;
use crate::model::setup::{Occasion, Page};
use crate::model::tradingview::library::Contents;
use crate::service::fundamentals;
use crate::service::keychain::shared_stores::SharedStores;
use crate::service::work_queue::wait_until;
use crate::store::Store;
use crate::ui::kit::focus::testing::key;
use crate::ui::render_tests::Clicker;
use eframe::egui::{Event, Id, Key, Modifiers, Ui, pos2, vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn survey(available: &[StepKey]) -> Survey {
    Survey {
        available: available.to_vec(),
        ..Survey::default()
    }
}

fn found() -> Contents {
    Contents {
        layouts: vec!["Main".into()],
        drawings: 2,
        ..Contents::default()
    }
}

/// The screen, the store and the forms an assistant is built over.
struct Rig {
    store: SharedStore,
    forms: SharedForms,
    sync: SyncHost,
    clicker: Clicker,
    /// No other test saves a key while this one looks at what is set up.
    keys: SharedStores,
}

impl Rig {
    fn new() -> Self {
        let keys = SharedStores::take();
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("a store")));
        let sync = SyncHost::new(
            store.clone(),
            None,
            None,
            std::env::temp_dir().join("degenview-host-setup"),
            Arc::new(|| {}),
        );
        let clicker = Clicker::new(vec2(1200.0, 800.0));
        egui_extras::install_image_loaders(&clicker.context());
        Self {
            store,
            forms: SharedForms::default(),
            sync,
            clicker,
            keys,
        }
    }

    fn ctx(&self) -> egui::Context {
        self.clicker.context()
    }

    /// An assistant whose looks answer `survey` once `held` is false.
    fn looking(&self, survey: Survey, held: &Arc<AtomicBool>) -> SetupAssistant {
        let held = Arc::clone(held);
        SetupAssistant::with_look(
            self.store.clone(),
            self.forms.clone(),
            self.sync.clone(),
            &self.ctx(),
            move || {
                while held.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                survey.clone()
            },
        )
    }

    /// An assistant whose launch look has answered, and been taken in.
    fn assistant(&self, survey: Survey) -> SetupAssistant {
        let assistant = self.looking(survey, &Arc::new(AtomicBool::new(false)));
        wait_until("the look never ended", || {
            assistant.poll();
            !matches!(*lock(&assistant.state), State::Looking(_))
        });
        assistant
    }

    /// One frame of a window in which `assistant` is drawn; what it handed the app.
    fn frame(&mut self, assistant: &SetupAssistant, events: Vec<Event>) -> Option<Outcome> {
        let mut outcome = None;
        self.clicker.frame(events, &mut |ui: &mut Ui| {
            outcome = outcome.or(assistant.show(ui.ctx()));
        });
        outcome
    }

    /// Frames until the sheet is live and has been up past the delay a sheet nobody asked for keeps
    /// before Return answers.
    fn settle(&mut self, assistant: &SetupAssistant) {
        for _ in 0..8 {
            self.frame(assistant, Vec::new());
        }
    }

    /// Clicks the button `name`; what the app was handed meanwhile.
    fn click(&mut self, assistant: &SetupAssistant, name: &str) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        self.clicker.click(name, &mut |ui: &mut Ui| {
            outcomes.extend(assistant.show(ui.ctx()));
        });
        outcomes
    }

    /// Whether a sheet was drawn on the last frame.
    fn on_screen(&self) -> bool {
        self.ctx()
            .memory(|memory| memory.top_modal_layer())
            .is_some()
    }

    fn seen(&self) -> Seen {
        seen(&self.store)
    }
}

fn is_idle(assistant: &SetupAssistant) -> bool {
    matches!(*lock(&assistant.state), State::Idle)
}

fn is_waiting(assistant: &SetupAssistant) -> bool {
    matches!(*lock(&assistant.state), State::Waiting(_))
}

/// The page on show, when the assistant is open.
fn page(assistant: &SetupAssistant) -> Option<Page> {
    match &*lock(&assistant.state) {
        State::Open(session) => Some(session.plan.page()),
        _ => None,
    }
}

fn plan_of(assistant: &SetupAssistant) -> Plan {
    match &*lock(&assistant.state) {
        State::Open(session) => session.plan.clone(),
        _ => panic!("the assistant is not open"),
    }
}

/// Jumps the open assistant to `step`, as a click on its row would.
fn go_to(assistant: &SetupAssistant, step: StepKey) {
    match &mut *lock(&assistant.state) {
        State::Open(session) => session.plan.show(step),
        _ => panic!("the assistant is not open"),
    }
}

fn press(pressed: Key) -> Vec<Event> {
    vec![key(pressed, Modifiers::NONE)]
}

#[test]
fn what_is_asked_is_recorded_as_shown_once_it_is_on_screen() {
    let mut rig = Rig::new();
    let first = rig.assistant(survey(&[StepKey::Alpaca, StepKey::Oanda]));
    assert!(is_waiting(&first));
    assert_eq!(rig.seen(), Seen::default(), "nothing was on screen yet");

    rig.settle(&first);
    assert!(rig.on_screen());
    // Every step of the sheet, not only the one on the page: closing it any way never asks again.
    assert!(rig.seen().contains(StepKey::Alpaca) && rig.seen().contains(StepKey::Oanda));

    let second = rig.assistant(survey(&[StepKey::Alpaca, StepKey::Oanda]));
    assert!(
        is_idle(&second),
        "a computer that has seen the steps is not asked again"
    );
}

#[test]
fn nothing_is_asked_when_everything_is_set_up_or_there_is_nothing_to_set_up() {
    let rig = Rig::new();
    let done = Survey {
        done: [StepKey::Alpaca, StepKey::Oanda].into(),
        ..survey(&[StepKey::Alpaca, StepKey::Oanda])
    };
    assert!(is_idle(&rig.assistant(done)));
    assert!(is_idle(&rig.assistant(survey(&[]))));
    assert_eq!(
        rig.seen(),
        Seen::default(),
        "an assistant never shown records nothing"
    );
}

#[test]
fn a_step_found_later_reopens_the_assistant_as_something_new_with_only_that_step() {
    let mut rig = Rig::new();
    let first = rig.assistant(survey(&[StepKey::Alpaca, StepKey::Oanda]));
    rig.settle(&first);
    rig.click(&first, "Set Up Later");
    assert!(is_idle(&first));

    let mut later = survey(&[StepKey::Alpaca, StepKey::Oanda, StepKey::TradingView]);
    later.tradingview = Some(found());
    let second = rig.assistant(later);
    rig.settle(&second);
    let plan = plan_of(&second);
    assert_eq!(plan.occasion(), Occasion::New);
    assert_eq!(plan.steps().collect::<Vec<_>>(), [StepKey::TradingView]);
    assert!(rig.seen().contains(StepKey::TradingView));
}

#[test]
fn escape_closes_it_and_a_new_assistant_does_not_reopen_it() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca]));
    rig.settle(&assistant);
    assert!(page(&assistant).is_some());
    rig.frame(&assistant, press(Key::Escape));
    assert!(is_idle(&assistant));
    assert!(is_idle(&rig.assistant(survey(&[StepKey::Alpaca]))));
}

#[test]
fn set_up_later_closes_it_and_a_new_assistant_does_not_reopen_it() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca]));
    rig.settle(&assistant);
    assert_eq!(rig.click(&assistant, "Set Up Later"), []);
    assert!(is_idle(&assistant));
    assert!(is_idle(&rig.assistant(survey(&[StepKey::Alpaca]))));
}

#[test]
fn it_is_not_closed_by_a_stray_return_or_a_click_beside_it_and_return_can_start_it() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca]));
    // The frame that shows it, and the Return that may have been meant for something else.
    rig.frame(&assistant, Vec::new());
    rig.frame(&assistant, press(Key::Enter));
    assert_eq!(
        page(&assistant),
        Some(Page::Welcome),
        "a sheet nobody asked for waits a moment"
    );

    rig.settle(&assistant);
    rig.clicker.click_at(pos2(5.0, 5.0), &mut |ui: &mut Ui| {
        assistant.show(ui.ctx());
    });
    assert_eq!(
        page(&assistant),
        Some(Page::Welcome),
        "a click beside it is not an answer"
    );

    rig.settle(&assistant);
    rig.frame(&assistant, press(Key::Enter));
    assert_eq!(
        page(&assistant),
        Some(Page::Step(StepKey::Alpaca)),
        "Return answers with the page's main button once the sheet has settled"
    );
}

#[test]
fn a_step_that_is_set_up_is_skipped_by_next_and_still_reached_by_back() {
    let mut rig = Rig::new();
    rig.keys
        .coinmarketcap()
        .save("a key")
        .expect("saved in memory");
    let assistant = rig.assistant(survey(&[
        StepKey::Alpaca,
        StepKey::CoinMarketCap,
        StepKey::SecEdgar,
    ]));
    rig.settle(&assistant);
    rig.click(&assistant, "Get Started");
    assert_eq!(page(&assistant), Some(Page::Step(StepKey::Alpaca)));
    rig.click(&assistant, "Skip");
    assert_eq!(
        page(&assistant),
        Some(Page::Step(StepKey::SecEdgar)),
        "CoinMarketCap has its key"
    );
    rig.click(&assistant, "Back");
    assert_eq!(page(&assistant), Some(Page::Step(StepKey::CoinMarketCap)));
}

#[test]
fn a_key_saved_while_the_sheet_is_open_sets_its_step_up_at_once() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[
        StepKey::Alpaca,
        StepKey::CoinMarketCap,
        StepKey::SecEdgar,
    ]));
    rig.settle(&assistant);
    rig.click(&assistant, "Get Started");
    assert_eq!(page(&assistant), Some(Page::Step(StepKey::Alpaca)));
    // Saved while the sheet is up, from Settings in another window.
    rig.keys.coinmarketcap().save("a key").expect("saved");
    rig.frame(&assistant, Vec::new());
    rig.click(&assistant, "Skip");
    assert_eq!(page(&assistant), Some(Page::Step(StepKey::SecEdgar)));
}

#[test]
fn it_waits_for_a_window_with_no_other_sheet_over_it() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca]));
    // The sheet over the window is drawn first, so the assistant finds it there on every frame.
    let under_another = |rig: &mut Rig, ask: bool| {
        rig.clicker.frame(Vec::new(), &mut |ui: &mut Ui| {
            egui::Modal::new(Id::unique("another-sheet")).show(ui.ctx(), |ui| {
                ui.label("Another sheet");
            });
            if ask {
                assistant.show(ui.ctx());
            }
        });
    };
    under_another(&mut rig, false);
    for _ in 0..6 {
        under_another(&mut rig, true);
    }
    assert!(is_waiting(&assistant));
    assert_eq!(rig.seen(), Seen::default(), "not on screen, so not shown");

    rig.settle(&assistant);
    assert!(page(&assistant).is_some(), "the other sheet is gone");
    assert!(rig.seen().contains(StepKey::Alpaca));
}

#[test]
fn it_waits_while_a_field_has_the_keyboard() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca]));
    let typing = Id::unique("a-field-of-the-window");
    let draw = |rig: &mut Rig| {
        rig.clicker.frame(Vec::new(), &mut |ui: &mut Ui| {
            let mut text = String::new();
            ui.add(egui::TextEdit::singleline(&mut text).id(typing))
                .request_focus();
            assistant.show(ui.ctx());
        });
    };
    for _ in 0..4 {
        draw(&mut rig);
    }
    assert!(is_waiting(&assistant));
}

#[test]
fn opened_by_hand_it_lists_every_step_whether_or_not_they_were_shown_or_set_up() {
    let mut rig = Rig::new();
    let all = [StepKey::Alpaca, StepKey::Oanda, StepKey::CoinMarketCap];
    let everything = Survey {
        done: all.into(),
        from_env: all.into(),
        ..survey(&all)
    };
    let held = Arc::new(AtomicBool::new(false));
    mark_seen(&rig.store, &all);
    let assistant = rig.looking(everything, &held);
    wait_until("the look never ended", || {
        assistant.poll();
        !matches!(*lock(&assistant.state), State::Looking(_))
    });
    assert!(
        is_idle(&assistant),
        "all seen and all set up: nothing to ask"
    );

    // The look this starts waits until the test lets it answer.
    held.store(true, Ordering::SeqCst);
    assistant.open(&rig.ctx());
    rig.settle(&assistant);
    assert_eq!(page(&assistant), Some(Page::Welcome));
    match &*lock(&assistant.state) {
        State::Open(session) => assert!(session.survey.is_none(), "still looking"),
        _ => panic!("open"),
    }
    let looking = rig.clicker.words();
    assert!(
        !looking.iter().any(|word| word == "Oanda"),
        "no list until the look answers: {looking:?}"
    );
    // Opening it again changes nothing.
    assistant.open(&rig.ctx());
    assert_eq!(page(&assistant), Some(Page::Welcome));

    held.store(false, Ordering::SeqCst);
    wait_until("the look never answered", || assistant.poll());
    let plan = plan_of(&assistant);
    assert_eq!(plan.occasion(), Occasion::Opened);
    assert_eq!(plan.steps().collect::<Vec<_>>(), all);
    assert_eq!(plan.page(), Page::Welcome);
    rig.settle(&assistant);
    let listed = rig.clicker.words();
    assert!(
        listed.iter().any(|word| word == "Oanda"),
        "the list shows the steps: {listed:?}"
    );

    // Past the welcome, opening it again leaves the person where they are.
    rig.click(&assistant, "Get Started");
    let moved = page(&assistant);
    assert_ne!(moved, Some(Page::Welcome));
    assistant.open(&rig.ctx());
    assert_eq!(page(&assistant), moved);
}

#[test]
fn opened_by_hand_while_the_launch_look_still_runs_it_shows_the_welcome_at_once() {
    let mut rig = Rig::new();
    let held = Arc::new(AtomicBool::new(true));
    let assistant = rig.looking(survey(&[StepKey::Alpaca, StepKey::Oanda]), &held);
    assistant.open(&rig.ctx());
    rig.settle(&assistant);
    assert_eq!(page(&assistant), Some(Page::Welcome));
    held.store(false, Ordering::SeqCst);
    wait_until("the look never answered", || assistant.poll());
    let plan = plan_of(&assistant);
    assert_eq!(plan.occasion(), Occasion::Opened);
    assert_eq!(plan.steps().count(), 2);
}

#[test]
fn a_launch_sheet_opened_by_hand_before_it_showed_keeps_the_survey_it_has() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca]));
    assert!(is_waiting(&assistant));
    assistant.open(&rig.ctx());
    rig.settle(&assistant);
    assert_eq!(plan_of(&assistant).occasion(), Occasion::Opened);
    assert!(rig.seen().contains(StepKey::Alpaca));
}

#[test]
fn the_import_opened_by_hand_counts_as_shown_and_puts_an_open_assistant_away() {
    let mut rig = Rig::new();
    let mut with_import = survey(&[StepKey::Alpaca, StepKey::TradingView]);
    with_import.tradingview = Some(found());
    let assistant = rig.assistant(with_import);
    rig.settle(&assistant);
    assert!(page(&assistant).is_some());
    assistant.step_aside(StepKey::TradingView);
    assert!(is_idle(&assistant));
    assert!(rig.seen().contains(StepKey::TradingView));
}

#[test]
fn an_assistant_still_waiting_decides_again_when_the_import_was_opened_by_hand() {
    let mut rig = Rig::new();
    let mut only_import = survey(&[StepKey::TradingView]);
    only_import.tradingview = Some(found());
    let assistant = rig.assistant(only_import);
    assert!(is_waiting(&assistant));
    // The import is opened from a layout menu, which only knows the store.
    mark_seen(&rig.store, &[StepKey::TradingView]);
    rig.settle(&assistant);
    assert!(is_idle(&assistant), "nothing is left to ask");
    assert!(!rig.on_screen());
}

#[test]
fn choosing_what_to_import_closes_the_assistant_and_asks_the_app_for_the_import() {
    let mut rig = Rig::new();
    let mut with_import = survey(&[StepKey::Alpaca, StepKey::TradingView]);
    with_import.tradingview = Some(found());
    let assistant = rig.assistant(with_import);
    rig.settle(&assistant);
    go_to(&assistant, StepKey::TradingView);
    rig.settle(&assistant);
    let outcomes = rig.click(&assistant, "Choose What to Import");
    assert_eq!(outcomes, [Outcome::ImportTradingView]);
    assert!(is_idle(&assistant));
}

#[test]
fn an_address_typed_in_the_assistant_reaches_the_store_and_the_forms_inputs() {
    let mut rig = Rig::new();
    let assistant = rig.assistant(survey(&[StepKey::Alpaca, StepKey::SecEdgar]));
    rig.settle(&assistant);
    go_to(&assistant, StepKey::SecEdgar);
    rig.settle(&assistant);
    let ctx = rig.ctx();
    let edit = Id::unique("settings-field").with("sec-contact");
    ctx.memory_mut(|memory| memory.request_focus(edit));
    rig.frame(&assistant, Vec::new());
    rig.frame(&assistant, Vec::new());
    rig.frame(&assistant, vec![Event::Text("jane@example.com".into())]);
    // Leaving the field saves it at once.
    ctx.memory_mut(|memory| memory.surrender_focus(edit));
    for _ in 0..4 {
        rig.frame(&assistant, Vec::new());
    }
    assert_eq!(
        lock(&rig.store).setting::<String>(fundamentals::CONTACT_KEY),
        Some("jane@example.com".to_owned())
    );
    assert_eq!(
        rig.forms.inputs(&lock(&rig.store)).sec_contact,
        "jane@example.com",
        "Settings reads the same value"
    );
    // The step counts as set up on the next frame: going back and on passes it.
    rig.click(&assistant, "Back");
    assert_eq!(page(&assistant), Some(Page::Step(StepKey::Alpaca)));
    rig.click(&assistant, "Skip");
    assert_eq!(page(&assistant), Some(Page::Finish));
}

#[test]
fn marking_steps_shown_keeps_the_names_a_newer_build_wrote() {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("a store")));
    lock(&store)
        .set_setting(SEEN_KEY, &["ai", "alpaca", "from-a-newer-build"])
        .expect("saved");
    mark_seen(&store, &[StepKey::Oanda]);
    mark_seen(&store, &[StepKey::Oanda, StepKey::Tiingo]);
    assert_eq!(
        lock(&store).setting::<Vec<String>>(SEEN_KEY),
        Some(
            ["ai", "alpaca", "from-a-newer-build", "oanda", "tiingo"]
                .map(str::to_owned)
                .to_vec()
        )
    );
}

#[test]
fn a_saved_value_that_cannot_be_read_is_replaced_not_kept() {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("a store")));
    lock(&store)
        .set_setting(SEEN_KEY, &"not a list")
        .expect("saved");
    assert_eq!(seen(&store), Seen::default());
    mark_seen(&store, &[StepKey::Sync]);
    assert!(seen(&store).contains(StepKey::Sync));
}
