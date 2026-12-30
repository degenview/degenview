//! The person of the walk: finds what is on the screen by its words or its spoken name, clicks it
//! and types, and waits for what comes of it. The exchange is the fake one of the broker crate, on
//! this computer.
//!
//! What is drawn is the tab's own trading side ([`ChartWorkspace::show_trade_panels`] and what goes
//! with it) and the Brokers page. The charts, the toolbar and the tool rail are not: a chart starts
//! by fetching its candles, and nothing here may reach a network. So the panel is opened, and the
//! market put in focus, by the test.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use degenview_brokers::hyperliquid::fake::{
    ACCOUNT, API_WALLET_KEY, FakeOrder, HyperliquidExchange,
};
use degenview_brokers::testing::ManualClock;
use degenview_brokers::{
    BrokerId, Decimal, MemorySecretStore, RuntimeConfig, StreamTiming, registry,
};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use eframe::egui::{self, Vec2, pos2, vec2};

use crate::host::broker::{BrokerHost, store_journal, test_support};
use crate::host::paper::PaperHost;
use crate::host::trading::TradingHub;
use crate::model::broker::prefs::BrokerPrefs;
use crate::model::broker::ticket::{NoticeText, notice_text};
use crate::model::broker::venue::TradingVenue;
use crate::store::{SharedStore, Store};
use crate::ui::render_tests::{Clicker, Screen};
use crate::ui::settings::brokers::{self, BrokersState};
use crate::ui::theme;
use crate::workspace::chart::Chart;
use crate::workspace::test_support::empty_workspace;
use crate::workspace::{ChartWorkspace, WorkspaceAction};

/// Room for the panel's widest table beside the order sheet, and for the whole sheet.
pub(super) const TAB: Vec2 = vec2(1700.0, 1300.0);
/// The Brokers page, tall enough to need no scrolling: every card, one of them unfolded.
const SETTINGS: Vec2 = vec2(760.0, 4000.0);
/// What the order sheet takes at the right of the tab, and a little more.
const SHEET: f32 = 350.0;
/// How long anything may take on a machine that is busy with something else.
const PATIENCE: Duration = Duration::from_secs(60);
/// Longer than a test lasts: nothing in it is taken for a lost connection.
pub(super) const NEVER: Duration = Duration::from_secs(600);

pub(super) const PERPS_TESTNET: &str = "Hyperliquid Perps Testnet";
pub(super) const PERPS: &str = "Hyperliquid Perps";
pub(super) const SPOT: &str = "Hyperliquid";

/// How the real venue asks about an order, and what it says of the money.
pub(super) const ORDER_QUESTION: &str = "Place live order?";
pub(super) const REAL_MONEY: &str =
    "This sends a real order to Hyperliquid Perps. Check every line.";
pub(super) const SPOT_TESTNET: &str = "Hyperliquid Testnet";

pub(super) const ADDRESS_FIELD: &str = "Account address";
pub(super) const KEY_FIELD: &str = "API wallet private key";

pub(super) fn d(text: &str) -> Decimal {
    text.parse().expect("a number")
}

/// The first number in what a screen shows: `90001` of `≈ 90,001.0 USDC`.
pub(super) fn number(shown: &str) -> Option<Decimal> {
    let start = shown.find(|c: char| c.is_ascii_digit())?;
    let digits: String = shown[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        .filter(|c| *c != ',')
        .collect();
    let value: Decimal = digits.trim_end_matches('.').parse().ok()?;
    Some(if shown[..start].ends_with(['-', '−']) {
        -value
    } else {
        value
    })
}

/// Which of the app's windows is in front.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Page {
    Tab,
    Settings,
}

/// What the app holds of trading, drawn as the app draws it.
pub(super) struct App {
    pub(super) workspace: ChartWorkspace,
    paper: Arc<Mutex<PaperHost>>,
    pub(super) hub: Arc<TradingHub>,
    settings: BrokersState,
    pub(super) page: Page,
    /// Everything the user was told about their orders, in order.
    pub(super) said: Vec<NoticeText>,
}

impl App {
    /// The drawing half of `ChartWorkspace::ui`, in its order, without the charts.
    pub(super) fn draw(&mut self, page: Page, ui: &mut egui::Ui) {
        theme::sync(ui.ctx());
        // What `DegenViewApp` does for the brokers before it draws a frame.
        self.hub.brokers().tick_quotes();
        self.tell();
        if page == Page::Settings {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(crate::ui::kit::window())
                        .inner_margin(24.0),
                )
                .show(ui, |ui| {
                    brokers::body(ui, &mut self.settings, &self.hub);
                });
            return;
        }
        let ctx = ui.ctx().clone();
        self.workspace.configure_broker_cards();
        let mut actions = self.workspace.show_trade_panels(ui, &self.paper);
        self.workspace.show_broker_dialogs(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::background()))
            .show(ui, |_| {});
        let messages = self.workspace.show_context_ui(&ctx, &mut lock(&self.paper));
        actions.extend(messages);
        if actions
            .iter()
            .any(|action| matches!(action, WorkspaceAction::OpenBrokerSettings))
        {
            self.page = Page::Settings;
        }
    }

    /// Shows the last notice once more: one stays for a few seconds, a set of pictures takes longer.
    pub(super) fn repeat_last_notice(&mut self) {
        if let Some(text) = self.said.last() {
            self.workspace.announce(text);
        }
    }

    /// What `DegenViewApp::tick_broker_notices` does with the notices, but for the system's own
    /// notification.
    fn tell(&mut self) {
        let host = self.hub.brokers();
        for (broker, notice) in host.drain_notices() {
            let name = registry::by_id(broker)
                .map_or(broker.as_str(), |broker| broker.descriptor().display_name);
            let spec = host
                .snapshot(broker)
                .and_then(|snapshot| snapshot.product(&notice.order.product).cloned());
            let text = notice_text(&notice, name, spec.as_ref());
            self.workspace.announce(&text);
            self.said.push(text);
        }
    }
}

pub(super) struct Walk {
    tab: Clicker,
    settings: Clicker,
    pub(super) app: App,
    pub(super) secrets: Arc<MemorySecretStore>,
    pub(super) exchange: HyperliquidExchange,
    pub(super) clock: Arc<ManualClock>,
    _theme: theme::RestoreDefaultTheme,
}

impl Walk {
    /// A tab on `market`'s chart with its trading side open, and nothing connected.
    pub(super) fn start(market: &str) -> Self {
        Self::start_with(market, TAB, test_support::runtime)
    }

    pub(super) fn start_with(
        market: &str,
        size: Vec2,
        config: fn(RuntimeConfig) -> RuntimeConfig,
    ) -> Self {
        let exchange = HyperliquidExchange::start_play();
        let clock = Arc::new(ManualClock::default());
        let mut timing = StreamTiming::fast();
        timing.max_silence = NEVER;
        let env = exchange
            .env_at(clock.clone())
            .with_stream_timing(timing)
            .with_request_gap(Duration::from_millis(2));
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        let secrets = Arc::new(MemorySecretStore::new());
        let host = BrokerHost::new(
            secrets.clone(),
            Arc::new(store_journal(store.clone())),
            Some(store.clone()),
            env,
            config,
        );
        let paper = Arc::new(Mutex::new(PaperHost::load(store.clone())));
        let hub = TradingHub::new(host, paper.clone(), Some(store));
        let mut workspace = empty_workspace(1);
        workspace.set_trading_hub(&hub);
        workspace.trade.open_panel();
        let mut walk = Self {
            tab: Clicker::new(size),
            settings: Clicker::new(SETTINGS),
            app: App {
                workspace,
                paper,
                hub,
                settings: BrokersState::default(),
                page: Page::Tab,
                said: Vec::new(),
            },
            secrets,
            exchange,
            clock,
            _theme: theme::RestoreDefaultTheme,
        };
        walk.look_at(market);
        walk
    }

    /// The same with `venue` connected through its settings card, and ready.
    pub(super) fn connected(venue: &str, market: &str) -> Self {
        Self::connected_with(venue, market, test_support::runtime)
    }

    pub(super) fn connected_with(
        venue: &str,
        market: &str,
        config: fn(RuntimeConfig) -> RuntimeConfig,
    ) -> Self {
        let mut walk = Self::start_with(market, TAB, config);
        walk.connect(venue);
        walk
    }

    /// Connects `venue` in the Brokers settings and goes back to the tab.
    #[track_caller]
    pub(super) fn connect(&mut self, venue: &str) {
        self.app.page = Page::Settings;
        self.press(&format!("{venue}, collapsed"));
        self.type_into(ADDRESS_FIELD, ACCOUNT);
        self.type_secretly_into(KEY_FIELD, API_WALLET_KEY);
        self.press("Connect");
        self.see("Connected");
        self.app.page = Page::Tab;
        self.can_press("New order");
    }

    /// Puts `market`'s chart in focus. Its candles are not fetched.
    pub(super) fn look_at(&mut self, market: &str) {
        let id = self.app.workspace.fresh_id();
        let chart = Chart::offline(id, market, DataSource::Hyperliquid);
        self.app.workspace.charts.push(chart);
        self.app.workspace.focus_chart(id);
        self.frame(Vec::new());
    }

    // ---- The screen ---------------------------------------------------------------------------

    fn screen(&self) -> &Clicker {
        match self.app.page {
            Page::Tab => &self.tab,
            Page::Settings => &self.settings,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let Self {
            tab, settings, app, ..
        } = self;
        let page = app.page;
        let screen = match page {
            Page::Tab => tab,
            Page::Settings => settings,
        };
        screen.frame(events, &mut |ui: &mut egui::Ui| app.draw(page, ui));
    }

    /// Draws frames until `ready`. The panic says what the screen showed and the exchange held.
    #[track_caller]
    pub(super) fn until(&mut self, what: &str, ready: impl FnMut(&Self) -> bool) {
        self.until_within(PATIENCE, what, ready);
    }

    /// Waits for `words` no longer than what comes of itself takes: the check of an order grows old
    /// in a minute, and a question about it ends then in any case.
    #[track_caller]
    pub(super) fn see_soon(&mut self, words: &str) {
        self.until_within(Duration::from_secs(15), &format!("{words:?}"), |walk| {
            walk.shows(words)
        });
    }

    #[track_caller]
    fn until_within(
        &mut self,
        patience: Duration,
        what: &str,
        mut ready: impl FnMut(&Self) -> bool,
    ) {
        let started = Instant::now();
        loop {
            self.frame(Vec::new());
            if ready(self) {
                return;
            }
            assert!(
                started.elapsed() < patience,
                "never came: {what}\non the screen: {:#?}\nat the exchange:\n{}",
                self.screen().words(),
                self.exchange.command("state")
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Goes on drawing for `time`, for what must not happen meanwhile.
    pub(super) fn wait_for(&mut self, time: Duration) {
        let started = Instant::now();
        while started.elapsed() < time {
            self.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether `words` are on the screen, alone or within a longer text.
    pub(super) fn shows(&self, words: &str) -> bool {
        self.screen()
            .texts()
            .iter()
            .any(|(text, _)| text.contains(words))
    }

    /// Every text on the screen with `words` in it.
    pub(super) fn words_with(&self, words: &str) -> Vec<String> {
        let mut texts = self.screen().words();
        texts.retain(|text| text.contains(words));
        texts
    }

    /// Whether a text on the screen is `words` and nothing more.
    pub(super) fn has_text(&self, words: &str) -> bool {
        self.screen().texts().iter().any(|(text, _)| text == words)
    }

    /// How many texts on the screen are `words` and nothing more.
    pub(super) fn times(&self, words: &str) -> usize {
        self.screen().rects_of(words).len()
    }

    #[track_caller]
    pub(super) fn see(&mut self, words: &str) {
        self.until(&format!("{words:?}"), |walk| walk.shows(words));
    }

    #[track_caller]
    pub(super) fn see_no_more(&mut self, words: &str) {
        self.until(&format!("the end of {words:?}"), |walk| !walk.shows(words));
    }

    /// Whether a button of that name is there, pressable or not.
    pub(super) fn has_button(&self, name: &str) -> bool {
        !self.screen().buttons(name).is_empty()
    }

    fn pressable(&self, name: &str) -> Vec<egui::Rect> {
        self.screen()
            .buttons(name)
            .into_iter()
            .filter(|(_, usable)| *usable)
            .map(|(rect, _)| rect)
            .collect()
    }

    pub(super) fn is_pressable(&self, name: &str) -> bool {
        !self.pressable(name).is_empty()
    }

    #[track_caller]
    pub(super) fn can_press(&mut self, name: &str) {
        self.until(&format!("the button {name:?}"), |walk| {
            walk.is_pressable(name)
        });
    }

    /// A dialog that is only looked at stays where it is and as large as it is.
    #[track_caller]
    pub(super) fn assert_still(&mut self, button: &str) {
        self.settle();
        let before = self.screen().buttons(button);
        assert_eq!(before.len(), 1, "{button:?} is on the screen");
        self.settle();
        self.settle();
        assert_eq!(self.screen().buttons(button), before, "the dialog moves");
    }

    /// Clicks `at` as fast as a hand can, `times` times: a press or a release in every frame.
    pub(super) fn hammer(&mut self, at: egui::Pos2, times: usize) {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false].repeat(times) {
            self.frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }

    /// Where the one button of that name is, pressable or not.
    #[track_caller]
    pub(super) fn button(&mut self, name: &str) -> egui::Rect {
        self.until(&format!("the button {name:?}"), |walk| {
            walk.has_button(name)
        });
        self.screen().buttons(name)[0].0
    }

    /// Presses the button called `opener` and at once, again and again, the one called `answer` in
    /// the question it opens; then `opener` with a double click where the two overlap, if they do.
    /// The question must stay open through all of it.
    #[track_caller]
    pub(super) fn answer_too_fast(&mut self, opener: &str, answer: &str) {
        self.can_press(opener);
        self.settle();
        let first = self.button(opener);
        self.hammer(first.center(), 1);
        let second = self.button(answer);
        self.hammer(second.center(), 4);
        assert!(self.has_button(answer), "the question was answered");
        let both = first.intersect(second);
        if both.is_positive() {
            self.press("Back");
            self.can_press(opener);
            self.settle();
            self.hammer(both.center(), 2);
            self.button(answer);
            self.hammer(both.center(), 2);
            assert!(self.has_button(answer), "a double click answered it");
        }
    }

    /// The connection drops and is back without a frame drawn: the window is hidden, say.
    #[track_caller]
    pub(super) fn drop_unseen(&mut self, venue: BrokerId) {
        let now = |walk: &Self| walk.app.hub.brokers().snapshot(venue).expect("connected");
        let before = now(self).connected;
        self.elsewhere("drop");
        let started = Instant::now();
        loop {
            let snapshot = now(self);
            if snapshot.is_live() && snapshot.connected > before {
                return;
            }
            assert!(started.elapsed() < PATIENCE, "it never came back");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// How the user trades at `venue`, as saved some time ago.
    pub(super) fn prefers(&mut self, venue: BrokerId, prefs: BrokerPrefs) {
        self.app.hub.set_prefs(TradingVenue::Broker(venue), prefs);
    }

    fn click(&mut self, at: egui::Pos2) {
        let Self {
            tab, settings, app, ..
        } = self;
        let page = app.page;
        let screen = match page {
            Page::Tab => tab,
            Page::Settings => settings,
        };
        screen.click_at(at, &mut |ui: &mut egui::Ui| app.draw(page, ui));
        // Off what was clicked, whose tooltip would say its name once more.
        self.frame(vec![egui::Event::PointerMoved(pos2(2.0, 2.0))]);
    }

    /// A few frames more: a dialog is only where it stays once its size is known.
    fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(Vec::new());
        }
    }

    /// Clicks the one button of that name, once it can be pressed.
    #[track_caller]
    pub(super) fn press(&mut self, name: &str) {
        self.can_press(name);
        self.settle();
        self.can_press(name);
        let found = self.pressable(name);
        assert_eq!(found.len(), 1, "{name:?} is on the screen more than once");
        self.click(found[0].center());
    }

    /// Clicks the button of that name nearest to `words`: the one of a row or a card.
    #[track_caller]
    pub(super) fn press_beside(&mut self, words: &str, name: &str) {
        self.settle();
        let mut at = None;
        self.until(&format!("{name:?} beside {words:?}"), |walk| {
            let texts = walk.screen().texts();
            at = texts
                .iter()
                .filter(|(text, _)| text == words)
                .flat_map(|(_, text)| {
                    let from = text.center();
                    walk.pressable(name)
                        .into_iter()
                        .map(move |button| button.center() - from)
                        // On its line, and to the right.
                        .filter(|away| away.y.abs() < 10.0 && away.x > 0.0)
                        .map(move |away| (away.x, from + away))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, button)| button);
            at.is_some()
        });
        self.click(at.expect("found"));
    }

    /// Rests the pointer on the button of that name on the line of `words`, greyed out or not.
    #[track_caller]
    pub(super) fn point_at(&mut self, words: &str, name: &str) {
        self.settle();
        let screen = self.screen();
        let lines: Vec<f32> = screen
            .rects_of(words)
            .iter()
            .map(|rect| rect.center().y)
            .collect();
        let on_line = |at: &egui::Pos2| lines.iter().any(|y| (at.y - y).abs() < 10.0);
        let at = screen
            .buttons(name)
            .iter()
            .map(|(rect, _)| rect.center())
            .find(on_line)
            .unwrap_or_else(|| panic!("no {name:?} beside {words:?}"));
        self.frame(vec![egui::Event::PointerMoved(at)]);
    }

    /// Clicks the topmost text that reads `words`: a dialog's button where the page under it has
    /// one of the same name.
    #[track_caller]
    pub(super) fn press_on_top(&mut self, words: &str) {
        self.see(words);
        self.settle();
        let at = self
            .screen()
            .texts()
            .iter()
            .rev()
            .find(|(text, _)| text == words)
            .unwrap_or_else(|| panic!("no text is just {words:?}"))
            .1
            .center();
        self.click(at);
    }

    /// Clicks into the box under `label`, the topmost of that name, and types over what is in it.
    #[track_caller]
    fn fill_in(&mut self, label: &str, typed: &str) {
        self.settle();
        let mut at = None;
        self.until(&format!("the field {label:?}"), |walk| {
            at = walk
                .screen()
                .texts()
                .iter()
                .rev()
                .find(|(text, _)| text == label)
                .map(|(_, rect)| rect.left_bottom() + vec2(20.0, 28.0));
            at.is_some()
        });
        self.click(at.expect("found"));
        self.frame(vec![
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            },
            egui::Event::Text(typed.to_owned()),
        ]);
        self.frame(Vec::new());
    }

    #[track_caller]
    pub(super) fn type_into(&mut self, label: &str, typed: &str) {
        self.fill_in(label, typed);
        self.until(&format!("{typed:?} in {label:?}"), |walk| {
            walk.has_text(typed)
        });
    }

    /// Types into the leverage dialog, once it has read what is in force: before that there is no
    /// field, and the order sheet under it says "Leverage" too.
    #[track_caller]
    pub(super) fn type_leverage(&mut self, typed: &str) {
        self.see("At most ");
        self.type_into("Leverage", typed);
    }

    /// The same for a key, which is shown as so many dots and nothing else.
    #[track_caller]
    pub(super) fn type_secretly_into(&mut self, label: &str, typed: &str) {
        self.fill_in(label, typed);
        let length = typed.chars().count();
        self.until(&format!("{length} dots in {label:?}"), |walk| {
            walk.screen()
                .texts()
                .iter()
                .any(|(text, _)| text.chars().count() == length && text.chars().all(|c| c == '•'))
        });
        self.assert_no_key();
    }

    /// The key is nowhere on the screen, whole or in part.
    #[track_caller]
    pub(super) fn assert_no_key(&self) {
        let digits = API_WALLET_KEY.trim_start_matches("0x");
        for part in [&digits[..12], &digits[digits.len() - 12..]] {
            assert!(!self.shows(part), "the key is on the screen");
        }
    }

    /// The value on `label`'s line of the topmost card or dialog that has one.
    pub(super) fn value_of(&self, label: &str) -> Option<String> {
        value_in(self.screen().texts(), label)
    }

    /// The same within the dialog called `title` alone, whatever the page under it says.
    pub(super) fn value_in_dialog(&self, title: &str, label: &str) -> Option<String> {
        let texts = self.screen().texts();
        let start = texts.iter().rposition(|(text, _)| text == title)?;
        value_in(&texts[start..], label)
    }

    #[track_caller]
    pub(super) fn see_value(&mut self, label: &str, value: &str) {
        let mut last = None;
        let started = Instant::now();
        while last.as_deref() != Some(value) {
            assert!(
                started.elapsed() < PATIENCE,
                "{label:?} says {last:?}, not {value:?}; on the screen: {:#?}",
                self.screen().words()
            );
            self.frame(Vec::new());
            last = self.value_of(label);
        }
    }

    /// The figure on `label`'s line, once there is one.
    #[track_caller]
    pub(super) fn see_figure(&mut self, label: &str, value: &str) {
        self.until(&format!("{value} as {label:?}"), |walk| {
            walk.value_of(label).as_deref().and_then(number) == Some(d(value))
        });
    }

    /// The rows of the panel's table about `market`, each from that cell on.
    pub(super) fn rows(&self, market: &str) -> Vec<Vec<String>> {
        let texts = self.tab.texts();
        let in_panel = |rect: &egui::Rect| rect.left() < TAB.x - SHEET;
        texts
            .iter()
            .filter(|(text, rect)| text == market && in_panel(rect))
            .map(|(_, first)| {
                let mut cells: Vec<_> = texts
                    .iter()
                    .filter(|(text, rect)| {
                        !text.is_empty()
                            && in_panel(rect)
                            && rect.left() >= first.left()
                            && (rect.center().y - first.center().y).abs() < 9.0
                    })
                    .collect();
                cells.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
                cells.into_iter().map(|(text, _)| text.clone()).collect()
            })
            .collect()
    }

    /// Waits for a row about `market` that has every one of `cells`: words as they are written,
    /// numbers by their value.
    #[track_caller]
    pub(super) fn see_row(&mut self, market: &str, cells: &[&str]) {
        self.until(&format!("a row of {market} with {cells:?}"), |walk| {
            walk.rows(market).iter().any(|row| has_cells(row, cells))
        });
    }

    #[track_caller]
    pub(super) fn see_no_row(&mut self, market: &str) {
        self.until(&format!("no row of {market}"), |walk| {
            walk.rows(market).is_empty()
        });
    }

    // ---- What a person does in several steps --------------------------------------------------

    /// Fills the order sheet in and waits until its button can be pressed.
    #[track_caller]
    pub(super) fn draft(&mut self, side: &str, kind: &str, size: &str, price: Option<&str>) {
        self.press(side);
        self.press(kind);
        if let Some(price) = price {
            self.type_into("Limit price", price);
        }
        self.type_into("Amount", size);
    }

    /// Drafts an order on the perpetual `coin`, reviews and places it, and waits until the exchange
    /// and the sheet both have it.
    #[track_caller]
    pub(super) fn trade(
        &mut self,
        side: &str,
        kind: &str,
        size: &str,
        price: Option<&str>,
        coin: &str,
    ) {
        self.draft(side, kind, size, price);
        self.press(&format!("{side} {coin}"));
        self.see(ORDER_QUESTION);
        self.place();
        self.see("Order placed.");
    }

    /// Presses "Place order" and waits until the exchange has one order more and the dialog is
    /// gone.
    #[track_caller]
    pub(super) fn place(&mut self) {
        let before = self.orders().len();
        self.press("Place order");
        self.until("the order at the exchange", |walk| {
            walk.orders().len() == before + 1 && !walk.has_button("Place order")
        });
    }

    /// Opens a position of `size` at the market, and waits for its row.
    #[track_caller]
    pub(super) fn open_position(&mut self, side: &str, size: &str, coin: &str) {
        self.trade(side, "Market", size, None, coin);
        self.press("Positions");
        let word = if side == "Buy" { "LONG" } else { "SHORT" };
        self.see_row(coin, &[word, size]);
    }

    /// Places a stop loss or take profit on the whole position in `coin`, from its row.
    #[track_caller]
    pub(super) fn protect(&mut self, coin: &str, kind: &str, price: &str) {
        self.press_beside(coin, "Stop loss or take profit");
        self.press(kind);
        self.type_into("Trigger price", price);
        self.press("Review order");
        self.see("Place this protection?");
        assert_eq!(self.value_of("Type").as_deref(), Some(kind));
        self.see_figure("Trigger price", price);
        self.place();
        self.see_no_more("Protect position");
    }

    // ---- The exchange -------------------------------------------------------------------------

    pub(super) fn orders(&self) -> Vec<FakeOrder> {
        self.exchange.rest.with_state(|state| state.orders.clone())
    }

    /// The orders that still wait.
    pub(super) fn waiting(&self) -> Vec<FakeOrder> {
        self.orders()
            .into_iter()
            .filter(|order| order.status == "open")
            .collect()
    }

    /// The position's size at the exchange, negative for a short, zero for none.
    pub(super) fn held(&self, coin: &str) -> Decimal {
        self.exchange.rest.with_state(|state| {
            state
                .positions
                .get(coin)
                .map_or(Decimal::ZERO, |position| position.size)
        })
    }

    /// What the wallet holds of a spot asset.
    pub(super) fn wallet(&self, asset: &str) -> Decimal {
        self.exchange.rest.with_state(|state| {
            state
                .wallet
                .as_ref()
                .and_then(|wallet| wallet.get(asset).copied())
                .unwrap_or_default()
        })
    }

    /// Has the exchange do something the app did not ask for.
    #[track_caller]
    pub(super) fn elsewhere(&self, command: &str) {
        let answer = self.exchange.command(command);
        assert!(!answer.contains("nothing done"), "{command}: {answer}");
    }

    // ---- Pictures -----------------------------------------------------------------------------

    /// Draws what the front window shows at `size` and in `theme`, on a screen of its own: the one
    /// that is clicked keeps its size. [`Picture::save`] writes it, which takes far longer.
    pub(super) fn picture(&mut self, size: Vec2, theme: egui::ThemePreference) -> Picture {
        let mut screen = Screen::new(size);
        screen.ctx.set_theme(theme);
        egui_extras::install_image_loaders(&screen.ctx);
        let page = self.app.page;
        let mut last = None;
        for _ in 0..12 {
            last = Some(screen.run(Vec::new(), |ui| self.app.draw(page, ui)));
        }
        Picture {
            screen,
            output: last.expect("drawn"),
        }
    }
}

/// A frame that is drawn and not written yet.
pub(super) struct Picture {
    screen: Screen,
    output: egui::FullOutput,
}

impl Picture {
    /// The texts that were cut short for want of room.
    pub(super) fn cut_short(&self) -> Vec<String> {
        Screen::truncated_text(&self.output)
    }

    /// Writes it as `name`.png. On any thread: the theme is taken from the screen.
    pub(super) fn save(mut self, name: &str) {
        let _theme = theme::RestoreDefaultTheme;
        theme::sync(&self.screen.ctx);
        self.screen.save(name, self.output);
    }
}

/// What stands to the right of `label` on its line, `texts` being in the order they were painted.
/// A word can be a label in one line and a value in another ("Market"): the topmost one that has a
/// value counts.
fn value_in(texts: &[(String, egui::Rect)], label: &str) -> Option<String> {
    (0..texts.len())
        .rev()
        .filter(|at| texts[*at].0 == label)
        .find_map(|at| {
            let line = texts[at].1;
            // A line's texts are painted one after the other, in some the value first.
            texts[at.saturating_sub(2)..texts.len().min(at + 3)]
                .iter()
                .filter(|(text, rect)| {
                    !text.is_empty()
                        && rect.left() > line.right()
                        && (rect.center().y - line.center().y).abs() < 9.0
                })
                .min_by(|a, b| a.1.left().total_cmp(&b.1.left()))
                .map(|(text, _)| text.clone())
        })
}

/// Whether a row has every one of `cells`: words as they are written, numbers by their value, also
/// the two of "0.0005 / 0.002".
fn has_cells(row: &[String], cells: &[&str]) -> bool {
    let numbers = |text: &str| -> Option<Vec<Decimal>> {
        text.split(" / ")
            .map(|part| part.replace(',', "").parse().ok())
            .collect()
    };
    cells.iter().all(|cell| {
        let wanted = numbers(cell);
        row.iter()
            .any(|shown| shown == cell || (wanted.is_some() && numbers(shown) == wanted))
    })
}
