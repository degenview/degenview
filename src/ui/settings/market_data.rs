//! Settings ▸ Market Data: the outside services DegenView reads market data and company
//! information from, one folding card each. Each card draws the service's own form; this page
//! only says how the service is doing and which cards are unfolded.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::i18n::{tr, tr_c};
use crate::model::custom::is_dxfeed;
use crate::ui::icons::Icon;
use crate::ui::kit::Tone;
use crate::ui::settings::api_keys::{self, KeyPage};
use crate::ui::settings::data_sources::{self, SourceRow};
use crate::ui::settings::forms::{FormAction, FormInputs, KeyForms};
use crate::ui::settings::tiingo::{self, TiingoAction, TiingoState};
use crate::ui::settings::{fold_card, ibkr, sec_edgar};
use crate::ui::{kit, theme};
use degenview_market_core::DataSource;
use eframe::egui;

/// One service on the page.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Service {
    Alpaca,
    Ibkr,
    TwelveData,
    DxFeed,
    Oanda,
    Tiingo,
    Bitpanda,
    CoinMarketCap,
    SecEdgar,
}

impl Service {
    /// In the order the page lists them.
    pub const ALL: [Self; 9] = [
        Self::Alpaca,
        Self::Ibkr,
        Self::TwelveData,
        Self::DxFeed,
        Self::Oanda,
        Self::Tiingo,
        Self::Bitpanda,
        Self::CoinMarketCap,
        Self::SecEdgar,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Alpaca => "Alpaca",
            Self::Oanda => "Oanda",
            Self::Tiingo => "Tiingo",
            Self::TwelveData => "Twelve Data",
            Self::DxFeed => "dxFeed",
            Self::Bitpanda => "Bitpanda",
            Self::Ibkr => "Interactive Brokers",
            Self::CoinMarketCap => "CoinMarketCap",
            Self::SecEdgar => "SEC EDGAR",
        }
    }

    /// The service's line mark, which the Setup Assistant shows.
    pub(in crate::ui) fn icon(self) -> Icon {
        match self {
            Self::Alpaca => Icon::AlpacaMark,
            Self::Oanda => Icon::OandaMark,
            Self::Tiingo => Icon::TiingoMark,
            Self::TwelveData => Icon::TwelveDataMark,
            Self::DxFeed => Icon::ChartUptrend,
            Self::Bitpanda => Icon::BitpandaMark,
            Self::Ibkr => Icon::IbkrMark,
            Self::CoinMarketCap => Icon::CoinMarketCapMark,
            Self::SecEdgar => Icon::SecEdgarMark,
        }
    }

    /// The market data source whose logo the card wears; dxFeed and the SEC are not one.
    fn source(self) -> Option<DataSource> {
        Some(match self {
            Self::Alpaca => DataSource::Alpaca,
            Self::Oanda => DataSource::Oanda,
            Self::Tiingo => DataSource::Tiingo,
            Self::TwelveData => DataSource::TwelveData,
            Self::Bitpanda => DataSource::Bitpanda,
            Self::Ibkr => DataSource::Ibkr,
            Self::CoinMarketCap => DataSource::CoinMarketCap,
            Self::DxFeed | Self::SecEdgar => return None,
        })
    }

    /// The line under the name: what the service is for.
    fn summary(self) -> &'static str {
        match self {
            Self::Alpaca => tr!("US stocks and ETFs"),
            Self::Oanda => tr!("Forex, metals and index CFDs"),
            Self::Tiingo => tr!("Forex history kept on this computer"),
            Self::TwelveData => tr!("Stocks, forex, metals and coins"),
            Self::DxFeed => tr!("US stocks, forex and futures"),
            Self::Bitpanda => tr!("Crypto markets"),
            Self::Ibkr => tr!("US shares and funds"),
            Self::CoinMarketCap => tr!("Market sentiment charts"),
            Self::SecEdgar => tr!("Earnings dates and filings"),
        }
    }

    /// What sets the service apart, shown beside its name. "Free" is one anybody can use without
    /// paying: a free plan, a practice account, a public demo or no account at all.
    fn chips(self) -> Vec<&'static str> {
        let free = match self {
            Self::Alpaca
            | Self::TwelveData
            | Self::Oanda
            | Self::Tiingo
            | Self::CoinMarketCap
            | Self::SecEdgar => Some(tr_c!("price", "Free")),
            Self::DxFeed => Some(tr!("Free demo")),
            Self::Ibkr | Self::Bitpanda => None,
        };
        let recommended = (self == Self::Alpaca).then(|| tr!("Recommended"));
        recommended.into_iter().chain(free).collect()
    }

    /// What the unfolded card says first.
    fn about(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Alpaca => tr!("Connect Alpaca to chart US stocks and ETFs in DegenView."),
            Self::Oanda => {
                tr!("Connect Oanda to chart forex, metals and index CFDs in DegenView.")
            }
            Self::Tiingo => tr!(
                "Connect Tiingo's free plan to chart forex pairs, metals and index CFDs, with their history kept on this computer."
            ),
            Self::TwelveData => tr!(
                "Connect a Twelve Data API key to search and chart US stocks and ETFs, forex pairs, metals and coins. The free plan is enough."
            ),
            Self::DxFeed => {
                return Cow::Owned(tr!(
                    "Candles from dxFeed's market data. Each symbol becomes a series called {example}, on charts, in watchlists, scripts and alerts.",
                    example = "CUSTOM:DX_SPY"
                ));
            }
            Self::Bitpanda => tr!(
                "Connect a Bitpanda Fusion API key to search and chart the crypto markets Bitpanda trades."
            ),
            Self::Ibkr => tr!(
                "Chart US shares and funds from Trader Workstation or IB Gateway, with the prices your Interactive Brokers account has."
            ),
            Self::CoinMarketCap => {
                tr!("Market sentiment charts, with optional higher API rate limits.")
            }
            Self::SecEdgar => tr!("Load earnings dates and company filings from the SEC."),
        })
    }

    /// The key form the card draws, for the services that are one.
    fn key_page(self) -> Option<KeyPage> {
        match self {
            Self::Alpaca => Some(KeyPage::Alpaca),
            Self::Oanda => Some(KeyPage::Oanda),
            Self::Tiingo => Some(KeyPage::Tiingo),
            Self::TwelveData => Some(KeyPage::TwelveData),
            Self::Bitpanda => Some(KeyPage::Bitpanda),
            Self::CoinMarketCap => Some(KeyPage::CoinMarketCap),
            Self::DxFeed | Self::Ibkr | Self::SecEdgar => None,
        }
    }
}

/// Which cards are unfolded.
#[derive(Default)]
pub struct MarketDataState {
    open: HashSet<Service>,
    /// The card to bring into view, set by whoever asked for one service.
    reveal: Option<Service>,
}

impl MarketDataState {
    pub fn is_open(&self, service: Service) -> bool {
        self.open.contains(&service)
    }

    /// Unfolds `service` and scrolls to it at the next draw.
    pub fn open(&mut self, service: Service) {
        self.open.insert(service);
        self.reveal = Some(service);
    }

    fn toggle(&mut self, service: Service) {
        if !self.open.remove(&service) {
            self.open.insert(service);
        }
    }
}

/// What the cards read and write.
pub(in crate::ui) struct Page<'a> {
    pub state: &'a mut MarketDataState,
    pub forms: &'a mut KeyForms,
    pub tiingo: &'a mut TiingoState,
    pub inputs: &'a FormInputs,
    /// The custom sources and what they are doing, dxFeed's among them.
    pub sources: &'a data_sources::Input,
    pub sources_state: &'a mut data_sources::State,
}

/// What the cards ask for.
#[derive(Default)]
pub(in crate::ui) struct Asked {
    pub forms: Vec<FormAction>,
    pub tiingo: Vec<TiingoAction>,
    pub sources: Vec<data_sources::Action>,
    /// A card sent the person to the Custom Sources page.
    pub open_custom_sources: bool,
}

pub(in crate::ui) fn body(ui: &mut egui::Ui, page: &mut Page<'_>) -> Asked {
    let mut asked = Asked::default();
    for service in Service::ALL {
        ui.push_id(service.title(), |ui| {
            card(ui, page, service, &mut asked);
        });
        ui.add_space(10.0);
    }
    if !page.state.is_open(Service::Tiingo) {
        // Unfolding the card again reads the history again.
        page.tiingo.leave();
    }
    asked
}

fn card(ui: &mut egui::Ui, page: &mut Page<'_>, service: Service, asked: &mut Asked) {
    let open = page.state.is_open(service);
    let badge = badge(page, service);
    let chips = service.chips();
    let head = fold_card::Header {
        name: service.title(),
        summary: service.summary(),
        chips: &chips,
        badge: badge.as_ref().map(|(text, tone)| (text.as_str(), *tone)),
    };
    let (response, rect) = fold_card::show(
        ui,
        &head,
        open,
        |ui, tile| match service.source() {
            Some(source) => fold_card::brand_mark(ui, source, tile),
            None => kit::paint_card_badge(ui, tile, service.icon()),
        },
        |ui| unfolded(ui, page, service, asked),
    );
    if response.clicked() {
        page.state.toggle(service);
    }
    if page.state.reveal == Some(service) {
        page.state.reveal = None;
        ui.scroll_to_rect(rect, Some(egui::Align::TOP));
    }
}

/// How the service is doing, where the app knows without asking it.
fn badge(page: &mut Page<'_>, service: Service) -> Option<(String, Tone)> {
    if let Some(key_page) = service.key_page() {
        let (text, tone) = api_keys::saved_badge(&page.forms.api_keys, key_page);
        return Some((text.to_owned(), tone));
    }
    match service {
        Service::DxFeed => Some(match dxfeed_sources(page.sources).next() {
            Some(row) => {
                let (word, tone) = data_sources::words::state(&row.status, true);
                (word.to_owned(), tone)
            }
            None => (tr!("Not configured").to_owned(), Tone::Neutral),
        }),
        Service::SecEdgar => {
            let (text, tone) = sec_edgar::badge(&page.inputs.sec_contact);
            Some((text.to_owned(), tone))
        }
        // Whether the program answers is only known from a test.
        _ => None,
    }
}

fn unfolded(ui: &mut egui::Ui, page: &mut Page<'_>, service: Service, asked: &mut Asked) {
    // The forms space themselves, as they do on a page.
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add(
        egui::Label::new(kit::text(
            service.about().as_ref(),
            kit::size::SUBHEADLINE + 1.0,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.add_space(14.0);
    if let Some(key_page) = service.key_page() {
        api_keys::page_body(ui, &mut page.forms.api_keys, key_page);
    }
    match service {
        Service::DxFeed => dxfeed_body(ui, page, asked),
        Service::Tiingo => tiingo::history_body(ui, page.tiingo, &mut asked.tiingo),
        Service::Ibkr => {
            if let Some(connection) = ibkr::body(ui, &mut page.forms.ibkr, &page.inputs.ibkr) {
                asked.forms.push(FormAction::SetIbkrConnection(connection));
            }
        }
        Service::SecEdgar => {
            if let Some(contact) =
                sec_edgar::body(ui, &mut page.forms.sec_edgar, &page.inputs.sec_contact)
            {
                asked.forms.push(FormAction::SetSecContact(contact));
            }
        }
        _ => {}
    }
}

fn dxfeed_sources(input: &data_sources::Input) -> impl Iterator<Item = &SourceRow> {
    input.rows.iter().filter(|row| is_dxfeed(&row.source))
}

/// The dxFeed sources already added, which are looked after on the Custom Sources page, and the
/// form that adds one.
fn dxfeed_body(ui: &mut egui::Ui, page: &mut Page<'_>, asked: &mut Asked) {
    let mut any = false;
    for row in dxfeed_sources(page.sources) {
        any = true;
        let (word, tone) = data_sources::words::state(&row.status, true);
        ui.horizontal(|ui| {
            kit::status_badge(ui, word, tone);
            ui.add(
                egui::Label::new(kit::text(
                    format!(
                        "{} · {}",
                        row.source.name,
                        data_sources::symbols(&row.series)
                    ),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_primary(),
                ))
                .truncate(),
            );
        });
        ui.add_space(8.0);
    }
    if any {
        if kit::push_button(ui, None, tr!("Manage in Custom Sources"), true).clicked() {
            asked.open_custom_sources = true;
        }
        ui.add_space(14.0);
    }
    data_sources::dxfeed::show(ui, &mut page.sources_state.dxfeed, &mut asked.sources);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::settings::window::{SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell};
    use crate::ui::theme::{AppTheme, RestoreDefaultTheme, apply};

    #[test]
    fn asking_for_a_service_unfolds_its_card_and_a_click_folds_it() {
        let mut state = MarketDataState::default();
        assert!(!state.is_open(Service::Tiingo));
        state.open(Service::Tiingo);
        state.open(Service::Tiingo);
        assert!(state.is_open(Service::Tiingo));
        state.toggle(Service::Tiingo);
        assert!(!state.is_open(Service::Tiingo));
    }

    /// The page folded and with cards open, in both themes; with `DEGENVIEW_GALLERY_DIR` set it
    /// is written out to look at. Run it with `DEGENVIEW_NO_KEYCHAIN=1`.
    #[test]
    #[ignore = "reads the key stores and writes images for a person to look at"]
    fn gallery_of_the_market_data_page() {
        let _theme = RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (shown, open) in [
                ("folded", vec![]),
                ("alpaca", vec![Service::Alpaca]),
                ("tiingo", vec![Service::Tiingo]),
                ("ibkr", vec![Service::Ibkr]),
                ("dxfeed", vec![Service::DxFeed]),
                ("sec", vec![Service::SecEdgar]),
            ] {
                let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, -500.0));
                egui_extras::install_image_loaders(&screen.ctx);
                apply(&screen.ctx, app_theme);
                let mut state = MarketDataState::default();
                open.into_iter().for_each(|one| state.open(one));
                let mut forms = KeyForms::default();
                let mut tiingo = TiingoState::default();
                let inputs = FormInputs::default();
                let sources = data_sources::Input::default();
                let mut sources_state = data_sources::State::default();
                let mut last = None;
                for _ in 0..12 {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    last = Some(screen.run(Vec::new(), |ui| {
                        let mut shell =
                            ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                        page_shell(
                            &mut shell,
                            SettingsSection::MarketData,
                            "Connect the services DegenView reads market data and company filings from.",
                            |ui| {
                                body(
                                    ui,
                                    &mut Page {
                                        state: &mut state,
                                        forms: &mut forms,
                                        tiingo: &mut tiingo,
                                        inputs: &inputs,
                                        sources: &sources,
                                        sources_state: &mut sources_state,
                                    },
                                );
                            },
                        );
                    }));
                }
                if gallery_dir().is_some() {
                    screen.save(
                        &format!("settings-market-data-{shown}-{name}"),
                        last.expect("a frame"),
                    );
                }
            }
        }
    }
}
