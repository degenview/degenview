//! A run's last two bars, as a table row.

use crate::model::screener::{Bar, Cell, Columns, Row, RowError, RowState};
use crate::pine::compiler::program::VisualOutput;
use degenview_market_core::Kline;

/// The row `output` leaves for the market `key`/`label`, computed over `bars`.
///
/// A plot that did not run on every bar has fewer values than the run has bars, so which value
/// belongs to the last bar is not known: its cell is empty. A run that stopped early (the script
/// failed on some bar) has none of the last bar either, and is an error whatever it computed
/// before.
pub fn row(
    key: &str,
    label: &str,
    output: &VisualOutput,
    failure: Option<&str>,
    bars: &[Kline],
    columns: &Columns,
) -> Row {
    if let Some(message) = failure {
        return Row::failed(key, label, RowError::Script(message.to_owned()));
    }
    let count = bars.len();
    if count == 0 {
        return Row::failed(key, label, RowError::NoCandles);
    }
    if output.bar_count != count {
        return Row::failed(key, label, RowError::Incomplete);
    }
    let mut row = Row::waiting(key, label);
    row.state = RowState::Ready;
    for plot in &output.plots {
        let (last, previous) = last_two(&plot.values, count, |value| *value);
        row.cells.insert(
            plot.id,
            Cell {
                last,
                previous,
                colour: plot.colors.get(count - 1).copied().flatten(),
            },
        );
    }
    for marker in &output.markers {
        let (last, previous) = last_two(&marker.values, count, |on| Some(f64::from(u8::from(*on))));
        row.cells.insert(
            marker.id,
            Cell {
                last,
                previous,
                colour: marker.colors.get(count - 1).copied().flatten(),
            },
        );
    }
    for arrow in &output.arrows {
        let (last, previous) = last_two(&arrow.values, count, |value| *value);
        let colour = |colours: &[Option<u32>]| colours.get(count - 1).copied().flatten();
        row.cells.insert(
            arrow.id,
            Cell {
                last,
                previous,
                colour: colour(&arrow.up_colors).or_else(|| colour(&arrow.down_colors)),
            },
        );
    }
    for alert in &columns.alerts {
        row.alerts.insert(alert.site, false);
    }
    for event in &output.alerts {
        if event.bar + 1 == count
            && let Some(fired) = row.alerts.get_mut(&event.site)
        {
            *fired = true;
        }
    }
    row.last_bar = bars.last().map(bar);
    row.previous_bar = count
        .checked_sub(2)
        .and_then(|index| bars.get(index))
        .map(bar);
    row
}

fn bar(kline: &Kline) -> Bar {
    Bar {
        open: kline.open,
        high: kline.high,
        low: kline.low,
        close: kline.close,
    }
}

/// The values of the last two of `count` bars, when the series has one per bar.
fn last_two<T>(
    values: &[T],
    count: usize,
    number: impl Fn(&T) -> Option<f64>,
) -> (Option<f64>, Option<f64>) {
    if values.len() != count {
        return (None, None);
    }
    let last = values.last().and_then(&number);
    let previous = count
        .checked_sub(2)
        .and_then(|index| values.get(index))
        .and_then(&number);
    (last, previous)
}
