//! The instruments Tiingo quotes, and the search over them. Tiingo publishes no list (its `top`
//! endpoint wants the tickers named), so this is the list its forex socket quoted when every
//! ticker was asked for (2026-11-30): currency pairs, metals, index and oil CFDs.

use super::Tiingo;
use crate::catalog::search::{self, ListedMarket, WIDE_HITS};
use crate::error::ProviderError;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use std::sync::{Arc, LazyLock};

/// Every instrument, as Tiingo writes it, with a name where its ticker is not a currency pair.
const INSTRUMENTS: &[(&str, Option<&str>)] = &[
    ("audcad", None),
    ("audchf", None),
    ("audcnh", None),
    ("audhkd", None),
    ("audjpy", None),
    ("audmxn", None),
    ("audnok", None),
    ("audnzd", None),
    ("audtry", None),
    ("audusd", None),
    ("audzar", None),
    ("cadchf", None),
    ("cadcnh", None),
    ("cadhkd", None),
    ("cadjpy", None),
    ("cadmxn", None),
    ("cadnok", None),
    ("cadsek", None),
    ("cadtry", None),
    ("cadusd", None),
    ("cadzar", None),
    ("chfcnh", None),
    ("chfdkk", None),
    ("chfhkd", None),
    ("chfjpy", None),
    ("chfmxn", None),
    ("chfnok", None),
    ("chfsek", None),
    ("chftry", None),
    ("chfusd", None),
    ("chfzar", None),
    ("cn50usd", Some("China A50")),
    ("cnhjpy", None),
    ("copperusd", Some("Copper")),
    ("de40eur", Some("Germany 40")),
    ("dkkjpy", None),
    ("dkksek", None),
    ("euraud", None),
    ("eurcad", None),
    ("eurchf", None),
    ("eurcnh", None),
    ("eurczk", None),
    ("eurgbp", None),
    ("eurhkd", None),
    ("eurhuf", None),
    ("eurjpy", None),
    ("eurmxn", None),
    ("eurnok", None),
    ("eurnzd", None),
    ("eurpln", None),
    ("eursek", None),
    ("eursgd", None),
    ("eurtry", None),
    ("eurusd", None),
    ("eurzar", None),
    ("gbpaud", None),
    ("gbpcad", None),
    ("gbpchf", None),
    ("gbpcnh", None),
    ("gbphkd", None),
    ("gbphuf", None),
    ("gbpjpy", None),
    ("gbpmxn", None),
    ("gbpnok", None),
    ("gbpnzd", None),
    ("gbppln", None),
    ("gbpsek", None),
    ("gbptry", None),
    ("gbpusd", None),
    ("gbpzar", None),
    ("hk50hkd", Some("Hong Kong 50")),
    ("hkdmxn", None),
    ("hkdsek", None),
    ("hkdtry", None),
    ("jpn225jpy", Some("Japan 225")),
    ("jpyusd", None),
    ("mxnjpy", None),
    ("mxnusd", None),
    ("nokdkk", None),
    ("nokjpy", None),
    ("noksek", None),
    ("noktry", None),
    ("nzdcad", None),
    ("nzdchf", None),
    ("nzdcnh", None),
    ("nzdhkd", None),
    ("nzdjpy", None),
    ("nzdmxn", None),
    ("nzdpln", None),
    ("nzdsek", None),
    ("nzdsgd", None),
    ("nzdtry", None),
    ("nzdusd", None),
    ("plnjpy", None),
    ("sekjpy", None),
    ("sekmxn", None),
    ("sektry", None),
    ("sgdhkd", None),
    ("sgdjpy", None),
    ("sgdmxn", None),
    ("uk100gbp", Some("UK 100")),
    ("ukoilusd", Some("Brent Crude Oil")),
    ("us100usd", Some("US Tech 100")),
    ("us2000usd", Some("US Small Cap 2000")),
    ("us30usd", Some("US Wall Street 30")),
    ("us500usd", Some("US 500")),
    ("usdcad", None),
    ("usdchf", None),
    ("usdcnh", None),
    ("usdczk", None),
    ("usdhkd", None),
    ("usdhuf", None),
    ("usdjpy", None),
    ("usdmxn", None),
    ("usdnok", None),
    ("usdpln", None),
    ("usdsek", None),
    ("usdsgd", None),
    ("usdzar", None),
    ("usoilusd", Some("WTI Crude Oil")),
    ("xagusd", Some("Silver")),
    ("xauusd", Some("Gold")),
    ("xpdusd", Some("Palladium")),
    ("xptusd", Some("Platinum")),
];

/// One instrument of the list.
pub(super) struct Instrument {
    id: &'static str,
    name: Option<&'static str>,
}

static LIST: LazyLock<Arc<Vec<Instrument>>> = LazyLock::new(|| {
    Arc::new(
        INSTRUMENTS
            .iter()
            .map(|&(id, name)| Instrument { id, name })
            .collect(),
    )
});

impl ListedMarket for Instrument {
    const SOURCE: DataSource = DataSource::Tiingo;
    const HITS: usize = WIDE_HITS;
    const FOUND_BY_NAME: bool = true;

    fn id(&self) -> &str {
        self.id
    }

    fn sides(&self) -> Option<(&str, &str)> {
        let split = self.id.len().checked_sub(3)?;
        Some((self.id.get(..split)?, self.id.get(split..)?))
    }

    fn written(&self, text: &str) -> String {
        DataSource::Tiingo.display_symbol(text)
    }

    fn names(&self) -> (Option<&str>, Option<&str>) {
        (self.name, None)
    }
}

impl SymbolSearch for Tiingo {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // Without a token nothing found could be charted, so the search says what is missing.
        self.token()?;
        search::find(query, || Ok(LIST.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_market_is_found_by_the_lists_name_for_it() {
        let found = |query: &str| {
            let hits = search::find(query, || Ok(LIST.clone())).unwrap().hits;
            hits.into_iter().map(|hit| hit.symbol).collect::<Vec<_>>()
        };
        assert_eq!(found("gold"), ["XAUUSD"]);
        assert_eq!(found("silver"), ["XAGUSD"]);
        assert_eq!(found("wall street"), ["US30USD"]);
        assert!(found("old").is_empty());
    }

    #[test]
    fn a_hit_writes_a_pair_in_capitals_and_carries_the_id_as_filed() {
        let found = search::find("eurusd", || Ok(LIST.clone())).unwrap();
        let hit = &found.hits[0];
        assert_eq!(
            (hit.symbol.as_str(), hit.full_symbol.as_str()),
            ("EURUSD", "eurusd")
        );
        assert_eq!(hit.pair_label(), "EUR/USD");
    }

    #[test]
    fn every_instrument_is_listed_once_in_order() {
        let ids: Vec<&str> = INSTRUMENTS.iter().map(|(id, _)| *id).collect();
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        for core in super::super::history::CORE_PAIRS {
            assert!(ids.contains(&core), "{core}");
        }
    }
}
