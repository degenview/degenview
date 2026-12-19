//! What a marker of economic releases says: each release's time, name and figures, oldest first,
//! as TradingView lists them.

use crate::i18n::tr;
use crate::model::calendar::EconomicEvent;
use crate::model::chart::events::EventRef;
use crate::model::chart::moment_format;
use crate::service::image::icon;
use crate::ui::chart::time_tag;
use crate::ui::{kit, theme};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::emblem::Mark;
use eframe::egui::{self, Align, Layout, Rect, Sense, Ui, Vec2, pos2};

/// How wide the popover is.
pub const WIDTH: f32 = 248.0;
/// Its inner margin.
pub const PADDING: i8 = 12;
/// The most the list grows before it scrolls.
const HEIGHT: f32 = 300.0;
const FLAG: f32 = 14.0;

/// What the releases of a marker are read from.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub releases: &'a [EconomicEvent],
    /// The economies the chart marks, whose flags it flies.
    pub countries: &'a [&'static str],
    /// The moment the chart stands at: a replay has no figure for what came out later.
    pub now_ms: i64,
    pub grid: Grid,
}

pub fn body(ui: &mut Ui, known: Known, events: &[EventRef]) {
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
}

fn entry(ui: &mut Ui, known: Known, release: &EconomicEvent) {
    ui.horizontal(|ui| {
        // A day or longer is written without a time of day: what a release of unknown time gets.
        let timeframe = if release.exact_time {
            Timeframe::MINUTE_1
        } else {
            Timeframe::DAY_1
        };
        let moment = time_tag::text(
            release.at_ms,
            Some(timeframe),
            known.grid,
            moment_format::active(),
        );
        ui.label(kit::text(
            moment,
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), importance);
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        flag(ui, known.countries, &release.country);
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
    let actual = release.actual.filter(|_| release.at_ms <= known.now_ms);
    // A speech or a meeting has no figures to list.
    if actual.is_none() && release.forecast.is_none() && release.prior.is_none() {
        return;
    }
    ui.add_space(4.0);
    ui.columns(3, |columns| {
        let figures = [
            (tr!("Actual"), actual),
            (tr!("Forecast"), release.forecast),
            (tr!("Prior"), release.prior),
        ];
        for (column, (label, value)) in columns.iter_mut().zip(figures) {
            column.spacing_mut().item_spacing.y = 2.0;
            column.label(kit::text(
                label,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            column.label(kit::text(
                release.figure(value),
                kit::size::CALLOUT,
                kit::MEDIUM,
                theme::text_primary(),
            ));
        }
    });
}

/// Three rising bars: every release listed is of the highest importance.
fn importance(ui: &mut Ui) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(11.0, 10.0), Sense::hover());
    for (at, height) in [4.0, 7.0, 10.0].into_iter().enumerate() {
        let left = rect.left() + at as f32 * 4.0;
        let bar = Rect::from_min_max(
            pos2(left, rect.bottom() - height),
            pos2(left + 3.0, rect.bottom()),
        );
        ui.painter().rect_filled(bar, 1.0, theme::event_release());
    }
    response.on_hover_text(tr!("High importance"));
}

fn flag(ui: &mut Ui, countries: &[&'static str], country: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(FLAG), Sense::hover());
    let Some(country) = countries.iter().find(|known| **known == country) else {
        return;
    };
    if let Some(url) = icon::flag_url(Mark::Country(country)) {
        egui::Image::new(url)
            .fit_to_exact_size(rect.size())
            .show_loading_spinner(false)
            .paint_at(ui, rect);
    }
}
