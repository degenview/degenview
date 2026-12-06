//! How wide each bar's slot is, for the chart type whose time axis follows volume.
//!
//! Slot coordinates stay one per bar (bar `i` fills `[i, i + 1)`); what changes is how much of the
//! plot a slot takes. [`BarWidths::units_at`] turns a slot coordinate into *units*, one unit being
//! the width of an ordinary slot (`plot width / (visible + reserved)`), and
//! [`BarWidths::slot_at`] turns it back. Space before the first bar and past the newest keeps the
//! ordinary width.

/// The newest bars whose mean volume every width is measured against.
pub const VOLUME_WINDOW: usize = 300;
/// The narrowest slot is `log2` of this: what a bar of 0.9 of the mean volume, or less, takes.
const NARROWEST: f64 = 1.8;

/// The widths TradingView's Volume candles give their slots (measured on its own chart,
/// `docs/chart-types.md`): `log2(max(1.8, 2 * volume / mean))` units, where `mean` is the average
/// volume of the newest [`VOLUME_WINDOW`] bars.
#[derive(Debug, PartialEq)]
pub struct BarWidths {
    /// `ends[i]` is the units before bar `i`; the last entry is the units of all bars.
    ends: Vec<f64>,
}

impl BarWidths {
    /// The widths of bars trading `volumes`; `None` when the newest bars traded nothing, which
    /// leaves nothing to measure against and the slots even.
    pub fn by_volume(volumes: impl ExactSizeIterator<Item = f64> + Clone) -> Option<Self> {
        let len = volumes.len();
        let traded = |volume: f64| {
            if volume.is_finite() {
                volume.max(0.0)
            } else {
                0.0
            }
        };
        let newest = volumes.clone().skip(len.saturating_sub(VOLUME_WINDOW));
        let mean = newest.map(traded).sum::<f64>() / len.clamp(1, VOLUME_WINDOW) as f64;
        if !(mean.is_finite() && mean > 0.0) {
            return None;
        }
        let mut ends = Vec::with_capacity(len + 1);
        let mut end = 0.0;
        ends.push(end);
        for volume in volumes {
            end += (2.0 * traded(volume) / mean).max(NARROWEST).log2();
            ends.push(end);
        }
        Some(Self { ends })
    }

    /// The narrowest a bar's slot can be, in units.
    pub fn narrowest() -> f64 {
        NARROWEST.log2()
    }

    fn bars(&self) -> usize {
        self.ends.len() - 1
    }

    /// The units from the first bar's left edge to the slot coordinate `slot`.
    pub fn units_at(&self, slot: f64) -> f64 {
        let bars = self.bars();
        let total = self.ends[bars];
        if !slot.is_finite() || slot <= 0.0 {
            slot
        } else if slot >= bars as f64 {
            total + (slot - bars as f64)
        } else {
            let index = slot as usize;
            let width = self.ends[index + 1] - self.ends[index];
            self.ends[index] + (slot - index as f64) * width
        }
    }

    /// The slot coordinate `units` from the first bar's left edge: the inverse of
    /// [`Self::units_at`].
    pub fn slot_at(&self, units: f64) -> f64 {
        let bars = self.bars();
        let total = self.ends[bars];
        if !units.is_finite() || units <= 0.0 {
            units
        } else if units >= total {
            bars as f64 + (units - total)
        } else {
            // The bar holding `units`: the last one starting at or before it.
            let index = self.ends.partition_point(|end| *end <= units) - 1;
            let width = self.ends[index + 1] - self.ends[index];
            index as f64 + (units - self.ends[index]) / width
        }
    }
}

/// [`BarWidths::units_at`] of widths that may be even, where units and slots are one.
pub fn units_at(widths: Option<&BarWidths>, slot: f64) -> f64 {
    widths.map_or(slot, |widths| widths.units_at(slot))
}

/// The inverse of [`units_at`].
pub fn slot_at(widths: Option<&BarWidths>, units: f64) -> f64 {
    widths.map_or(units, |widths| widths.slot_at(units))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Volumes and the slot widths TradingView gave them (BINANCE:BTCUSDT 1h, a bar spacing of
    /// 20, so 20 px a unit), against a mean of 1908.32.
    const TRADINGVIEW: [(f64, f64); 6] = [
        (14160.4, 77.832),
        (10417.7, 68.975),
        (5451.3, 50.288),
        (4184.6, 42.657),
        (3318.1, 35.963),
        (2355.4, 26.074),
    ];

    fn width(widths: &BarWidths, index: usize) -> f64 {
        widths.units_at(index as f64 + 1.0) - widths.units_at(index as f64)
    }

    #[test]
    fn slots_are_as_wide_as_tradingviews() {
        // 300 bars whose mean is TradingView's, the measured ones first.
        let measured: f64 = TRADINGVIEW.iter().map(|(volume, _)| volume).sum();
        let rest = (1908.32 * 300.0 - measured) / 294.0;
        let mut volumes: Vec<f64> = TRADINGVIEW
            .iter()
            .map(|(volume, _)| *volume)
            .chain(std::iter::repeat_n(rest, 294))
            .collect();
        // One quiet bar, the next taking what it gave up so the mean stays.
        volumes[101] += rest - 406.9;
        volumes[100] = 406.9;
        let widths = BarWidths::by_volume(volumes.iter().copied()).expect("volume");
        for (index, (volume, px)) in TRADINGVIEW.iter().enumerate() {
            let ours = width(&widths, index) * 20.0;
            assert!((ours - px).abs() < 0.01, "{volume}: {ours} != {px}");
        }
        // A quiet bar takes the narrowest slot: 0.848 of an ordinary one.
        assert!((width(&widths, 100) - 0.848).abs() < 1e-3);
    }

    #[test]
    fn only_the_newest_bars_set_the_mean() {
        let old = std::iter::repeat_n(1_000_000.0, 50);
        let volumes: Vec<f64> = old
            .chain(std::iter::repeat_n(10.0, VOLUME_WINDOW))
            .collect();
        let widths = BarWidths::by_volume(volumes.iter().copied()).expect("volume");
        // Twice the mean of the newest 300 is two units wide.
        assert!((width(&widths, 60) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn units_and_slots_are_inverses_before_among_and_past_the_bars() {
        let volumes = [5.0, 80.0, 1.0, 0.0, f64::NAN, 40.0];
        let widths = BarWidths::by_volume(volumes.iter().copied()).expect("volume");
        for step in -40..120 {
            let slot = f64::from(step) / 8.0;
            let there = widths.units_at(slot);
            assert!((widths.slot_at(there) - slot).abs() < 1e-9, "{slot}");
            assert!(widths.units_at(slot + 0.1) > there, "{slot}: not rising");
        }
        // Empty space keeps the ordinary width.
        assert_eq!(width(&widths, 20), 1.0);
        assert_eq!(widths.units_at(-3.0), -3.0);
    }

    #[test]
    fn bars_that_traded_nothing_keep_even_slots() {
        assert_eq!(BarWidths::by_volume([0.0, 0.0].into_iter()), None);
        assert_eq!(BarWidths::by_volume(std::iter::empty::<f64>()), None);
    }
}
