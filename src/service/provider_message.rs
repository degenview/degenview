//! What a person reads when a market provider failed: the chart's error slot, the symbol picker,
//! the watchlist, Settings and MCP. `degenview_market` reports a kind of failure and who failed;
//! the words are written here, in the language in use, so the venues stay free of the interface.

use crate::i18n::tr;
use crate::model::labels;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::ports::http;
use degenview_market_core::{DataSource, Listing};
use std::time::Duration;

/// Who failed, as a message names it: the service that answered in the venue's place, or the
/// venue (`Binance perp` for its perpetuals).
pub fn provider(error: &ProviderError) -> String {
    error
        .via
        .map_or_else(|| labels::listing(error.venue), str::to_owned)
}

/// What a failed request says for itself, after "Network error:".
fn transport_detail(error: &http::Error) -> String {
    match error {
        http::Error::Status(code) => format!("HTTP {code}"),
        http::Error::BodyTooLarge(limit) => {
            tr!("response exceeds {limit} bytes", limit = limit).to_owned()
        }
        http::Error::Network(detail) => detail.clone(),
    }
}

/// The failure as the chart, the symbol picker, Settings and MCP word it.
pub fn message(error: &ProviderError) -> String {
    worded(error, super::rate_wait::pause_left)
}

/// [`message`], with how much is left of the pause a provider's host asked this address for.
fn worded(error: &ProviderError, pause_left: impl Fn(Listing) -> Option<Duration>) -> String {
    let provider = provider(error);
    match &error.kind {
        ErrorKind::RateLimited => match pause_left(error.venue) {
            Some(left) => tr!(
                "{provider} is limiting requests from this computer: wait {seconds} s before asking again",
                provider = provider,
                seconds = left.as_secs().max(1)
            ),
            None => tr!("Rate limited by the provider").to_owned(),
        },
        ErrorKind::Blocked => tr!(
            "{provider} refused the request (HTTP 403): it is not available in every country, and it refuses a client that asks too often",
            provider = provider
        ),
        ErrorKind::Unauthorized => match error.venue.source {
            DataSource::Alpaca => tr!("Alpaca refused your login. Check it in Settings").to_owned(),
            DataSource::Oanda => {
                tr!("Oanda refused your access token. Check it in Settings").to_owned()
            }
            DataSource::DxFeed => {
                tr!("dxFeed refused your token. Check it in Settings").to_owned()
            }
            _ => tr!(
                "{provider} refused your API key. Check it in Settings",
                provider = provider
            ),
        },
        ErrorKind::NotInPlan => match error.venue.source {
            DataSource::Alpaca => tr!("Your Alpaca plan does not include this data").to_owned(),
            DataSource::Ibkr => tr!(
                "Your Interactive Brokers market data subscriptions do not include this data"
            )
            .to_owned(),
            _ => tr!(
                "Your {provider} plan does not include this data",
                provider = provider
            ),
        },
        ErrorKind::MissingKey => match error.venue.source {
            DataSource::Alpaca => tr!("Connect Alpaca in Settings to use stock charts.").to_owned(),
            DataSource::DxFeed => {
                tr!("Add your dxFeed address and token in Settings").to_owned()
            }
            DataSource::Oanda => {
                tr!("Set up your Oanda account in Settings before using Oanda charts.").to_owned()
            }
            DataSource::Tiingo => {
                tr!("Set up your Tiingo API key in Settings before using Tiingo charts.").to_owned()
            }
            DataSource::TwelveData => {
                tr!("Set up your Twelve Data API key in Settings before using Twelve Data charts.")
                    .to_owned()
            }
            _ => tr!("Set up this provider's API key in Settings first.").to_owned(),
        },
        ErrorKind::UnknownSymbol => match error.venue.source {
            // A layout or watchlist from another computer names series that only that one has.
            DataSource::Custom => {
                tr!("No series of this name is set up on this computer").to_owned()
            }
            _ => tr!("{provider} does not list this market", provider = provider),
        },
        ErrorKind::Unsupported { timeframe } => {
            tr!(
                "{provider} has no {timeframe} history",
                provider = provider,
                timeframe = timeframe
            )
        }
        ErrorKind::NoTimeRange => tr!(
            "{provider} cannot serve a time range of candles",
            provider = provider
        ),
        ErrorKind::NoData => tr!(
            "{provider} has no price history for this market",
            provider = provider
        ),
        ErrorKind::NoOlderData => tr!(
            "{provider} has no older candles for this market",
            provider = provider
        ),
        ErrorKind::NotOnFeed { symbol, feed } => tr!(
            "No data is available for {symbol} on Alpaca's {feed} feed.",
            symbol = symbol,
            feed = feed
        ),
        ErrorKind::Transport(error) => {
            tr!("Network error: {error}", error = transport_detail(error))
        }
        ErrorKind::Malformed(_) => tr!(
            "{provider} sent an answer DegenView could not read",
            provider = provider
        ),
        ErrorKind::Refused(Some(refusal)) => match refusal.as_str() {
            "tonghuashun:missing_required_parameter" => tr!(
                "{provider} 缺少必填参数 (code 1001)",
                provider = provider
            ),
            "tonghuashun:invalid_parameter_format" => tr!(
                "{provider} 参数格式无效 (code 1002)",
                provider = provider
            ),
            "tonghuashun:parameter_out_of_range" => tr!(
                "{provider} 参数超出范围 (code 1003)",
                provider = provider
            ),
            "tonghuashun:parameter_conflict" => tr!(
                "{provider} 参数冲突 (code 1004)",
                provider = provider
            ),
            _ => tr!(
                "{provider} error: {message}",
                provider = provider,
                message = refusal
            ),
        },
        ErrorKind::Refused(None) => {
            tr!("{provider} refused the request", provider = provider)
        }
        ErrorKind::Unisolated => tr!(
            "{provider} refused the request, and the markets at fault could not be singled out",
            provider = provider
        ),
        ErrorKind::Interrupted => tr!("The request stopped before it answered").to_owned(),
        ErrorKind::NotListening => tr!(
            "Start Trader Workstation or IB Gateway and turn on its API to use Interactive Brokers charts"
        )
        .to_owned(),
        ErrorKind::SignedOut => tr!(
            "Trader Workstation or IB Gateway is not connected to Interactive Brokers: sign in there"
        )
        .to_owned(),
        ErrorKind::TerminalOff if error.venue.source == DataSource::DxFeed => {
            tr!("Turn on dxFeed in Settings to use its charts").to_owned()
        }
        ErrorKind::TerminalClosed if error.venue.source == DataSource::DxFeed => {
            tr!("dxFeed could not be reached").to_owned()
        }
        ErrorKind::TerminalOff => {
            tr!("Turn on MetaTrader 5 in Settings to chart its symbols").to_owned()
        }
        ErrorKind::TerminalClosed => {
            tr!("Open MetaTrader 5 and sign in to see its prices").to_owned()
        }
        ErrorKind::Downloading => {
            tr!("MetaTrader 5 is downloading this history. It shows in a moment").to_owned()
        }
        ErrorKind::Archive(detail) => tr!(
            "The price history saved on this computer could not be read or written: {error}",
            error = detail
        ),
    }
}

/// The failure as a watchlist row words it: a missing key says what it costs the quotes, where the
/// chart says what it costs the chart. Everything else is worded as [`message`] does.
pub fn quote_message(error: &ProviderError) -> String {
    match (&error.kind, error.venue.source) {
        (ErrorKind::MissingKey, DataSource::Alpaca) => {
            tr!("Connect Alpaca in Settings to see stock quotes").to_owned()
        }
        (ErrorKind::MissingKey, DataSource::Oanda) => {
            tr!("Add your Oanda credentials in Settings to see Oanda quotes").to_owned()
        }
        (ErrorKind::MissingKey, DataSource::Tiingo) => {
            tr!("Add your Tiingo API key in Settings to see Tiingo quotes").to_owned()
        }
        (ErrorKind::MissingKey, DataSource::TwelveData) => {
            tr!("Add your Twelve Data API key in Settings to see Twelve Data quotes").to_owned()
        }
        (ErrorKind::MissingKey, DataSource::DxFeed) => message(error),
        (ErrorKind::MissingKey, _) => {
            tr!("Add this provider's API key in Settings to see its quotes").to_owned()
        }
        _ => message(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::ports::http;
    use degenview_market_core::{DataSource, Timeframe};

    fn said(source: DataSource, kind: ErrorKind) -> String {
        message(&ProviderError::new(source, kind))
    }

    #[test]
    fn a_host_that_asked_this_address_to_wait_is_named_with_how_long() {
        let limited = ProviderError::new(Listing::BINANCE_PERPETUAL, ErrorKind::RateLimited);
        let asked = |seconds| {
            move |venue| {
                assert_eq!(venue, Listing::BINANCE_PERPETUAL);
                Some(Duration::from_millis(seconds))
            }
        };
        assert_eq!(
            worded(&limited, asked(90_400)),
            "Binance perp is limiting requests from this computer: wait 90 s before asking again"
        );
        assert!(worded(&limited, asked(300)).contains("wait 1 s"), "never 0");
        assert_eq!(worded(&limited, |_| None), "Rate limited by the provider");
    }

    #[test]
    fn a_kind_is_worded_with_the_venue_that_failed() {
        assert_eq!(
            said(DataSource::Bybit, ErrorKind::Blocked),
            "Bybit refused the request (HTTP 403): it is not available in every country, and it refuses a client that asks too often"
        );
        assert_eq!(
            said(DataSource::Gate, ErrorKind::UnknownSymbol),
            "Gate.io does not list this market"
        );
        assert_eq!(
            said(DataSource::Custom, ErrorKind::UnknownSymbol),
            "No series of this name is set up on this computer"
        );
        assert_eq!(
            said(
                DataSource::Polymarket,
                ErrorKind::Unsupported {
                    timeframe: Timeframe::MINUTE_1
                }
            ),
            "Polymarket has no 1m history"
        );
        assert_eq!(
            message(&ProviderError::refused(
                DataSource::Bybit,
                "Not supported symbols"
            )),
            "Bybit error: Not supported symbols"
        );
        assert_eq!(
            said(DataSource::Okx, ErrorKind::Refused(None)),
            "OKX refused the request"
        );
    }

    #[test]
    fn a_missing_a_refused_and_a_plan_refused_key_each_name_what_it_is() {
        assert_eq!(
            said(DataSource::Alpaca, ErrorKind::MissingKey),
            "Connect Alpaca in Settings to use stock charts."
        );
        assert_eq!(
            said(DataSource::Oanda, ErrorKind::MissingKey),
            "Set up your Oanda account in Settings before using Oanda charts."
        );
        assert_eq!(
            said(DataSource::CoinMarketCap, ErrorKind::MissingKey),
            "Set up this provider's API key in Settings first."
        );
        assert_eq!(
            said(DataSource::Alpaca, ErrorKind::Unauthorized),
            "Alpaca refused your login. Check it in Settings"
        );
        assert_eq!(
            said(DataSource::CoinMarketCap, ErrorKind::Unauthorized),
            "CoinMarketCap refused your API key. Check it in Settings"
        );
        assert_eq!(
            said(DataSource::Alpaca, ErrorKind::NotInPlan),
            "Your Alpaca plan does not include this data"
        );
        assert_eq!(
            said(DataSource::CoinMarketCap, ErrorKind::NotInPlan),
            "Your CoinMarketCap plan does not include this data"
        );
    }

    #[test]
    fn a_watchlist_says_what_a_missing_key_costs_its_quotes() {
        let missing = |source| quote_message(&ProviderError::new(source, ErrorKind::MissingKey));
        assert_eq!(
            missing(DataSource::Alpaca),
            "Connect Alpaca in Settings to see stock quotes"
        );
        assert_eq!(
            missing(DataSource::Oanda),
            "Add your Oanda credentials in Settings to see Oanda quotes"
        );
        assert_eq!(
            missing(DataSource::CoinMarketCap),
            "Add this provider's API key in Settings to see its quotes"
        );
        // Everything else is worded as the chart words it.
        let limited = ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited);
        assert_eq!(quote_message(&limited), message(&limited));
    }

    #[test]
    fn a_network_failure_is_a_transport_one_and_a_bad_answer_names_who_sent_it() {
        assert_eq!(
            said(
                DataSource::Binance,
                ErrorKind::Transport(http::Error::Status(500))
            ),
            "Network error: HTTP 500"
        );
        for (error, wording) in [
            (
                http::Error::BodyTooLarge(1_024),
                "Network error: response exceeds 1024 bytes",
            ),
            (
                http::Error::Network("timed out".to_owned()),
                "Network error: timed out",
            ),
        ] {
            assert_eq!(
                said(DataSource::Binance, ErrorKind::Transport(error)),
                wording
            );
        }
        let malformed = ProviderError::malformed(DataSource::Binance, "expected a candle array");
        assert_eq!(
            message(&malformed),
            "Binance sent an answer DegenView could not read"
        );
        assert_eq!(
            said(DataSource::Binance, ErrorKind::RateLimited),
            "Rate limited by the provider"
        );
    }

    #[test]
    fn a_perpetual_is_named_as_one() {
        let error = ProviderError::unsupported(
            degenview_market_core::Listing::BINANCE_PERPETUAL,
            Timeframe::MONTH_1,
        );
        assert!(message(&error).starts_with("Binance perp has no "));
    }

    #[test]
    fn a_service_that_answered_for_the_venue_is_the_one_named() {
        let error = ProviderError::new(DataSource::DexScreener, ErrorKind::UnknownSymbol)
            .through("GeckoTerminal");
        assert_eq!(message(&error), "GeckoTerminal does not list this market");
    }

    #[test]
    fn a_failure_is_worded_in_the_language_but_the_provider_s_own_words_are_not() {
        use crate::i18n::{Locale, with_locale};
        for error in [
            ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited),
            ProviderError::new(DataSource::Oanda, ErrorKind::MissingKey),
            ProviderError::new(DataSource::Gate, ErrorKind::Blocked),
            ProviderError::new(DataSource::Alpaca, ErrorKind::NotInPlan),
            ProviderError::malformed(DataSource::Binance, "expected a ticker list"),
            ProviderError::new(DataSource::Okx, ErrorKind::Refused(None)),
        ] {
            let english = message(&error);
            assert_ne!(with_locale(Locale::PSEUDO, || message(&error)), english);
        }
        let refused = ProviderError::refused(DataSource::Bybit, "HTTP 500 from the provider");
        assert!(
            with_locale(Locale::PSEUDO, || message(&refused))
                .contains("HTTP 500 from the provider")
        );
    }

    #[test]
    fn what_a_provider_has_nothing_for_is_said_for_its_market() {
        assert_eq!(
            said(DataSource::Kalshi, ErrorKind::NoData),
            "Kalshi has no price history for this market"
        );
        assert_eq!(
            said(DataSource::DexScreener, ErrorKind::NoOlderData),
            "DEXScreener has no older candles for this market"
        );
        assert_eq!(
            said(DataSource::CoinGecko, ErrorKind::NoTimeRange),
            "CoinGecko cannot serve a time range of candles"
        );
        assert_eq!(
            said(
                DataSource::Alpaca,
                ErrorKind::NotOnFeed {
                    symbol: "AAPL".into(),
                    feed: "IEX".into()
                }
            ),
            "No data is available for AAPL on Alpaca's IEX feed."
        );
        assert_eq!(
            said(DataSource::Binance, ErrorKind::Interrupted),
            "The request stopped before it answered"
        );
        assert_eq!(
            said(DataSource::Binance, ErrorKind::Unisolated),
            "Binance refused the request, and the markets at fault could not be singled out"
        );
    }
}
