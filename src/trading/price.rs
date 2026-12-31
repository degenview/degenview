//! The places a market's prices are counted in.

use degenview_brokers::Decimal;

/// How many places a price of this size needs to read well, whatever the market allows.
fn places_for(value: Decimal) -> u32 {
    let magnitude = value.abs();
    if magnitude >= Decimal::from(1_000) {
        2
    } else if magnitude >= Decimal::ONE {
        4
    } else if magnitude >= Decimal::new(1, 2) {
        6
    } else {
        8
    }
}

/// The places of a tick that only says a market has no coarser one (`PaperInstrument::chart`).
const UNCOUNTED_PLACES: u32 = 8;

/// The places a price is written at in a market counted in `increment`: the market's own, where it
/// says them (a currency pair's five), else no more than a price of this size needs.
pub fn places_of(increment: Decimal, value: Decimal) -> u32 {
    let own = increment.normalize().scale();
    if own < UNCOUNTED_PLACES {
        own
    } else {
        own.min(places_for(value))
    }
}

/// A price clicked on the chart, moved onto the market's tick: the nearest multiple of
/// `increment`. A market counted in powers of ten (1e-8) also drops the places a price of this
/// size does not need, so a click on a bitcoin chart reads `90,123.45`, not eight decimals.
pub fn snap_price(value: Decimal, increment: Decimal) -> Decimal {
    if increment <= Decimal::ZERO {
        return value;
    }
    let Some(snapped) = value
        .checked_div(increment)
        .and_then(|steps| steps.round().checked_mul(increment))
    else {
        return value;
    };
    let tick = increment.normalize();
    if tick.mantissa() == 1 {
        snapped.round_dp(places_of(tick, snapped))
    } else {
        snapped.normalize()
    }
}

/// Whether `increment` is a tick someone published, rather than the finest an account can count.
pub fn is_tick(increment: Decimal) -> bool {
    increment > Decimal::ZERO && increment.normalize().scale() < UNCOUNTED_PLACES
}
