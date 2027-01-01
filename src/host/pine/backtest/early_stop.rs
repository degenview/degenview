//! Ending a backtest run early once it cannot be worth finishing: its equity, marked to market at
//! each bar's close, fell by more than a given fraction from its running peak (which starts at the
//! initial capital), or to zero. The bars after the one that stopped it are never run, which is
//! what makes a wide parameter search cheaper.

use degenview_pine::runtime::session::{HistoryStop, Session};

/// Whether `fraction` is a drawdown a run may be stopped at: above 0 and at most 1.
pub fn valid_fraction(fraction: f64) -> bool {
    fraction.is_finite() && fraction > 0.0 && fraction <= 1.0
}

/// Whether a run whose equity peaked at `peak` stops at `equity`.
fn stops_at(peak: f64, equity: f64, fraction: f64) -> bool {
    equity <= 0.0 || (peak > 0.0 && (peak - equity) / peak > fraction)
}

/// The check a session asks after each bar of the replay: it ends the run once the equity the bar
/// recorded fell by more than `fraction` from the peak, or to zero.
pub fn drawdown_stop(initial_capital: f64, fraction: f64) -> HistoryStop {
    let mut peak = initial_capital;
    Box::new(move |session: &Session| {
        let Some(equity) = session.working.broker.last_equity() else {
            return false;
        };
        if !equity.is_finite() {
            return false;
        }
        peak = peak.max(equity);
        stops_at(peak, equity, fraction)
    })
}

#[cfg(test)]
#[path = "early_stop_tests.rs"]
mod tests;
