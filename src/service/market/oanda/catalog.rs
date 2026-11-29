//! Oanda's instrument list: the account's instruments, and the search over them.

use super::Oanda;
use super::wire::instruments_path;
use crate::model::DataSource;
use crate::model::market::oanda::OandaCredentials;
use crate::model::market::search_text::normalize;
use crate::service::market::catalog::search::{self, ListedMarket, WIDE_HITS};
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::Retry;
use crate::service::market::venue::search::{Found, SymbolSearch};
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Oanda {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // Credentials first: with none saved, a cached list must not make search seem available.
        let login = self.login()?;
        search::find(query, || {
            self.catalog
                .get_for(&login.account_id, || self.download_instruments(&login))
        })
    }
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
    const HITS: usize = WIDE_HITS;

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
    use crate::service::market::oanda::tests::{practice_login, venue};
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::venue::search::{Cut, Order, shown};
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
    fn its_hits_are_ranked_with_the_dollar_first_and_cut_to_thirty() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on(
            "/accounts/101-001/instruments",
            r#"{"instruments":[{"name":"GBP_EUR"},{"name":"EUR_GBP"},{"name":"EUR_USD"}]}"#,
        );
        let oanda = venue(&rig);
        let found = oanda.search_tickers("eur").expect("hits");
        assert_eq!(found.order, Order::ranked("EUR"));
        assert_eq!(found.cut, Cut::First(WIDE_HITS));
        assert_eq!(shown(&oanda, "eur"), ["EUR_USD", "EUR_GBP", "GBP_EUR"]);
    }
}
