//! The tints behind the bars traded outside the regular session, TradingView's: orange before the
//! open, blue after the close, purple through the night. A chart of regular hours has none.

use super::*;
use degenview_market_core::market::quote::ExtendedSession;
use degenview_market_core::market::session;
use std::ops::Range;

/// How strong the tint is: TradingView's 92 % transparency.
const ALPHA: u8 = 20;

/// The stretches of bars of one extended session, by index.
fn runs(bars: &[Kline]) -> Vec<(Range<usize>, ExtendedSession)> {
    let mut runs: Vec<(Range<usize>, ExtendedSession)> = Vec::new();
    for (index, bar) in bars.iter().enumerate() {
        // A millisecond in: the bar that opens at 20:00 is the night's.
        let Some(session) = session::extended_session(bar.open_time + 1) else {
            continue;
        };
        match runs.last_mut() {
            Some((range, last)) if range.end == index && *last == session => range.end += 1,
            _ => runs.push((index..index + 1, session)),
        }
    }
    runs
}

impl ChartCard {
    /// Tints the columns of `shown` in each of `areas`, which share their time axis. `column`
    /// gives a bar's left and right edge.
    pub(super) fn paint_session_shade(
        &self,
        painter: &egui::Painter,
        areas: &[Rect],
        shown: &[Kline],
        column: &dyn Fn(usize) -> (f32, f32),
    ) {
        if self.session.is_regular() {
            return;
        }
        for (range, session) in runs(shown) {
            let (left, right) = (column(range.start).0, column(range.end - 1).1);
            let colour = theme::extended_session(session);
            let fill = Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), ALPHA);
            for area in areas {
                let tint = Rect::from_x_y_ranges(left..=right, area.y_range()).intersect(*area);
                if tint.is_positive() {
                    painter.rect_filled(tint, 0.0, fill);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::market::session::local_instant;

    /// Monday, 7 December 2026.
    const DAY: i64 = 20_794;

    fn bar(day: i64, hour: i64, minute: i64) -> Kline {
        let open_time = local_instant(day, (hour * 60 + minute) * 60_000);
        Kline {
            open_time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 0.0,
            close_time: open_time + 1,
        }
    }

    #[test]
    fn each_extended_session_is_one_stretch_and_the_regular_hours_none() {
        let bars = [
            bar(DAY - 3, 19, 0),
            bar(DAY - 1, 20, 0),
            bar(DAY, 3, 0),
            bar(DAY, 4, 0),
            bar(DAY, 9, 0),
            bar(DAY, 9, 30),
            bar(DAY, 15, 0),
            bar(DAY, 16, 0),
            bar(DAY, 19, 0),
            bar(DAY, 20, 0),
        ];
        assert_eq!(
            runs(&bars),
            [
                (0..1, ExtendedSession::Post),
                (1..3, ExtendedSession::Overnight),
                (3..5, ExtendedSession::Pre),
                (7..9, ExtendedSession::Post),
                (9..10, ExtendedSession::Overnight),
            ]
        );
    }
}
