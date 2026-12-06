//! What the Setup Assistant says about each step: its name, what it is for, what it costs, why it
//! is asked and what it gives. The wording of the key forms themselves stays with Settings, whose
//! pieces the steps draw; this is the part around them.

use crate::i18n::tr;
use crate::model::setup::{Occasion, StepKey};
use crate::ui::icons::Icon;
use crate::ui::settings::api_keys::KeyPage;
use crate::ui::settings::window::SettingsSection;
use degenview_market_core::DataSource;

/// The Settings page a step is the setup of; the import has none.
pub fn section(step: StepKey) -> Option<SettingsSection> {
    match step {
        StepKey::Alpaca => Some(SettingsSection::Alpaca),
        StepKey::Oanda => Some(SettingsSection::Oanda),
        StepKey::Tiingo => Some(SettingsSection::Tiingo),
        StepKey::CoinMarketCap => Some(SettingsSection::CoinMarketCap),
        StepKey::SecEdgar => Some(SettingsSection::SecEdgar),
        StepKey::Ai => Some(SettingsSection::Ai),
        StepKey::Sync => Some(SettingsSection::Sync),
        StepKey::TradingView => None,
    }
}

/// The key form a step draws, for the steps that are one.
pub fn key_page(step: StepKey) -> Option<KeyPage> {
    match step {
        StepKey::Alpaca => Some(KeyPage::Alpaca),
        StepKey::Oanda => Some(KeyPage::Oanda),
        StepKey::Tiingo => Some(KeyPage::Tiingo),
        StepKey::CoinMarketCap => Some(KeyPage::CoinMarketCap),
        _ => None,
    }
}

/// The logo a step's row shows in place of an icon: the providers that have one.
pub fn logo(step: StepKey) -> Option<DataSource> {
    match step {
        StepKey::Alpaca => Some(DataSource::Alpaca),
        StepKey::Oanda => Some(DataSource::Oanda),
        StepKey::Tiingo => Some(DataSource::Tiingo),
        StepKey::CoinMarketCap => Some(DataSource::CoinMarketCap),
        _ => None,
    }
}

pub fn icon(step: StepKey) -> Icon {
    section(step).map_or(Icon::Download, SettingsSection::icon)
}

pub fn title(step: StepKey) -> &'static str {
    match step {
        StepKey::TradingView => tr!("Import from TradingView"),
        _ => section(step).map_or("", SettingsSection::title),
    }
}

/// One line on what the step is for.
pub fn subtitle(step: StepKey) -> &'static str {
    match step {
        StepKey::Alpaca => tr!("US stocks and ETFs"),
        StepKey::Oanda => tr!("Forex, metals and index CFDs"),
        StepKey::Tiingo => tr!("Forex history kept on this computer"),
        StepKey::CoinMarketCap => tr!("Market sentiment charts"),
        StepKey::SecEdgar => tr!("Earnings dates and filings"),
        StepKey::Ai => tr!("Edit Pine scripts by describing the change"),
        StepKey::Sync => tr!("The same setup on every Mac"),
        StepKey::TradingView => tr!("Bring layouts, drawings, watchlists and scripts over"),
    }
}

/// What it costs, as short chips. The first one is also what the list on the welcome page says.
pub fn chips(step: StepKey) -> Vec<&'static str> {
    match step {
        StepKey::Alpaca => vec![tr!("Free account")],
        StepKey::Oanda => vec![tr!("Free practice account")],
        StepKey::Tiingo => vec![tr!("Free plan")],
        StepKey::CoinMarketCap => vec![tr!("Free Basic plan"), tr!("Optional")],
        StepKey::SecEdgar => vec![tr!("Free, no account")],
        StepKey::Ai => vec![tr!("Paid usage"), tr!("Free with a local server")],
        StepKey::Sync => vec![tr!("Free with your Apple Account")],
        StepKey::TradingView => vec![tr!("Preview first")],
    }
}

/// Why the key, account or permission is asked for.
pub fn why(step: StepKey) -> &'static str {
    match step {
        StepKey::Alpaca => tr!(
            "US stock data comes from Alpaca, which asks every app for an API key. A free account is enough. Without one, stock charts use Yahoo Finance."
        ),
        StepKey::Oanda => {
            tr!("Oanda's markets need an account ID and an access token. A practice account works.")
        }
        StepKey::Tiingo => tr!(
            "Tiingo's free plan covers forex pairs, metals and index CFDs. DegenView keeps the history it downloads on this computer, so it stays within the plan's limits."
        ),
        StepKey::CoinMarketCap => tr!(
            "Sentiment charts such as Fear and Greed and Altcoin Season come from CoinMarketCap. They work without a key; a free one raises the request limits."
        ),
        StepKey::SecEdgar => tr!(
            "The SEC asks automated requests to say who to write to. Your email goes to sec.gov and nowhere else."
        ),
        StepKey::Ai => tr!(
            "Pine Studio's assistant uses a model you choose, with your own key. OpenAI and Anthropic bill your usage; a local OpenAI-compatible server is free."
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
        StepKey::Oanda => vec![
            tr!("Forex pairs, metals and index CFDs from Oanda"),
            tr!("Works with a free practice account"),
        ],
        StepKey::Tiingo => vec![
            tr!("Forex pairs, metals and index CFDs, live and with history"),
            tr!("History kept on this computer, within the free plan's limits"),
        ],
        StepKey::CoinMarketCap => vec![
            tr!("Fear and Greed and Altcoin Season charts"),
            tr!("Higher request limits with a free Basic plan key"),
        ],
        StepKey::SecEdgar => vec![
            tr!("Earnings dates for US stocks, marked on the chart"),
            tr!("Company filings in the Financials window"),
        ],
        StepKey::Ai => vec![
            tr!("Describe a change and the assistant edits your Pine script"),
            tr!("OpenAI, Anthropic or a server of your own"),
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
