//! What a marker of economic releases says: each release's time, name and figures, oldest first,
//! as TradingView lists them.

use crate::i18n::tr;
use crate::model::chart::events::EventRef;
use crate::model::chart::moment_format::{self, MomentFormat};
use crate::model::timezone::effective_offset_secs;
use crate::ui::chart::time_tag;
use crate::ui::{kit, theme};
use degenview_calendar::{EconomicEvent, Importance, week};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use eframe::egui::{self, Align, Layout, Ui};

/// How wide the popover is.
pub const WIDTH: f32 = 248.0;
/// Its inner margin.
pub const PADDING: i8 = 12;
/// The most the list grows before it scrolls.
const HEIGHT: f32 = 300.0;

/// What the releases of a marker are read from.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub releases: &'a [EconomicEvent],
    /// The moment the chart stands at: a replay has no figure for what came out later.
    pub now_ms: i64,
}

/// What the popover asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// The calendar, at this day.
    SeeAll(i64),
}

pub fn body(ui: &mut Ui, known: Known, events: &[EventRef]) -> Option<Action> {
    ui.label(kit::text(
        tr!("Economic events"),
        kit::size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(8.0);
    egui::ScrollArea::vertical()
        .max_height(HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let releases = events
                .iter()
                .filter_map(|event| known.releases.get(event.index));
            for (at, release) in releases.enumerate() {
                if at > 0 {
                    ui.add_space(8.0);
                    kit::divider(ui);
                    ui.add_space(8.0);
                }
                entry(ui, known, release);
            }
        });
    let first = events
        .iter()
        .find_map(|event| known.releases.get(event.index))?;
    ui.add_space(10.0);
    let width = ui.available_width();
    kit::neutral_button(
        ui,
        tr!("See all economic events"),
        false,
        true,
        false,
        width,
    )
    .clicked()
    .then_some(Action::SeeAll(week::day_of(first, effective_offset_secs)))
}

/// When a release comes out: the moment, or its date alone where no time is known. It is no bar,
/// so no market's holidays move that date.
fn when(release: &EconomicEvent, format: MomentFormat) -> String {
    // A day is written without a time of day, and the plain grid keeps the date as it is.
    let timeframe = if release.exact_time {
        Timeframe::MINUTE_1
    } else {
        Timeframe::DAY_1
    };
    time_tag::text(release.at_ms, Some(timeframe), Grid::Utc, format)
}

fn entry(ui: &mut Ui, known: Known, release: &EconomicEvent) {
    ui.horizontal(|ui| {
        ui.label(kit::text(
            when(release, moment_format::active()),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            super::importance_bars(ui, Importance::High);
        });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        super::flag(ui, &release.country);
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(kit::text(
                release.name.as_str(),
                kit::size::CALLOUT,
                kit::SEMIBOLD,
                theme::text_primary(),
            ))
            .wrap(),
        );
    });
    super::figures(ui, release, known.now_ms);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_with_only_a_date_keeps_it_on_a_holiday() {
        // UTC midnight of Monday 7 September 2026, Labor Day: no US stock trades, and the
        // release is still that day's.
        let release = EconomicEvent {
            at_ms: 1_788_739_200_000,
            country: "us".into(),
            name: "Labor Day".into(),
            actual: None,
            forecast: None,
            prior: None,
            unit: Default::default(),
            digits: 0,
            exact_time: false,
            importance: Default::default(),
            sector: None,
        };
        assert_eq!(when(&release, MomentFormat::DEFAULT), "Mon 07 Sep '26");
    }
}
