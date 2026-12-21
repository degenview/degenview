//! One source looked into: what each series holds, where data is missing or was revised, what the
//! last reading refused and how the file begins.

use super::{DetailInput, State, words};
use crate::i18n::{tr, tr_n};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, size, time_text};
use crate::ui::settings::window::{card, row, section, status_message};
use crate::ui::theme;
use degenview_data_core::{Observation, Values};
use eframe::egui::{self, Vec2};

/// Observations listed, newest first.
pub const LISTED: usize = 50;

/// One source looked into; `back` names the list it was opened from.
pub(super) fn body(ui: &mut egui::Ui, state: &mut State, detail: &DetailInput, back: &str) {
    ui.spacing_mut().item_spacing.y = 8.0;
    if kit::push_button(ui, Some(Icon::ChevronLeft), back, true).clicked() {
        state.detail = None;
        return;
    }
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(kit::text(
            &detail.name,
            size::HEADLINE,
            SEMIBOLD,
            theme::text_primary(),
        ))
        .truncate(),
    );
    if detail.codes.len() > 1
        && let Some(view) = state.detail.as_mut()
    {
        let labels: Vec<String> = detail
            .codes
            .iter()
            .map(|code| format!("CUSTOM:{code}"))
            .collect();
        if let Some(picked) = kit::menu_picker(ui, 240.0, &labels, view.series, true) {
            view.series = picked;
        }
    }
    overview(ui, detail);
    for part in [pauses, observations, refused, refused_requests, start] {
        part(ui, detail);
    }
}

/// A titled part of the view, apart from what is above it.
fn titled(ui: &mut egui::Ui, title: &str, subtitle: Option<&str>, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(10.0);
    section(ui, title, subtitle, add);
}

fn value(ui: &mut egui::Ui, title: &str, text: &str) {
    row(ui, title, |ui| {
        ui.label(kit::text(
            text,
            size::SUBHEADLINE + 1.0,
            REGULAR,
            theme::text_secondary(),
        ));
    });
}

/// "2024-03-05 14:30:00", in UTC.
pub(super) fn moment(ms: i64) -> String {
    let text = crate::model::portfolio::csv::format_iso8601(ms);
    text.replacen('T', " ", 1)
        .split('.')
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn overview(ui: &mut egui::Ui, detail: &DetailInput) {
    card(ui, |ui| {
        // With several series the picker above names the one shown.
        if let [code] = detail.codes.as_slice() {
            value(ui, tr!("Symbol"), &format!("CUSTOM:{code}"));
        }
        value(ui, tr!("Observations"), &detail.count.to_string());
        if let Some((first, last)) = detail.covers {
            value(ui, tr!("First"), &format!("{} UTC", moment(first)));
            value(ui, tr!("Latest"), &format!("{} UTC", moment(last)));
        }
        if let Some(arrived) = detail.last_arrived_ms {
            value(
                ui,
                tr!("Last new data"),
                &time_text::relative_time(detail.now_ms, arrived),
            );
        }
        value(
            ui,
            tr!("Revised later"),
            &detail.inspection.revised.to_string(),
        );
        if let Some((count, last)) = detail.gaps {
            value(
                ui,
                tr!("Interruptions"),
                &tr!(
                    "{count}, the last {when}",
                    count = count,
                    when = time_text::relative_time(detail.now_ms, last)
                ),
            );
            note(
                ui,
                if detail.history {
                    tr!("What was missed is asked for from the history.")
                } else {
                    tr!("What was sent meanwhile is missing: no history address is set.")
                },
            );
        }
        if detail.count > detail.examined as u64 {
            note(
                ui,
                &tr!(
                    "Missing and revised data are counted in the newest {count} observations.",
                    count = detail.examined
                ),
            );
        }
    });
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn pauses(ui: &mut egui::Ui, detail: &DetailInput) {
    if detail.inspection.pause_count == 0 {
        return;
    }
    titled(
        ui,
        &tr!("Gaps ({count})", count = detail.inspection.pause_count),
        Some(tr!("Times in UTC, longest first.")),
        |ui| {
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                for pause in detail.inspection.pauses.iter().take(8) {
                    let span = format!("{} – {}", moment(pause.from_ms), moment(pause.to_ms));
                    match pause.missing {
                        Some(missing) => value(
                            ui,
                            &span,
                            &tr_n!(missing, "{count} candle missing", "{count} candles missing"),
                        ),
                        None => note(ui, &span),
                    }
                }
            });
        },
    );
}

fn figures(values: &Values) -> String {
    let figure = |value: Option<f64>| value.map_or_else(|| "—".to_owned(), |v| v.to_string());
    match values {
        Values::Bar {
            open,
            high,
            low,
            close,
            volume,
        } => format!("{open} / {high} / {low} / {close}  ({})", figure(*volume)),
        Values::Trade { price, size } => format!("{price}  ({})", figure(*size)),
        Values::Tick { price } => price.to_string(),
        Values::Quote { bid, ask, .. } => format!("{} / {}", figure(*bid), figure(*ask)),
        Values::Fields(fields) => fields
            .iter()
            .map(|(field, value)| format!("{field} {value}"))
            .collect::<Vec<_>>()
            .join("  "),
    }
}

/// One line of a table of observations: its time, its values, and when they became known if that
/// was later.
/// Observations a line each, scrolled sideways where they are wider than what holds them: long
/// numbers must not widen it.
pub(super) fn lines<'a>(
    ui: &mut egui::Ui,
    id: &str,
    observations: impl IntoIterator<Item = &'a Observation>,
) {
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        egui::Grid::new((id, "rows"))
            .spacing(Vec2::new(18.0, 4.0))
            .show(ui, |ui| {
                for observation in observations {
                    line(ui, observation);
                    ui.end_row();
                }
            });
    });
}

fn line(ui: &mut egui::Ui, observation: &Observation) {
    cell(ui, &moment(observation.event_ms), theme::text_secondary());
    cell(ui, &figures(&observation.values), theme::text_primary());
    let later = if observation.available_ms == observation.event_ms {
        String::new()
    } else {
        tr!("known {when}", when = moment(observation.available_ms))
    };
    cell(ui, &later, theme::text_tertiary());
}

fn cell(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.label(kit::text(text, size::SUBHEADLINE, REGULAR, color));
}

fn observations(ui: &mut egui::Ui, detail: &DetailInput) {
    titled(
        ui,
        tr!("Latest observations"),
        Some(tr!("Times in UTC, newest first.")),
        |ui| {
            card(ui, |ui| {
                if detail.latest.is_empty() {
                    note(ui, tr!("Nothing has been read yet."));
                    return;
                }
                lines(ui, "data-source-latest", &detail.latest);
            });
        },
    );
}

fn refused(ui: &mut egui::Ui, detail: &DetailInput) {
    if detail.refused.is_empty() && detail.unknown.is_empty() {
        return;
    }
    titled(ui, tr!("Last reading"), None, |ui| {
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            for (number, error) in detail.refused.iter().take(10) {
                status_message(
                    ui,
                    &tr!(
                        "Row {number}: {error}",
                        number = number,
                        error = words::row(error)
                    ),
                    true,
                );
            }
            if !detail.unknown.is_empty() {
                note(
                    ui,
                    &tr!(
                        "Skipped series the source does not have: {names}. Edit the source to add them.",
                        names = detail.unknown.join(", ")
                    ),
                );
            }
        });
    });
}

/// What was wrong with the requests a push source had refused: none of their data was stored.
fn refused_requests(ui: &mut egui::Ui, detail: &DetailInput) {
    if detail.refused_requests.is_empty() {
        return;
    }
    titled(ui, tr!("Refused requests"), None, |ui| {
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            for (at, said) in detail.refused_requests.iter().take(10) {
                status_message(ui, &format!("{} UTC · {said}", moment(*at)), true);
            }
        });
    });
}

fn start(ui: &mut egui::Ui, detail: &DetailInput) {
    if detail.start.is_empty() {
        return;
    }
    let title = if detail.web {
        tr!("Start of what arrived last")
    } else {
        tr!("Start of the file")
    };
    titled(ui, title, None, |ui| {
        card(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("data-source-raw")
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for text in &detail.start {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .monospace()
                                    .size(size::SUBHEADLINE)
                                    .color(theme::text_secondary()),
                            )
                            .extend(),
                        );
                    }
                });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_data_core::Values;

    #[test]
    fn long_numbers_do_not_widen_what_holds_them() {
        let long = 1_008.837_029_703_046_1;
        let values = Values::Bar {
            open: long,
            high: long,
            low: long,
            close: long,
            volume: Some(long),
        };
        let rows = [Observation::at(0, values)];
        let width = 240.0;
        let mut screen = crate::ui::render_tests::Screen::new(Vec2::new(600.0, 200.0));
        let mut taken = 0.0;
        for _ in 0..3 {
            screen.run(Vec::new(), |ui| {
                ui.vertical(|ui| {
                    ui.set_max_width(width);
                    lines(ui, "long", &rows);
                    taken = ui.min_rect().width();
                });
            });
        }
        assert!(taken <= width, "{taken}");
    }
}
