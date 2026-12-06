//! The width table of the bars a Volume Candles chart draws.
//!
//! Layout, input, painting and whatever reads the view between frames all measure the same bars,
//! so the table is built once and shared. It is kept with the volumes it was built from, which is
//! all it depends on: asking again with other bars builds it again, so it is never stale.

use std::sync::{Arc, Mutex, PoisonError};

use crate::model::chart::viewport::BarWidths;
use degenview_market_core::Kline;

#[derive(Default)]
pub(super) struct WidthCache(Mutex<Option<Weighed>>);

struct Weighed {
    volumes: Vec<f64>,
    widths: Option<Arc<BarWidths>>,
}

impl WidthCache {
    pub fn of(&self, bars: &[Kline]) -> Option<Arc<BarWidths>> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(weighed) = held.as_ref().filter(|weighed| weighed.is_of(bars)) {
            return weighed.widths.clone();
        }
        let volumes: Vec<f64> = bars.iter().map(|bar| bar.volume).collect();
        let widths = BarWidths::by_volume(volumes.iter().copied()).map(Arc::new);
        *held = Some(Weighed {
            volumes,
            widths: widths.clone(),
        });
        widths
    }
}

impl Weighed {
    fn is_of(&self, bars: &[Kline]) -> bool {
        self.volumes.len() == bars.len()
            && self
                .volumes
                .iter()
                .zip(bars)
                .all(|(volume, bar)| volume.to_bits() == bar.volume.to_bits())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(volumes: &[f64]) -> Vec<Kline> {
        volumes
            .iter()
            .enumerate()
            .map(|(index, volume)| Kline {
                open_time: index as i64,
                close_time: index as i64,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: *volume,
            })
            .collect()
    }

    #[test]
    fn the_table_is_shared_until_a_volume_changes() {
        let cache = WidthCache::default();
        let mut series = bars(&[10.0, 40.0, 10.0]);
        let first = cache.of(&series).expect("volume");
        assert!(Arc::ptr_eq(&first, &cache.of(&series).expect("volume")));
        // The forming bar trades more: the same count of bars, another table.
        series[2].volume = 90.0;
        let after = cache.of(&series).expect("volume");
        assert!(!Arc::ptr_eq(&first, &after));
        assert_ne!(*first, *after);
        series.push(series[2].clone());
        assert!(!Arc::ptr_eq(&after, &cache.of(&series).expect("volume")));
    }
}
