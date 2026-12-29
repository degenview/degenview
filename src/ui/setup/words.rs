//! What the Setup Assistant says about each step: its name, what it is for, what it costs, why it
//! is asked and what it gives. The wording of the key forms themselves stays with Settings, whose
//! pieces the steps draw; this is the part around them.

use crate::i18n::tr;
use crate::model::setup::{Occasion, StepKey};
use crate::ui::icons::Icon;
use crate::ui::settings::api_keys::KeyPage;
use crate::ui::settings::market_data::Service;
use crate::ui::settings::window::SettingsSection;

/// The Settings page a step is the setup of; the import has none.
pub fn section(step: StepKey) -> Option<SettingsSection> {
    match step {
        StepKey::Sync => Some(SettingsSection::Sync),
        StepKey::MetaTrader => Some(SettingsSection::MetaTrader),
        StepKey::TradingView => None,
        _ => service(step).map(|_| SettingsSection::MarketData),
    }
}

/// The card of the Market Data page a step is the setup of.
pub fn service(step: StepKey) -> Option<Service> {
    match step {
        StepKey::Alpaca => Some(Service::Alpaca),
        StepKey::Oanda => Some(Service::Oanda),
        StepKey::ForexCom => Some(Service::ForexCom),
        StepKey::Tiingo => Some(Service::Tiingo),
        StepKey::DxFeed => Some(Service::DxFeed),
        StepKey::CoinMarketCap => Some(Service::CoinMarketCap),
        StepKey::SecEdgar => Some(Service::SecEdgar),
        StepKey::MetaTrader | StepKey::Sync | StepKey::TradingView => None,
    }
}

/// The key form a step draws, for the steps that are one.
pub fn key_page(step: StepKey) -> Option<KeyPage> {
    match step {
        StepKey::Alpaca => Some(KeyPage::Alpaca),
        StepKey::Oanda => Some(KeyPage::Oanda),
        StepKey::ForexCom => Some(KeyPage::ForexCom),
        StepKey::Tiingo => Some(KeyPage::Tiingo),
        StepKey::CoinMarketCap => Some(KeyPage::CoinMarketCap),
        _ => None,
    }
}

/// The step's logo, for the steps that are a provider: the line mark Settings' sidebar shows, so
/// the two match. The others have only an icon.
pub fn mark(step: StepKey) -> Option<Icon> {
    match step {
        StepKey::Alpaca
        | StepKey::Oanda
        | StepKey::ForexCom
        | StepKey::Tiingo
        | StepKey::DxFeed
        | StepKey::CoinMarketCap
        | StepKey::SecEdgar => Some(icon(step)),
        StepKey::MetaTrader | StepKey::Sync | StepKey::TradingView => None,
    }
}

pub fn icon(step: StepKey) -> Icon {
    service(step).map_or_else(
        || section(step).map_or(Icon::Download, SettingsSection::icon),
        Service::icon,
    )
}

pub fn title(step: StepKey) -> &'static str {
    match step {
        StepKey::TradingView => tr!("Import from TradingView"),
        _ => service(step).map_or_else(
            || section(step).map_or("", SettingsSection::title),
            Service::title,
        ),
    }
}

/// One line on what the step is for.
pub fn subtitle(step: StepKey) -> &'static str {
    match step {
        StepKey::Alpaca => tr!("US stocks and ETFs"),
        StepKey::Oanda => tr!("Forex, metals and index CFDs"),
        StepKey::ForexCom => tr!("Your FOREX.com account's markets"),
        StepKey::Tiingo => tr!("Forex history kept on this computer"),
        StepKey::DxFeed => tr!("US stocks and indices"),
        StepKey::CoinMarketCap => tr!("Market sentiment charts"),
        StepKey::MetaTrader => tr!("Your broker's markets"),
        StepKey::SecEdgar => tr!("Earnings dates and filings"),
        StepKey::Sync => tr!("The same setup on every Mac"),
        StepKey::TradingView => tr!("Bring layouts, drawings, watchlists and scripts over"),
    }
}

/// What it costs, as short chips. The first one is also what the list on the welcome page says.
pub fn chips(step: StepKey) -> Vec<&'static str> {
    match step {
        StepKey::Alpaca => vec![tr!("Free account")],
        StepKey::Oanda => vec![tr!("Free practice account")],
        StepKey::ForexCom => vec![tr!("Needs an account and an AppKey"), tr!("Optional")],
        StepKey::Tiingo => vec![tr!("Free plan")],
        StepKey::DxFeed => vec![tr!("Free demo"), tr!("Optional")],
        StepKey::CoinMarketCap => vec![tr!("Free Basic plan"), tr!("Optional")],
        StepKey::MetaTrader => vec![tr!("Free, no account"), tr!("Optional")],
        StepKey::SecEdgar => vec![tr!("Free, no account")],
        StepKey::Sync => vec![tr!("Free with your Apple Account")],
        StepKey::TradingView => vec![tr!("Preview first")],
    }
}

/// Why the key, account or permission is asked for.
pub fn why(step: StepKey) -> &'static str {
    match step {
        StepKey::Alpaca => tr!(
            "US stock data comes from Alpaca. A free account is enough: connect it here. Without one, stock charts use Yahoo Finance."
        ),
        StepKey::ForexCom => tr!(
            "Chart currency pairs and CFDs with the prices of your FOREX.com account. It needs your sign-in and an AppKey that FOREX.com issues on request."
        ),
        StepKey::Oanda => {
            tr!("Oanda's markets need an account ID and an access token. A practice account works.")
        }
        StepKey::Tiingo => tr!(
            "Tiingo's free plan covers forex pairs, metals and index CFDs. DegenView keeps the history it downloads on this computer, so it stays within the plan's limits."
        ),
        StepKey::DxFeed => tr!(
            "dxFeed's public demo charts a few US stocks, ETFs and indices without an account. With a dxFeed account of your own you get the markets it includes."
        ),
        StepKey::CoinMarketCap => tr!(
            "Sentiment charts such as Fear and Greed and Altcoin Season come from CoinMarketCap. They work without a key; a free one raises the request limits."
        ),
        StepKey::MetaTrader => tr!(
            "MetaTrader 5 is running on this computer. DegenView can chart your broker's symbols from it. It only reads: it never signs in or places orders."
        ),
        StepKey::SecEdgar => tr!(
            "The SEC asks automated requests to say who to write to. It doesn't check the address, so a made-up one such as name@example.com works too."
        ),
        StepKey::Sync => tr!(
            "iCloud Sync uses your Apple Account and your own iCloud storage, so there is nothing else to sign up for."
        ),
        StepKey::TradingView => {
            tr!("Layouts, drawings, watchlists and scripts the TradingView app has loaded.")
        }
    }
}

/// What the step gives, two or three lines for the "What you get" card.
pub fn benefits(step: StepKey) -> Vec<&'static str> {
    match step {
        StepKey::Alpaca => vec![
            tr!(
                "Live quotes and candles for US stocks and ETFs from an official feed, with years of intraday history"
            ),
            tr!("Company search by name, dividends and splits"),
        ],
        StepKey::ForexCom => vec![
            tr!("Currency pairs, metals and index CFDs from your own account"),
            tr!("Works with demo and live accounts"),
        ],
        StepKey::Oanda => vec![
            tr!("Forex pairs, metals and index CFDs from Oanda"),
            tr!("Works with practice and live accounts"),
        ],
        StepKey::Tiingo => vec![
            tr!("Forex pairs, metals and index CFDs, live and with history"),
            tr!("History kept on this computer, within the free plan's limits"),
        ],
        StepKey::DxFeed => vec![
            tr!("Live quotes and candles, searched with DXFEED: before a symbol"),
            tr!("No account needed for the demo, which runs about 15 minutes late"),
        ],
        StepKey::CoinMarketCap => vec![
            tr!("Fear and Greed and Altcoin Season charts"),
            tr!("Higher request limits with a free Basic plan key"),
        ],
        StepKey::MetaTrader => vec![
            tr!("Your broker's prices and history, under its own symbol names"),
            tr!("Candles load as you open and scroll a chart"),
        ],
        StepKey::SecEdgar => vec![
            tr!("Earnings dates for US stocks, marked on the chart"),
            tr!("Company filings in the Financials window"),
        ],
        StepKey::Sync => vec![
            tr!("Watchlists, layouts, drawings, templates and scripts, the same on every Mac"),
            tr!("Portfolios and paper-trading accounts too"),
            tr!("API keys are never synced"),
        ],
        StepKey::TradingView => Vec::new(),
    }
}

/// The welcome page's headline.
pub fn welcome_title(occasion: Occasion) -> &'static str {
    match occasion {
        Occasion::First => tr!("Welcome to DegenView"),
        Occasion::New => tr!("Something New to Set Up"),
        Occasion::Opened => tr!("Setup Assistant"),
    }
}

pub fn welcome_subtitle(occasion: Occasion) -> &'static str {
    match occasion {
        Occasion::First => {
            tr!("A few free keys unlock more markets and features. Every step is optional.")
        }
        Occasion::New => tr!("Since you last went through setup, DegenView added these."),
        Occasion::Opened => {
            tr!("Review what is set up and finish the rest. Every step is optional.")
        }
    }
}

/// What the import brings over, kind by kind, for the TradingView step: an icon, a name and a line
/// on what it holds. Without numbers, because nothing of TradingView's data is read before the
/// person chooses to import.
pub fn import_kinds() -> [(Icon, &'static str, &'static str); 3] {
    [
        (
            Icon::BarChart,
            tr!("Layouts and drawings"),
            tr!("Your chart grids, with the markets, timeframes and drawings on them."),
        ),
        (
            Icon::List,
            tr!("Watchlists"),
            tr!("Your lists and their sections, matched to markets here."),
        ),
        (
            Icon::Code,
            tr!("Scripts"),
            tr!("The Pine scripts you wrote, saved to your script library."),
        ),
    ]
}

/// Said under the kinds: when the app looks into TradingView's data.
pub fn import_reads_on_choice() -> &'static str {
    tr!("DegenView reads TradingView’s data only when you choose to import.")
}
