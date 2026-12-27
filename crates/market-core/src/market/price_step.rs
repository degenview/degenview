//! The price steps exchanges publish for their markets, filled in as markets are loaded, so that
//! [`DataSource::min_tick`](DataSource::min_tick) answers without a request.

use crate::lock::{read, write};
use crate::market::source::DataSource;
use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

static PUBLISHED: LazyLock<RwLock<HashMap<(DataSource, String), f64>>> =
    LazyLock::new(Default::default);

/// Sets the step of the market `symbol` names on `source`.
pub fn publish(source: DataSource, symbol: &str, step: f64) {
    write(&PUBLISHED).insert((source, source.id_key(symbol)), step);
}

/// The step published for `symbol`.
pub fn find(source: DataSource, symbol: &str) -> Option<f64> {
    read(&PUBLISHED)
        .get(&(source, source.id_key(symbol)))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::market::price_rules::PriceStep;

    #[test]
    fn a_published_step_is_the_markets_min_tick_and_no_other_markets() {
        let source = DataSource::Bybit;
        assert_eq!(source.min_tick("STEPTESTUSD.P"), None);
        publish(source, "STEPTESTUSD.P", 0.5);
        assert_eq!(source.min_tick("STEPTESTUSD.P"), Some(0.5));
        assert_eq!(
            source.price_step("STEPTESTUSD.P", 0),
            Some(PriceStep::Even(0.5))
        );
        assert_eq!(source.min_tick("STEPTESTUSD"), None);
        assert_eq!(DataSource::Binance.min_tick("STEPTESTUSD.P"), None);
    }
}
