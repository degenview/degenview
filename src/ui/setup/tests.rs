use super::*;
use crate::host::sync::{SyncHost, SyncView};
use crate::model::setup::{Occasion, Page, Plan, StepKey, StepSet};
use crate::model::tradingview::library::Contents;
use crate::ui::accessibility::AccessNodes;
use crate::ui::kit::focus::testing::key;
use crate::ui::render_tests::{Clicker, Screen};
use eframe::egui::{Event, Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::RefCell;
use std::sync::Arc;

/// The window the sheet is drawn in unless a test says otherwise.
pub(super) const WINDOW: Vec2 = vec2(1200.0, 800.0);
/// The smallest window the app opens.
pub(super) const SMALLEST: Vec2 = vec2(620.0, 420.0);
/// The steps a Mac with everything on offers.
pub(super) const ALL: [StepKey; 7] = StepKey::ORDER;

/// What the sheet reads that is not the plan: saved values, a sync host that is not running and what it
/// would draw.
pub(super) struct Fixture {
    pub sync: SyncHost,
    pub sync_view: SyncView,
    pub inputs: FormInputs,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let store = Arc::new(std::sync::Mutex::new(
            crate::store::Store::open_in_memory().expect("a store"),
        ));
        let sync = SyncHost::new(
            store,
            None,
            None,
            std::env::temp_dir().join("degenview-ui-setup"),
            Arc::new(|| {}),
        );
        let sync_view = sync.view();
        Self {
            sync,
            sync_view,
            inputs: FormInputs::default(),
        }
    }
}

/// A plan on `page`, however the person got there.
pub(super) fn plan_at(occasion: Occasion, steps: &[StepKey], page: Page) -> Plan {
    let mut plan = Plan::new(occasion, steps.to_vec());
    let none = StepSet::new();
    match page {
        Page::Welcome => {}
        Page::Step(step) => plan.show(step),
        Page::Finish => while plan.page() != Page::Finish && plan.advance(&none) {},
    }
    assert_eq!(plan.page(), page, "the plan has the page");
    plan
}

pub(super) fn contents() -> Contents {
    Contents {
        layouts: vec!["Scalping desk".into(), "Macro weekly".into()],
        drawings: 34,
        watchlists: vec!["Majors".into()],
        markets: 128,
        scripts: vec!["Trend filter".into()],
        lines: 212,
    }
}

pub(super) fn done_steps(steps: &[StepKey]) -> StepSet {
    steps.iter().copied().collect()
}

/// A view of `plan` over `fixture`.
pub(super) fn view<'a>(
    fixture: &'a Fixture,
    plan: &'a Plan,
    done: &'a StepSet,
    found: Option<&'a Contents>,
    looking: bool,
) -> SetupView<'a> {
    SetupView {
        plan,
        done,
        looking,
        tradingview: found,
        inputs: &fixture.inputs,
        sync: &fixture.sync,
        sync_view: &fixture.sync_view,
        now_ms: 0,
        changed_at: f64::NEG_INFINITY,
        opened_at: 0.0,
    }
}

/// The sheet on a screen that is clicked and typed into, with every answer it gave kept.
struct Scene {
    clicker: Clicker,
    fixture: Fixture,
    forms: KeyForms,
    plan: Plan,
    done: StepSet,
    found: Option<Contents>,
    looking: bool,
    asked: RefCell<Vec<SetupAction>>,
}

impl Scene {
    fn new(plan: Plan) -> Self {
        let clicker = Clicker::new(WINDOW);
        egui_extras::install_image_loaders(&clicker.context());
        Self {
            clicker,
            fixture: Fixture::new(),
            forms: KeyForms::default(),
            plan,
            done: StepSet::new(),
            found: Some(contents()),
            looking: false,
            asked: RefCell::new(Vec::new()),
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let mut body = |ui: &mut Ui| {
            let setup = view(
                &self.fixture,
                &self.plan,
                &self.done,
                self.found.as_ref(),
                self.looking,
            );
            let actions = show(ui.ctx(), &setup, &mut self.forms);
            self.asked.borrow_mut().extend(actions);
        };
        self.clicker.frame(events, &mut body);
    }

    /// Frames until the sheet is live and its first sizing pass is behind it, past the delay a sheet
    /// nobody asked for keeps before Return answers.
    fn settle(&mut self) {
        for _ in 0..8 {
            self.frame(Vec::new());
        }
        self.asked.borrow_mut().clear();
    }

    fn click(&mut self, name: &str) {
        let mut body = |ui: &mut Ui| {
            let setup = view(
                &self.fixture,
                &self.plan,
                &self.done,
                self.found.as_ref(),
                self.looking,
            );
            let actions = show(ui.ctx(), &setup, &mut self.forms);
            self.asked.borrow_mut().extend(actions);
        };
        self.clicker.click(name, &mut body);
    }

    /// Clicks the text `shown`: a row of a list, which has no name apart from its capsule's.
    fn click_text(&mut self, shown: &str) {
        let mut body = |ui: &mut Ui| {
            let setup = view(
                &self.fixture,
                &self.plan,
                &self.done,
                self.found.as_ref(),
                self.looking,
            );
            let actions = show(ui.ctx(), &setup, &mut self.forms);
            self.asked.borrow_mut().extend(actions);
        };
        self.clicker.click_text(shown, &mut body);
    }

    fn take(&mut self) -> Vec<SetupAction> {
        std::mem::take(&mut *self.asked.borrow_mut())
    }

    /// What clicking the button `name` asks for.
    fn answer(&mut self, name: &str) -> Vec<SetupAction> {
        self.settle();
        self.click(name);
        self.take()
    }

    fn words(&mut self) -> Vec<String> {
        self.frame(Vec::new());
        self.clicker.words()
    }

    /// Where the texts reading `shown` are, after the page has settled.
    fn rects(&mut self, shown: &str) -> Vec<Rect> {
        self.settle();
        self.clicker.rects_of(shown)
    }
}

fn scene(occasion: Occasion, page: Page) -> Scene {
    Scene::new(plan_at(occasion, &ALL, page))
}

fn press(pressed: Key) -> Vec<Event> {
    vec![key(pressed, Modifiers::NONE)]
}

#[test]
fn clicking_a_capsule_opens_its_step() {
    let mut scene = scene(Occasion::First, Page::Step(StepKey::Alpaca));
    assert_eq!(scene.answer("Oanda"), [SetupAction::Show(StepKey::Oanda)]);
    // The capsule of the step on show asks for nothing.
    assert_eq!(scene.answer("Alpaca"), []);
}

#[test]
fn every_button_asks_for_what_it_says() {
    type Case = (
        Occasion,
        Page,
        &'static [StepKey],
        &'static str,
        SetupAction,
    );
    let step = Page::Step(StepKey::Oanda);
    let import = Page::Step(StepKey::TradingView);
    let cases: [Case; 14] = [
        (
            Occasion::First,
            Page::Welcome,
            &[],
            "Get Started",
            SetupAction::Next,
        ),
        (
            Occasion::First,
            Page::Welcome,
            &[],
            "Set Up Later",
            SetupAction::Close,
        ),
        (
            Occasion::Opened,
            Page::Welcome,
            &[],
            "Close",
            SetupAction::Close,
        ),
        (Occasion::First, step, &[], "Skip", SetupAction::Next),
        (Occasion::First, step, &[], "Back", SetupAction::Back),
        (
            Occasion::First,
            step,
            &[],
            "Set Up Later",
            SetupAction::Close,
        ),
        (
            Occasion::First,
            step,
            &[StepKey::Oanda],
            "Continue",
            SetupAction::Next,
        ),
        (Occasion::First, import, &[], "Not Now", SetupAction::Next),
        (
            Occasion::First,
            import,
            &[],
            "Choose What to Import",
            SetupAction::Import,
        ),
        (Occasion::First, import, &[], "Back", SetupAction::Back),
        (
            Occasion::First,
            Page::Finish,
            &[],
            "Done",
            SetupAction::Next,
        ),
        (
            Occasion::First,
            Page::Finish,
            &[],
            "Back",
            SetupAction::Back,
        ),
        (
            Occasion::Opened,
            Page::Finish,
            &[],
            "Done",
            SetupAction::Next,
        ),
        (
            Occasion::New,
            Page::Step(StepKey::Alpaca),
            &[],
            "Set Up Later",
            SetupAction::Close,
        ),
    ];
    for (occasion, page, done, label, expected) in cases {
        let mut scene = scene(occasion, page);
        scene.done = done_steps(done);
        assert_eq!(
            scene.answer(label),
            [expected],
            "{label} on {page:?} ({occasion:?})"
        );
    }
}

#[test]
fn one_new_step_is_a_single_question() {
    let plan = Plan::new(Occasion::New, vec![StepKey::Sync]);
    assert!(plan.is_single_step());
    let mut asking = Scene::new(plan.clone());
    assert_eq!(asking.answer("Not Now"), [SetupAction::Close]);
    let mut answered = Scene::new(plan);
    answered.done = done_steps(&[StepKey::Sync]);
    assert_eq!(answered.answer("Done"), [SetupAction::Next]);
    let shown = answered.words();
    assert!(
        !shown
            .iter()
            .any(|text| text == "Back" || text == "Set Up Later" || text.starts_with("Step ")),
        "no way back, no tour: {shown:?}"
    );
}

#[test]
fn the_main_button_waits_for_what_it_needs() {
    let found = contents();
    let fixture = Fixture::new();
    let none = StepSet::new();
    let plan = plan_at(Occasion::First, &ALL, Page::Welcome);
    assert_eq!(
        main_action(&view(&fixture, &plan, &none, None, true)),
        None,
        "still looking"
    );
    assert_eq!(
        main_action(&view(&fixture, &plan, &none, None, false)),
        Some(SetupAction::Next)
    );
    let import = plan_at(Occasion::First, &ALL, Page::Step(StepKey::TradingView));
    assert_eq!(
        main_action(&view(&fixture, &import, &none, None, false)),
        None
    );
    assert_eq!(
        main_action(&view(&fixture, &import, &none, Some(&found), false)),
        Some(SetupAction::Import)
    );
    // A step that is not set up has no main button: Return does not choose Skip for anyone.
    let step = plan_at(Occasion::First, &ALL, Page::Step(StepKey::Alpaca));
    assert_eq!(
        main_action(&view(&fixture, &step, &none, None, false)),
        None
    );
    let set_up = done_steps(&[StepKey::Alpaca]);
    assert_eq!(
        main_action(&view(&fixture, &step, &set_up, None, false)),
        Some(SetupAction::Next)
    );
}

#[test]
fn continue_replaces_skip_when_the_step_is_set_up() {
    let fixture = Fixture::new();
    let plan = plan_at(Occasion::First, &ALL, Page::Step(StepKey::Tiingo));
    let looks = |done: &StepSet| {
        let (_, trailing) = buttons(&view(&fixture, &plan, done, None, false));
        trailing
            .iter()
            .map(|button| (button.label, button.prominent))
            .collect::<Vec<_>>()
    };
    assert_eq!(looks(&StepSet::new()), [("Skip", false), ("Back", false)]);
    assert_eq!(
        looks(&done_steps(&[StepKey::Tiingo])),
        [("Continue", true), ("Back", false)]
    );
}

#[test]
fn esc_closes_and_a_click_beside_the_sheet_does_not() {
    let mut scene = scene(Occasion::First, Page::Welcome);
    scene.settle();
    scene.frame(press(Key::Escape));
    assert_eq!(scene.take(), [SetupAction::Close]);
    scene
        .clicker
        .click_at(Pos2::new(8.0, 8.0), &mut |_: &mut Ui| {});
    scene.frame(Vec::new());
    assert_eq!(scene.take(), [], "nothing asked for it");
}

#[test]
fn return_with_nothing_focused_presses_the_main_button() {
    let mut scene = scene(Occasion::Opened, Page::Welcome);
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [], "not on the frame that opened the sheet");
    scene.settle();
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [SetupAction::Next]);
    scene.frame(Vec::new());
    assert_eq!(scene.take(), [], "once");
}

#[test]
fn a_sheet_nobody_asked_for_ignores_return_for_a_moment() {
    let mut scene = scene(Occasion::First, Page::Welcome);
    scene.frame(Vec::new());
    scene.frame(Vec::new());
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [], "the first moments");
    scene.settle();
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [SetupAction::Next]);
}

#[test]
fn return_does_not_press_a_button_the_page_does_not_have() {
    let mut scene = scene(Occasion::Opened, Page::Step(StepKey::Alpaca));
    scene.settle();
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), []);
    scene.done = done_steps(&[StepKey::Alpaca]);
    scene.settle();
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [SetupAction::Next]);
}

#[test]
fn return_while_typing_is_the_fields() {
    let mut scene = scene(Occasion::Opened, Page::Step(StepKey::SecEdgar));
    scene.done = done_steps(&[StepKey::SecEdgar]);
    scene.settle();
    let edit = Id::unique("settings-field").with("sec-contact");
    scene
        .clicker
        .context()
        .memory_mut(|memory| memory.request_focus(edit));
    scene.frame(Vec::new());
    scene.frame(Vec::new());
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [], "Return was the field's");
}

#[test]
fn an_address_typed_in_the_step_is_asked_to_be_saved() {
    let mut scene = scene(Occasion::Opened, Page::Step(StepKey::SecEdgar));
    scene.settle();
    let ctx = scene.clicker.context();
    let edit = Id::unique("settings-field").with("sec-contact");
    ctx.memory_mut(|memory| memory.request_focus(edit));
    scene.frame(Vec::new());
    scene.frame(Vec::new());
    scene.frame(vec![Event::Text("jane@example.com".into())]);
    // Leaving the field saves it at once.
    ctx.memory_mut(|memory| memory.surrender_focus(edit));
    for _ in 0..3 {
        scene.frame(Vec::new());
    }
    let asked = scene.take();
    assert!(
        asked.contains(&SetupAction::Form(FormAction::SetSecContact(
            "jane@example.com".into()
        ))),
        "the form's own answer reaches the host: {asked:?}"
    );
}

#[test]
fn the_keyboard_reaches_the_progress_before_the_buttons() {
    let mut scene = scene(Occasion::Opened, Page::Step(StepKey::SecEdgar));
    scene.settle();
    // The first Tab lands on the first capsule, not on a button of the footer.
    scene.frame(press(Key::Tab));
    scene.frame(Vec::new());
    scene.frame(press(Key::Enter));
    let asked = scene.take();
    assert!(
        matches!(asked.as_slice(), [SetupAction::Show(StepKey::Alpaca)]),
        "{asked:?}"
    );
}

#[test]
fn the_welcome_waits_while_the_machine_is_looked_at() {
    let mut scene = scene(Occasion::Opened, Page::Welcome);
    scene.looking = true;
    scene.settle();
    scene.frame(press(Key::Enter));
    assert_eq!(scene.take(), [], "Get Started waits for the answer");
    scene.click("Get Started");
    assert_eq!(scene.take(), []);
    scene.looking = false;
    scene.settle();
    scene.click("Get Started");
    assert_eq!(scene.take(), [SetupAction::Next]);
}

#[test]
fn a_row_of_the_list_opens_its_step() {
    let mut scene = scene(Occasion::First, Page::Welcome);
    scene.settle();
    scene.click("iCloud Sync");
    assert_eq!(scene.take(), [SetupAction::Show(StepKey::Sync)]);
}

#[test]
fn only_a_step_that_is_not_set_up_opens_from_the_summary() {
    let mut scene = scene(Occasion::First, Page::Finish);
    scene.done = done_steps(&[StepKey::Alpaca]);
    scene.settle();
    scene.click_text("Alpaca");
    assert_eq!(scene.take(), [], "it is set up");
    scene.click_text("Oanda");
    assert_eq!(scene.take(), [SetupAction::Show(StepKey::Oanda)]);
}

#[test]
fn the_summary_badges_end_at_one_edge() {
    let mut scene = scene(Occasion::First, Page::Finish);
    scene.done = done_steps(&[StepKey::Alpaca, StepKey::Tiingo]);
    let ends: Vec<f32> = ["Set up", "Skipped", "Not now"]
        .into_iter()
        .flat_map(|label| scene.rects(label))
        .map(|rect| rect.right())
        .collect();
    assert!(
        ends.len() >= 4,
        "a badge for the steps in each state: {ends:?}"
    );
    let first = ends[0];
    assert!(
        ends.iter().all(|end| (end - first).abs() < 0.5),
        "badges end at {ends:?}"
    );
}

#[test]
fn the_welcome_badges_end_at_one_edge() {
    let mut scene = scene(Occasion::Opened, Page::Welcome);
    scene.done = done_steps(&[StepKey::Alpaca]);
    let ends: Vec<f32> = ["Set up", "Free account", "Free practice account"]
        .into_iter()
        .flat_map(|label| scene.rects(label))
        .map(|rect| rect.right())
        .collect();
    assert!(ends.len() >= 2, "{ends:?}");
    assert!(
        ends.iter().all(|end| (end - ends[0]).abs() < 0.5),
        "{ends:?}"
    );
}

#[test]
fn the_progress_header_lines_up_with_the_body_and_the_footer() {
    let sheet_left = (WINDOW.x - MAX_WIDTH) / 2.0;
    let sheet_right = sheet_left + MAX_WIDTH;
    let inset = f32::from(sheet::INSET);
    for page in [Page::Step(StepKey::Alpaca), Page::Finish] {
        let mut scene = scene(Occasion::First, page);
        scene.done = done_steps(&[StepKey::Alpaca, StepKey::Oanda]);
        let caption = if page == Page::Finish {
            "Summary"
        } else {
            "Step 1 of 7"
        };
        let left = scene.rects(caption);
        let right = scene.rects("2 set up");
        assert_eq!(left.len(), 1, "{page:?}: {caption}");
        assert_eq!(right.len(), 1, "{page:?}: set up count");
        assert!(
            (left[0].left() - (sheet_left + inset)).abs() < 1.0,
            "{page:?}: the caption starts at {}",
            left[0].left()
        );
        assert!(
            (right[0].right() - (sheet_right - inset)).abs() < 1.0,
            "{page:?}: the count ends at {}",
            right[0].right()
        );
    }
}

#[test]
fn sections_of_a_step_page_are_a_section_apart() {
    // The how-to follows "What you get" as one Settings section follows another: not with the
    // page's own gap added to the section's. The key form comes after the how-to.
    let mut scene = scene(Occasion::First, Page::Step(StepKey::Alpaca));
    let reason = scene.rects(words::why(StepKey::Alpaca));
    let benefits = scene.rects("What you get");
    let last = scene.rects("Company search by name, dividends and splits");
    let how_to = scene.rects("Getting your keys");
    assert_eq!(reason.len(), 1, "{:?}", scene.words());
    for found in [&benefits, &last, &how_to] {
        assert_eq!(found.len(), 1, "{:?}", scene.words());
    }
    let before_card = benefits[0].top() - reason[0].bottom();
    let before_how_to = how_to[0].top() - last[0].bottom();
    // The last benefit sits inside the card, so its bottom padding (and the hairline) is part of
    // the second gap. The page's own gap once doubled the section's: 14 more than this.
    let padding = f32::from(crate::ui::kit::card_frame(false).inner_margin.bottom);
    assert!(
        (before_how_to - padding - before_card).abs() <= 3.0,
        "before the card {before_card}, before the how-to {before_how_to}, padding {padding}"
    );
    let shown = scene.words();
    let at = |text: &str| shown.iter().position(|shown| shown == text);
    let (steps, field) = (at("Getting your keys"), at("PK…"));
    assert!(
        steps.is_some() && field.is_some() && steps < field,
        "the how-to comes before the form: {shown:?}"
    );
}

#[test]
fn the_page_keeps_the_direction_the_person_is_going() {
    let ctx = egui::Context::default();
    let id = Id::unique("travel");
    let start = plan_at(Occasion::First, &ALL, Page::Welcome);
    let second = plan_at(Occasion::First, &ALL, Page::Step(StepKey::Oanda));
    assert_eq!(travel(&ctx, id, &start), (1.0, false));
    assert_eq!(travel(&ctx, id, &second), (1.0, true), "forward");
    assert_eq!(
        travel(&ctx, id, &second),
        (1.0, false),
        "no change, same way"
    );
    assert_eq!(travel(&ctx, id, &start), (-1.0, true), "back");
    assert_eq!(travel(&ctx, id, &start), (-1.0, false), "still back");
}

#[test]
fn a_step_that_is_passed_by_is_told_from_one_not_reached() {
    let ctx = egui::Context::default();
    let id = Id::unique("visits");
    let fixture = Fixture::new();
    let none = StepSet::new();
    let mut plan = plan_at(Occasion::First, &ALL, Page::Step(StepKey::Alpaca));
    let seen = visited(&ctx, id, &view(&fixture, &plan, &none, None, false));
    assert_eq!(seen, done_steps(&[StepKey::Alpaca]));
    plan.show(StepKey::Tiingo);
    let seen = visited(&ctx, id, &view(&fixture, &plan, &none, None, false));
    assert_eq!(seen, done_steps(&[StepKey::Alpaca, StepKey::Tiingo]));
    // The assistant opened again starts over.
    let mut later = view(&fixture, &plan, &none, None, false);
    later.opened_at = 100.0;
    assert_eq!(visited(&ctx, id, &later), done_steps(&[StepKey::Tiingo]));
}

// MARK: The pseudo-locale

/// Every page the sheet has: its name, the plan on it and what is set up.
pub(super) fn every_page() -> Vec<(String, Plan, StepSet)> {
    let mut pages = Vec::new();
    for (name, occasion) in [
        ("welcome-first", Occasion::First),
        ("welcome-new", Occasion::New),
        ("welcome-opened", Occasion::Opened),
    ] {
        pages.push((
            name.to_owned(),
            plan_at(occasion, &ALL, Page::Welcome),
            StepSet::new(),
        ));
    }
    pages.push((
        "welcome-opened-partly".to_owned(),
        plan_at(Occasion::Opened, &ALL, Page::Welcome),
        done_steps(&[StepKey::Alpaca, StepKey::SecEdgar]),
    ));
    for step in ALL {
        let name = step.key();
        pages.push((
            format!("step-{name}"),
            plan_at(Occasion::First, &ALL, Page::Step(step)),
            StepSet::new(),
        ));
        if !step.is_action() {
            pages.push((
                format!("step-{name}-set-up"),
                plan_at(Occasion::First, &ALL, Page::Step(step)),
                done_steps(&[step]),
            ));
        }
    }
    pages.push((
        "single".to_owned(),
        Plan::new(Occasion::New, vec![StepKey::Tiingo]),
        StepSet::new(),
    ));
    pages.push((
        "single-set-up".to_owned(),
        Plan::new(Occasion::New, vec![StepKey::Tiingo]),
        done_steps(&[StepKey::Tiingo]),
    ));
    pages.push((
        "single-import".to_owned(),
        Plan::new(Occasion::New, vec![StepKey::TradingView]),
        StepSet::new(),
    ));
    let settings: Vec<StepKey> = ALL.into_iter().filter(|step| !step.is_action()).collect();
    pages.push((
        "finish-all".to_owned(),
        plan_at(Occasion::First, &ALL, Page::Finish),
        done_steps(&settings),
    ));
    pages.push((
        "finish-partly".to_owned(),
        plan_at(Occasion::First, &ALL, Page::Finish),
        done_steps(&[StepKey::Alpaca, StepKey::Tiingo]),
    ));
    pages
}

/// Names that are data or products, which no catalog translates.
const KNOWN: [&str; 13] = [
    "Alpaca",
    "Oanda",
    "Tiingo",
    "CoinMarketCap",
    "SEC EDGAR",
    "TradingView",
    "DegenView",
    "iCloud",
    "Scalping desk",
    "Trend filter",
    "name@example.com",
    "Macro weekly",
    "Majors",
];

#[test]
fn every_page_fits_its_sheet_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    with_locale(Locale::PSEUDO, || {
        for size in [WINDOW, SMALLEST, vec2(500.0, 420.0)] {
            for (name, plan, done) in every_page() {
                let fixture = Fixture::new();
                let found = contents();
                let setup = view(&fixture, &plan, &done, Some(&found), false);
                let mut forms = KeyForms::default();
                let mut screen = Screen::new(size);
                egui_extras::install_image_loaders(&screen.ctx);
                let mut nodes = AccessNodes::start(&screen.ctx);
                let mut last = None;
                for _ in 0..8 {
                    let output = screen.run(Vec::new(), |ui| {
                        show(ui.ctx(), &setup, &mut forms);
                    });
                    nodes.absorb(output.clone());
                    last = Some(output);
                }
                let frame = last.expect("a frame");
                let at = format!("{name} at {size:?}");
                assert_eq!(
                    Screen::truncated_text(&frame),
                    Vec::<String>::new(),
                    "{at}: a label was cut"
                );
                let words = Screen::words(&frame);
                assert_eq!(
                    Screen::untranslated(&words, &KNOWN),
                    Vec::<&str>::new(),
                    "{at}: text that did not go through tr!"
                );
                footer_fits(&nodes, &setup, size, &at);
            }
        }
    });
}

/// The footer's buttons are inside the sheet and none lies on another.
fn footer_fits(nodes: &AccessNodes, setup: &SetupView, window: Vec2, at: &str) {
    let width = (window.x - MARGIN).clamp(MIN_WIDTH, MAX_WIDTH);
    let height = (window.y - MARGIN).clamp(MIN_HEIGHT, MAX_HEIGHT);
    let sheet = Rect::from_center_size(Pos2::ZERO + window / 2.0, vec2(width, height));
    let (leading, trailing) = buttons(setup);
    let rects: Vec<(&str, Rect)> = leading
        .iter()
        .chain(trailing.iter())
        .map(|button| {
            let bounds = nodes
                .find(button.label)
                .and_then(|node| node.bounds())
                .unwrap_or_else(|| panic!("{at}: no button {:?}", button.label));
            let rect = Rect::from_min_max(
                Pos2::new(bounds.x0 as f32, bounds.y0 as f32),
                Pos2::new(bounds.x1 as f32, bounds.y1 as f32),
            );
            (button.label, rect)
        })
        .collect();
    for (label, rect) in &rects {
        assert!(
            sheet.contains_rect(*rect),
            "{at}: {label} {rect:?} is outside the sheet {sheet:?}"
        );
        assert!(
            rect.bottom() <= sheet.bottom() - 14.0 + 0.5,
            "{at}: {label} is in the footer's lower margin"
        );
    }
    for (index, (first, one)) in rects.iter().enumerate() {
        for (second, other) in &rects[index + 1..] {
            assert!(
                !one.intersects(*other),
                "{at}: {first} lies on {second}: {rects:?} in {sheet:?}"
            );
        }
    }
}

/// The footer drawn alone `width` wide: how tall it comes to, and how tall it says it is.
fn measured_footer(setup: &SetupView, width: f32) -> (f32, f32) {
    let mut screen = Screen::new(WINDOW);
    let (mut used, mut said) = (0.0, 0.0);
    for _ in 0..3 {
        screen.run(Vec::new(), |ui| {
            let mut asked = Vec::new();
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(width, 300.0))),
            );
            child.spacing_mut().item_spacing.y = 0.0;
            footer(&mut child, Id::unique("measure"), setup, false, &mut asked);
            used = child.min_rect().height();
            said = footer_height(&child, setup, width);
        });
    }
    (used, said)
}

#[test]
fn the_footer_is_as_tall_as_it_is_said_to_be() {
    let fixture = Fixture::new();
    let plan = plan_at(Occasion::First, &ALL, Page::Welcome);
    let none = StepSet::new();
    let setup = view(&fixture, &plan, &none, None, false);
    let (used, said) = measured_footer(&setup, 500.0);
    assert!(
        (used - FOOTER_HEIGHT).abs() < 0.5 && said == FOOTER_HEIGHT,
        "the footer takes {used} and says {said}, not {FOOTER_HEIGHT}"
    );
}

#[test]
fn buttons_too_long_for_one_row_take_two() {
    use crate::i18n::{Locale, with_locale};
    let fixture = Fixture::new();
    let plan = plan_at(Occasion::First, &ALL, Page::Welcome);
    let none = StepSet::new();
    let setup = view(&fixture, &plan, &none, None, false);
    with_locale(Locale::PSEUDO, || {
        let (used, said) = measured_footer(&setup, 360.0);
        assert_eq!(said, FOOTER_HEIGHT + FOOTER_ROW, "two rows");
        assert!(
            (used - said).abs() < 0.5,
            "the footer takes {used}, not {said}"
        );
    });
}
