//! The Broker tab: the brokers whose statements this app can read, the one picked, and the page its
//! statement is read on. What the account holds and the fills it made; a chart of one of those
//! stocks draws a line at what it cost. The Flex query id and token the statement is read with are
//! entered in Settings ▸ Brokers. Read-only: nothing here places an order.
//!
//! The tab opens on the picker ([`picker`]), which is where another broker will be offered; a pick
//! shows that broker's page ([`ibkr`] for IBKR). The statement itself lives in `host::ibkr`, which
//! owns the fetch, the statement last read and the token in the Keychain.
//!
//! Not `ui::broker`, the live-trading panel: this section only reads a broker's records.

mod ibkr;
pub(crate) mod logo;
mod picker;

use crate::host::ibkr::{IbkrHost, IbkrSnapshot};
use crate::i18n::tr;
use crate::service::notify::Notify;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::theme;
use eframe::egui::{self, Ui, UiBuilder};

/// The width a page keeps its content in, so a wide window keeps a readable line length.
const CONTENT_MAX_WIDTH: f32 = 1120.0;
/// The room a page keeps beside its content.
const PAGE_MARGIN: f32 = 16.0;

/// A broker the app reads statements from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Broker {
    InteractiveBrokers,
}

impl Broker {
    /// Every broker offered, in the order the picker lists them.
    pub const ALL: [Self; 1] = [Self::InteractiveBrokers];

    /// Its name, as the broker writes it: a brand, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Self::InteractiveBrokers => "Interactive Brokers",
        }
    }
}

/// What the tab asks the app to do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrokerTabAction {
    /// The empty state's Open Settings: show the page the statement is set up on.
    OpenSettings,
}

/// Which of the tab's two views is drawn: the brokers to pick from, or the page of the one picked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Picker,
    Page(Broker),
}

/// What the tab's buttons ask for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarAction {
    Back,
    Refresh,
}

type BarItem = kit::bar::Item<BarAction, ()>;
type BarButton = kit::bar::Button<BarAction, ()>;

/// Per-window state for the Broker tab: which view is shown, and the forms of the page it opened
/// onto. The statement, the token and what went wrong stay in the host.
pub struct BrokerTab {
    id: u64,
    view: View,
    ibkr: ibkr::Ibkr,
}

impl BrokerTab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            view: View::Picker,
            ibkr: ibkr::Ibkr::new(id),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn title(&self) -> String {
        tr!("Broker").to_owned()
    }

    pub fn ui(&mut self, ui: &mut Ui, host: &mut IbkrHost) -> Option<BrokerTabAction> {
        let ctx = ui.ctx().clone();
        let snapshot = host.snapshot();
        let mut back = false;
        let mut refresh = false;
        let mut open_settings = false;
        egui::Panel::top(egui::Id::unique(("broker-bar", self.id)))
            .exact_size(kit::bar::HEIGHT)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| {
                let (left, right) = bar_items(self.view, &snapshot);
                let actions = kit::bar::show(ui, &left, &right, |_, _, _, _| {});
                back = actions.contains(&BarAction::Back);
                refresh = actions.contains(&BarAction::Refresh);
            });
        if back {
            self.view = View::Picker;
        }
        match self.view {
            View::Picker => {
                if let Some(broker) = picker::page(ui, &snapshot, self.id) {
                    self.view = View::Page(broker);
                }
            }
            View::Page(broker) => {
                open_settings = self.ibkr.page(ui, &snapshot, host, broker);
            }
        }
        if refresh {
            host.refresh(Notify::from(&ctx));
            ui.ctx().request_repaint();
        }
        open_settings.then_some(BrokerTabAction::OpenSettings)
    }
}

/// The bar's items: back to the picker on the left, once a broker is picked, and Refresh, which
/// asks the broker for the statement again, at the right.
fn bar_items(view: View, snapshot: &IbkrSnapshot) -> (Vec<BarItem>, Vec<BarItem>) {
    let View::Page(broker) = view else {
        return (Vec::new(), Vec::new());
    };
    (
        vec![BarItem::Button(
            BarButton::new("broker-back", tr!("Back to the brokers"))
                .icon(Icon::ChevronLeft)
                .label(tr!("Brokers"))
                .on_click(BarAction::Back),
        )],
        vec![BarItem::Button(
            BarButton::new("broker-refresh", refresh_tip(broker, snapshot))
                .icon(Icon::Repeat)
                .label(tr!("Refresh"))
                .busy(snapshot.reading)
                .enabled(snapshot.is_connected() && !snapshot.reading)
                .on_click(BarAction::Refresh),
        )],
    )
}

/// What the Refresh button says it will do, in the words of the broker it would ask: each broker
/// names its own statement and the settings it is read with.
fn refresh_tip(broker: Broker, snapshot: &IbkrSnapshot) -> String {
    match broker {
        Broker::InteractiveBrokers => ibkr::refresh_tip(snapshot),
    }
}

/// Runs `content` in the page's centred column, inset from the window's edges.
pub(crate) fn centred<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let full = ui.max_rect();
    let width = full.width().min(CONTENT_MAX_WIDTH) - 2.0 * PAGE_MARGIN;
    let left = full.center().x - width / 2.0;
    let column = egui::Rect::from_min_max(
        egui::pos2(left, full.top()),
        egui::pos2(left + width, full.bottom()),
    );
    ui.scope_builder(UiBuilder::new().max_rect(column), content)
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::MemoryBackend;
    use crate::service::keychain::flex_token::FlexTokenStore;
    use crate::store::Store;
    use crate::ui::render_tests::{Clicker, Screen};
    use degenview_broker_core::{
        AssetCategory, Nav, OptionRight, ParsedPositions, Position, SoldOption, Trade, TradeSide,
    };
    use eframe::egui::vec2;
    use std::sync::{Arc, Mutex};

    /// A host with nothing read yet, on a memory store and a memory secret store: the page as it is
    /// drawn the first time.
    fn host(report: Option<ParsedPositions>) -> IbkrHost {
        let store = Arc::new(Mutex::new(
            Store::open_in_memory().expect("in-memory store"),
        ));
        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        let mut host = IbkrHost::new(store, tokens, crate::host::ibkr::no_rates());
        if let Some(report) = report {
            host.plant_statement(report);
            // What the app's own rates made of the account's value: a test's host is given no rate
            // service, so the dollars are planted as the worker would have worked them out.
            host.plant_nav_usd(usd());
        }
        host
    }

    /// A statement of one holding, one fill of it, one contract sold and one row no chart takes.
    fn report() -> ParsedPositions {
        use degenview_broker_core::{SkipReason, Skipped};
        ParsedPositions {
            positions: vec![Position {
                account: "U1234567".to_owned(),
                conid: None,
                symbol: "NU".to_owned(),
                description: "Nu Holdings Ltd - Class A".to_owned(),
                category: AssetCategory::Stock,
                listing_exchange: "NYSE".to_owned(),
                currency: "USD".to_owned(),
                quantity: 300.0,
                cost_basis_price: 12.003_333_3,
                cost_basis_money: Some(3_601.0),
                mark_price: Some(13.47),
                position_value: Some(4_041.0),
                report_date: None,
            }],
            trades: vec![Trade {
                account: "U1234567".to_owned(),
                conid: None,
                symbol: "NU".to_owned(),
                category: AssetCategory::Stock,
                currency: "USD".to_owned(),
                side: TradeSide::Buy,
                quantity: 300.0,
                price: 12.01,
                at_ms: 1_770_126_000_000,
            }],
            option_fills: vec![Trade {
                account: "U1234567".to_owned(),
                conid: None,
                symbol: "NU    270115C00015000".to_owned(),
                category: AssetCategory::Other("OPT".to_owned()),
                currency: "USD".to_owned(),
                side: TradeSide::Sell,
                quantity: 3.0,
                price: 6.5,
                at_ms: 1_770_212_400_000,
            }],
            options: vec![SoldOption {
                underlying: "NU".to_owned(),
                symbol: "NU    270115C00018000".to_owned(),
                conid: None,
                right: OptionRight::Call,
                strike: 18.0,
                expiry_ms: degenview_market_core::market::session::at_local(
                    degenview_market_core::calendar::days_from_civil(2027, 1, 15),
                    degenview_market_core::market::session::OPEN_MS,
                ),
                contracts: 3.0,
                premium: 6.5,
                currency: "USD".to_owned(),
                sold_at_ms: Some(1_770_212_400_000),
                closed_at_ms: None,
                bought_back: None,
            }],
            bond_fills: vec![Trade {
                account: "U1234567".to_owned(),
                conid: None,
                symbol: "US912828XG87".to_owned(),
                category: AssetCategory::Other("BOND".to_owned()),
                currency: "USD".to_owned(),
                side: TradeSide::Buy,
                quantity: 10_000.0,
                price: 98.5156,
                at_ms: 1_770_300_000_000,
            }],
            skipped: vec![Skipped {
                symbol: "AAPL  260116C00200000".to_owned(),
                category: AssetCategory::Other("OPT".to_owned()),
                reason: SkipReason::NotAChartable,
            }],
            unreadable: 1,
            sections: vec![
                "Equity Summary in Base".to_owned(),
                "Open Positions".to_owned(),
                "Trades".to_owned(),
            ],
            nav: Some(nav()),
            ..ParsedPositions::default()
        }
    }

    /// The account's value, in the account's own currency and its parts: what the page states above
    /// the positions.
    fn nav() -> Nav {
        Nav {
            account: "U1234567".to_owned(),
            currency: "EUR".to_owned(),
            total: 86_127.711_446_018,
            cash: Some(24_915.034_089_418),
            stocks: Some(48_205.189_404_4),
            options: Some(-5_095.915_636_7),
            bonds: Some(0.0),
            report_date: degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z"),
        }
    }

    /// What the app's own rate service made of that figure, as the worker would have worked it out.
    fn usd() -> crate::host::ibkr::NavInUsd {
        crate::host::ibkr::NavInUsd {
            total: 93_327.986_556,
            rate: 1.0836,
            rate_ms: degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z")
                .expect("a day"),
        }
    }

    /// The tab opens on the brokers, and a click on one shows its page: the tab is a way into a
    /// broker, not a page about one.
    #[test]
    fn the_tab_opens_on_the_brokers_and_a_click_shows_the_one_picked() {
        let mut host = host(Some(report()));
        let mut tab = BrokerTab::new(1);
        // Tall enough for the whole page, so every table it carries is drawn rather than scrolled
        // out of the window.
        let mut screen = Clicker::new(vec2(1100.0, 1300.0));
        {
            let mut body = |ui: &mut Ui| {
                let _ = tab.ui(ui, &mut host);
            };
            // Two frames: the first lays the page out, the second draws it where it sits.
            screen.frame(Vec::new(), &mut body);
            screen.frame(Vec::new(), &mut body);
            assert!(
                screen.words().contains(&"Interactive Brokers"),
                "{:?}",
                screen.words()
            );
            assert!(
                !screen.words().contains(&tr!("Current positions")),
                "the page is behind the picker: {:?}",
                screen.words()
            );
            screen.click_text("Interactive Brokers", &mut body);
        }
        let words = screen.words();
        assert!(
            words.iter().any(|text| *text == tr!("Current positions")),
            "{words:?}"
        );
        assert!(words.contains(&"NU"), "{words:?}");
        assert!(
            words.iter().any(|text| *text == tr!("Options sold")),
            "{words:?}"
        );
        assert!(words.contains(&"NU 18 Call · Jan 15, 2027"), "{words:?}");
        assert!(
            words.iter().any(|text| *text == tr!("Past trades")),
            "{words:?}"
        );
        // The bonds the statement carries are a table of their own, beside the shares' and the
        // contracts' fills.
        assert!(
            words.iter().any(|text| *text == tr!("Bond fills")),
            "{words:?}"
        );
        assert!(words.contains(&"US912828XG87"), "{words:?}");
    }

    /// A statement that is not set up points at the Settings page where the query id and token are
    /// entered, and says so with a button.
    #[test]
    fn the_unconfigured_page_offers_the_settings_page() {
        let mut host = host(None);
        let mut tab = BrokerTab::new(1);
        tab.view = View::Page(Broker::InteractiveBrokers);
        let mut screen = Clicker::new(vec2(900.0, 700.0));
        let mut clicked = None;
        {
            let mut body = |ui: &mut Ui| {
                if let Some(action) = tab.ui(ui, &mut host) {
                    clicked = Some(action);
                }
            };
            screen.frame(Vec::new(), &mut body);
            screen.frame(Vec::new(), &mut body);
            assert!(
                screen.words().contains(&tr!("Open Settings")),
                "{:?}",
                screen.words()
            );
            screen.click_text(tr!("Open Settings"), &mut body);
        }
        assert_eq!(clicked, Some(BrokerTabAction::OpenSettings));
    }

    /// The account's value is on the page above the positions: the statement's own figure, and the
    /// dollars the app's rate service made of it, marked as an estimate.
    #[test]
    fn the_page_states_what_the_account_was_worth() {
        let mut host = host(Some(report()));
        let mut tab = BrokerTab::new(1);
        tab.view = View::Page(Broker::InteractiveBrokers);
        let mut screen = Screen::new(vec2(1100.0, 800.0));
        screen.run(Vec::new(), |ui| {
            let _ = tab.ui(ui, &mut host);
        });
        let output = screen.run(Vec::new(), |ui| {
            let _ = tab.ui(ui, &mut host);
        });
        let words = Screen::words(&output);
        for expected in ["Account value", "€86,127.71", "≈ $93,327.99"] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not on the page: {words:?}"
            );
        }
    }

    /// The picker in the pseudo-locale, 40% longer than English: nothing is cut, and no literal
    /// slipped past `tr!`.
    #[test]
    fn the_picker_is_drawn_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        let mut host = host(Some(report()));
        let mut tab = BrokerTab::new(1);
        let mut screen = Screen::new(vec2(900.0, 600.0));
        let output = with_locale(Locale::PSEUDO, || {
            screen.run(Vec::new(), |ui| {
                let _ = tab.ui(ui, &mut host);
            })
        });
        let words = Screen::words(&output);
        assert!(
            Screen::truncated_text(&output).is_empty(),
            "{:?}",
            Screen::truncated_text(&output)
        );
        let untranslated = Screen::untranslated(&words, &["Interactive Brokers"]);
        assert!(untranslated.is_empty(), "{untranslated:?}");
    }

    /// The tab as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// broker_page_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib broker_page_gallery -- --ignored"]
    fn broker_page_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let mut empty_host = host(None);
        let mut host = host(Some(report()));
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            // Tall enough for every table the page carries: the picture is of the whole page.
            let mut screen = Screen::new(vec2(1200.0, 1400.0));
            apply(&screen.ctx, app_theme);
            // The picker and the page it opens onto. The first frame lays each one out, the second
            // draws it where it sits.
            let mut tab = BrokerTab::new(1);
            screen.run(Vec::new(), |ui| {
                let _ = tab.ui(ui, &mut host);
            });
            let picked = screen.run(Vec::new(), |ui| {
                let _ = tab.ui(ui, &mut host);
            });
            if gallery_dir().is_some() {
                screen.save(&format!("broker-picker-{name}"), picked);
            }
            tab.view = View::Page(Broker::InteractiveBrokers);
            screen.run(Vec::new(), |ui| {
                let _ = tab.ui(ui, &mut host);
            });
            let page = screen.run(Vec::new(), |ui| {
                let _ = tab.ui(ui, &mut host);
            });
            if gallery_dir().is_some() {
                screen.save(&format!("broker-page-{name}"), page);
            }
            // The page before the Flex query id and token are set: the empty state and its way
            // into Settings.
            let mut empty_tab = BrokerTab::new(2);
            empty_tab.view = View::Page(Broker::InteractiveBrokers);
            screen.run(Vec::new(), |ui| {
                let _ = empty_tab.ui(ui, &mut empty_host);
            });
            let empty = screen.run(Vec::new(), |ui| {
                let _ = empty_tab.ui(ui, &mut empty_host);
            });
            if gallery_dir().is_some() {
                screen.save(&format!("broker-page-empty-{name}"), empty);
            }
        }
    }
}
