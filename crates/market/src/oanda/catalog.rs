//! Oanda's instrument list: the account's instruments, and the search over them.

use super::Oanda;
use super::wire::instruments_path;
use crate::catalog::search::{self, ListedMarket, WIDE_HITS};
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::oanda::{OandaCredentials, QUOTED_MARKETS};
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

impl SymbolSearch for Oanda {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // Credentials first: with none saved, a cached list must not make search seem available.
        let login = self.login()?;
        search::find(query, || {
            let traded = self
                .catalog
                .get_for(&login.account_id, || self.download_instruments(&login))?;
            Ok(Arc::new(with_quoted_markets(&traded)))
        })
    }
}

/// The account's instruments and the markets Oanda quotes without listing them for it, the
/// account's own entry standing where both name one. Its `/instruments` is what the account may
/// trade, so a forex-only login would otherwise search among currency pairs alone; the candles
/// endpoint answers for the quoted markets whatever the account trades.
fn with_quoted_markets(traded: &[Instrument]) -> Vec<Instrument> {
    let mut all = traded.to_vec();
    all.extend(
        QUOTED_MARKETS
            .iter()
            .filter(|market| {
                !traded
                    .iter()
                    .any(|instrument| instrument.name == market.name)
            })
            .map(|market| Instrument {
                name: market.name.to_owned(),
                display_name: Some(market.display_name.to_owned()),
            }),
    );
    all
}

/// One instrument of the account from `/accounts/{id}/instruments`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instrument {
    name: String,
    /// How Oanda writes it for people: `Germany 30`, `Gold`, or just the pair (`EUR/USD`).
    #[serde(default)]
    display_name: Option<String>,
}

impl Instrument {
    /// The display name, unless it only repeats the id with other punctuation.
    fn described(&self) -> Option<&str> {
        let name = self.display_name.as_deref()?;
        (normalize(name) != normalize(&self.name)).then_some(name)
    }
}

impl ListedMarket for Instrument {
    const SOURCE: DataSource = DataSource::Oanda;
    /// Wide enough for the account's own list and every market it only quotes: the odd quotes must
    /// not cut the dollar markets off the end of a broad query.
    const HITS: usize = WIDE_HITS + QUOTED_MARKETS.len();
    const FOUND_BY_NAME: bool = true;

    fn id(&self) -> &str {
        &self.name
    }

    /// Oanda names a market `BASE_QUOTE`.
    fn sides(&self) -> Option<(&str, &str)> {
        self.name
            .split_once('_')
            .filter(|(base, quote)| !base.is_empty() && !quote.is_empty())
    }

    fn names(&self) -> (Option<&str>, Option<&str>) {
        (self.described(), None)
    }
}

impl Oanda {
    fn download_instruments(
        &self,
        login: &OandaCredentials,
    ) -> Result<Vec<Instrument>, ProviderError> {
        let body = self.api.get_account(
            login,
            &instruments_path(&login.account_id),
            Retry::Transient,
        )?;
        parse_instruments(&body)
    }
}

fn parse_instruments(body: &str) -> Result<Vec<Instrument>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Oanda, error))?;
    Ok(value
        .get("instruments")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|instrument| {
            Some(Instrument {
                name: instrument.get("name")?.as_str()?.to_owned(),
                display_name: instrument
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oanda::tests::{practice_login, venue};
    use crate::ports::fakes::Rig;
    use crate::venue::search::{Cut, Order};
    use std::sync::Arc;

    #[test]
    fn each_account_has_its_own_instrument_list_downloaded_once() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on(
            "/accounts/101-001/instruments",
            r#"{"instruments":[{"name":"EUR_USD","displayName":"EUR/USD"},{"name":"XAU_USD","displayName":"Gold"}]}"#,
        );
        let oanda = venue(&rig);
        let found = oanda.search_tickers("xau").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "XAU_USD");
        assert_eq!(found[0].names.base.as_deref(), Some("Gold"));
        oanda.search_tickers("eur").expect("hits");
        assert_eq!(
            rig.http
                .sent()
                .iter()
                .map(|sent| sent.url.as_str())
                .collect::<Vec<_>>(),
            ["https://api-fxpractice.oanda.com/v3/accounts/101-001/instruments"]
        );
    }

    #[test]
    fn an_instrument_is_found_however_it_is_separated() {
        let instruments = vec![
            Instrument {
                name: "EUR_USD".into(),
                display_name: None,
            },
            Instrument {
                name: "XAU_USD".into(),
                display_name: None,
            },
            Instrument {
                name: "SPX500_USD".into(),
                display_name: None,
            },
        ];
        let instruments = Arc::new(instruments);
        let ask = |query: &str| {
            search::find(query, || Ok(Arc::clone(&instruments)))
                .unwrap()
                .hits
        };
        for query in ["eurusd", "EUR/USD", "eur_usd", "EUR USD"] {
            let found = ask(query);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Oanda);
            assert_eq!(found[0].symbol, "EUR_USD");
            assert_eq!(found[0].base.as_deref(), Some("EUR"));
            assert_eq!(found[0].quote.as_deref(), Some("USD"));
        }
        assert_eq!(ask("USD").len(), 3);
        assert_eq!(ask("XAU").len(), 1);
    }

    #[test]
    fn the_instrument_list_keeps_only_named_ones() {
        let body = r#"{"instruments":[
            {"name":"EUR_USD","type":"CURRENCY"},
            {"name":"XAU_USD","type":"METAL"},
            {"type":"CFD"}
        ],"lastTransactionID":"1"}"#;
        let instruments = parse_instruments(body).expect("instruments");
        assert_eq!(instruments.len(), 2);
        assert_eq!(instruments[0].name, "EUR_USD");
        assert!(parse_instruments("not json").is_err());
        assert!(parse_instruments("{}").expect("no instruments").is_empty());
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_with_the_dollar_first_and_room_for_every_quote() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on(
            "/accounts/101-001/instruments",
            r#"{"instruments":[{"name":"GBP_EUR"},{"name":"EUR_GBP"},{"name":"EUR_USD"}]}"#,
        );
        let oanda = venue(&rig);
        let found = oanda.search_tickers("eur").expect("hits");
        assert_eq!(found.order, Order::ranked("EUR"));
        assert_eq!(found.cut, Cut::First(WIDE_HITS + QUOTED_MARKETS.len()));
        // Beside the markets it quotes without listing them for the account (`*_EUR` index CFDs).
        let symbols: Vec<&str> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
        for account in ["GBP_EUR", "EUR_GBP", "EUR_USD"] {
            assert!(symbols.contains(&account), "{account}: {symbols:?}");
        }
    }

    #[test]
    fn a_market_the_account_cannot_trade_is_still_searchable() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on(
            "/accounts/101-001/instruments",
            r#"{"instruments":[{"name":"EUR_USD","displayName":"EUR/USD"}]}"#,
        );
        let oanda = venue(&rig);
        let gold = oanda.search_tickers("xauusd").expect("hits").hits;
        assert_eq!(gold.len(), 1);
        assert_eq!(gold[0].symbol, "XAU_USD");
        assert_eq!(gold[0].base.as_deref(), Some("XAU"));
        assert_eq!(gold[0].names.base.as_deref(), Some("Gold"));
        // Whatever the account lists still answers.
        assert_eq!(
            oanda.search_tickers("eurusd").expect("hits").hits[0].symbol,
            "EUR_USD"
        );
    }

    #[test]
    fn a_market_is_found_by_oandas_name_for_it() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on(
            "/accounts/101-001/instruments",
            r#"{"instruments":[{"name":"EUR_USD","displayName":"EUR/USD"}]}"#,
        );
        let oanda = venue(&rig);
        for (query, symbol) in [
            ("gold", "XAU_USD"),
            ("silver", "XAG_USD"),
            ("germany", "DE30_EUR"),
            ("wall street", "US30_USD"),
        ] {
            let found = oanda.search_tickers(query).expect("hits").hits;
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].symbol, symbol, "{query}");
        }
        assert!(oanda.search_tickers("old").expect("hits").hits.is_empty());
    }

    #[test]
    fn an_account_that_trades_a_quoted_market_lists_it_once() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on(
            "/accounts/101-001/instruments",
            r#"{"instruments":[{"name":"XAU_USD","displayName":"Gold"}]}"#,
        );
        let oanda = venue(&rig);
        let gold = oanda.search_tickers("xauusd").expect("hits").hits;
        assert_eq!(gold.len(), 1);
        assert_eq!(gold[0].symbol, "XAU_USD");
    }
}
