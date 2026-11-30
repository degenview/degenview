//! Views over the fundamentals service's data.

pub mod event_popover;
mod figures;
pub mod financials;
pub mod labels;
#[cfg(test)]
mod locale_tests;
pub mod message;
#[cfg(test)]
pub(crate) mod sample;
pub mod summary;

use crate::i18n::datetime;
use crate::ui::kit::{self, size};
use crate::ui::theme;
use degenview_fundamentals::Day;
use eframe::egui::{self, Sense, Ui};

/// A calendar date as written in the interface language.
fn date(day: Day) -> String {
    let (year, month, day) = day.ymd();
    datetime::date(i64::from(year), i64::from(month), i64::from(day))
}

/// The width a table column of dates needs: dates are longer in some languages.
fn dates_width(ui: &Ui) -> f32 {
    // The widest a date gets: a long month name and two-digit day.
    let widest: Vec<String> = (1..=12)
        .filter_map(|month| format!("2028-{month:02}-28").parse().ok())
        .map(date)
        .collect();
    kit::table::texts_width(ui, 0.0, widest.iter().map(String::as_str))
}

/// A gray, underlined link that opens `url`.
fn link(ui: &mut Ui, label: &str, url: &str) {
    let response = ui
        .add(
            egui::Label::new(
                kit::text(label, size::CALLOUT, kit::REGULAR, theme::text_secondary()).underline(),
            )
            .sense(Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url);
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}
