//! The price steps exchanges publish for their markets, filled in as markets are loaded, so that
//! [`DataSource::min_tick`](DataSource::min_tick) answers without a request.

use crate::lock::{read, write};
use crate::market::source::DataSource;
use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

/// Steps by source and symbol key: `None` for a market its exchange's list has no step for.
type Steps = HashMap<(DataSource, String), Option<f64>>;

static PUBLISHED: LazyLock<RwLock<Steps>> = LazyLock::new(Default::default);

/// Sets the step of the market `symbol` names on `source`.
pub fn publish(source: DataSource, symbol: &str, step: f64) {
    write(&PUBLISHED).insert((source, source.id_key(symbol)), Some(step));
}

/// Notes that the exchange's list has no step for `symbol`. One published before stands.
pub fn note_unlisted(source: DataSource, symbol: &str) {
    write(&PUBLISHED)
        .entry((source, source.id_key(symbol)))
        .or_insert(None);
}

/// Whether the exchange was asked and has no step for `symbol`, rather than not asked yet.
pub fn is_unlisted(source: DataSource, symbol: &str) -> bool {
    read(&PUBLISHED).get(&(source, source.id_key(symbol))) == Some(&None)
}

/// The step published for `symbol`.
pub fn find(source: DataSource, symbol: &str) -> Option<f64> {
    read(&PUBLISHED)
        .get(&(source, source.id_key(symbol)))
        .copied()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_published_step_is_the_markets_min_tick_and_no_other_markets() {
        let source = DataSource::Bybit;
        assert_eq!(source.min_tick("STEPTESTUSD.P"), None);
        publish(source, "STEPTESTUSD.P", 0.5);
        assert_eq!(source.min_tick("STEPTESTUSD.P"), Some(0.5));
        assert_eq!(source.price_step("STEPTESTUSD.P", 100.0), Some(0.5));
        assert_eq!(source.min_tick("STEPTESTUSD"), None);
        assert_eq!(DataSource::Binance.min_tick("STEPTESTUSD.P"), None);
    }

    #[test]
    fn a_market_without_a_step_is_told_from_one_not_asked_for() {
        let (source, symbol) = (DataSource::Bybit, "UNLISTEDTESTUSD");
        assert!(!is_unlisted(source, symbol));
        note_unlisted(source, symbol);
        assert!(is_unlisted(source, symbol));
        assert_eq!(find(source, symbol), None);
        // Listed since; a list that lacks it again takes nothing back.
        publish(source, symbol, 0.5);
        note_unlisted(source, symbol);
        assert!(!is_unlisted(source, symbol));
        assert_eq!(find(source, symbol), Some(0.5));
    }
}
