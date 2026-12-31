//! A card for each thing to be added: a layout as the grid it will open as, a watchlist, a script,
//! each with its notes.

use super::window;
use crate::i18n::tr;
use crate::model::tradingview::plan::{
    Fallback, LeftOut, PlannedGlobal, PlannedLayout, PlannedScript, PlannedWatchlist,
};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, ticker_icon};
use crate::ui::theme;
use crate::ui::tradingview::{Action, pictures, words};
use degenview_market_core::{InstrumentId, Timeframe};
use eframe::egui::{self, Align, Color32, Id, Layout, Sense, Stroke, Ui, Vec2, vec2};
use std::collections::HashSet;

const PICTURE: Vec2 = Vec2::new(68.0, 44.0);

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::quaternary(0.4))
        .stroke(Stroke::new(1.0, theme::separator().gamma_multiply(0.6)))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

/// The item's name, and what it holds at the trailing edge.
fn title_row(ui: &mut Ui, name: &str, facts: &str, dimmed: bool) {
    let color = if dimmed {
        theme::text_secondary()
    } else {
        theme::text_primary()
    };
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(kit::text(
                facts,
                kit::size::CAPTION + 0.5,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(kit::text(name, kit::size::HEADLINE, kit::SEMIBOLD, color))
                        .truncate(),
                );
            });
        });
    });
}

pub(super) fn layout(ui: &mut Ui, layout: &PlannedLayout, actions: &mut Vec<Action>) {
    card(ui, |ui| {
        let imported = !layout.charts.is_empty();
        let mut facts = vec![words::charts(layout.charts.len())];
        if imported {
            facts.push(words::drawings(layout.drawings));
            let intervals: Vec<String> = layout.intervals().iter().map(|t| t.label()).collect();
            facts.push(crate::i18n::join_list(&intervals));
        }
        title_row(ui, &layout.name, &facts.join(" \u{00B7} "), !imported);
        if imported {
            ui.add_space(12.0);
            window::show(ui, layout);
        }
        if let Some(fallback) = &layout.fallback
            && fallback.choices.len() > 1
        {
            ui.add_space(12.0);
            fallback_choice(ui, &layout.source_id, fallback, actions);
        }
        notes(ui, &layout.left_out);
    });
}

/// The drawings synced globally, which belong to no layout.
pub(super) fn global(ui: &mut Ui, planned: &PlannedGlobal) {
    card(ui, |ui| {
        title_row(
            ui,
            tr!("Drawings synced globally"),
            &words::drawings(planned.drawings.len()),
            planned.drawings.is_empty(),
        );
        notes(ui, &planned.left_out);
    });
}

/// The pick of what the charts open on whose own interval cannot be kept.
fn fallback_choice(ui: &mut Ui, layout: &str, fallback: &Fallback, actions: &mut Vec<Action>) {
    ui.add(
        egui::Label::new(kit::text(
            tr!("Charts whose interval can\u{2019}t be kept open on:"),
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.add_space(6.0);
    let labels: Vec<String> = fallback.choices.iter().map(|t| t.label()).collect();
    let options: Vec<(Timeframe, &str)> = fallback
        .choices
        .iter()
        .copied()
        .zip(labels.iter().map(String::as_str))
        .collect();
    let mut chosen = fallback.timeframe;
    kit::segmented(
        ui,
        Id::unique(("tradingview-fallback", layout)),
        &options,
        &mut chosen,
    );
    if chosen != fallback.timeframe {
        actions.push(Action::SetFallback(layout.to_owned(), chosen));
    }
}

/// What is not brought over, then what comes over changed, each under its heading, set apart from
/// the item itself.
fn notes(ui: &mut Ui, entries: &[LeftOut]) {
    if entries.is_empty() {
        return;
    }
    ui.add_space(12.0);
    egui::Frame::new()
        .fill(theme::chrome().gamma_multiply(0.6))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            let (changed, dropped): (Vec<_>, Vec<_>) =
                entries.iter().partition(|entry| entry.is_change());
            let mut spaced = false;
            for (heading, entries) in [
                (tr!("Not imported"), dropped),
                (tr!("Good to know"), changed),
            ] {
                if entries.is_empty() {
                    continue;
                }
                if spaced {
                    ui.add_space(6.0);
                }
                spaced = true;
                ui.label(kit::text(
                    heading,
                    kit::size::CAPTION + 0.5,
                    kit::MEDIUM,
                    theme::text_primary(),
                ));
                for entry in entries {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (icon, tint) = if entry.is_change() {
                            (Icon::InfoCircle, theme::text_secondary())
                        } else {
                            (Icon::TriangleFill, theme::REPLAY)
                        };
                        let (mark, _) = ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
                        icons::paint(
                            ui.painter(),
                            egui::Rect::from_center_size(mark.center(), Vec2::splat(11.0)),
                            icon,
                            tint,
                        );
                        ui.add(
                            egui::Label::new(kit::text(
                                words::left_out(entry),
                                kit::size::CAPTION + 0.5,
                                kit::REGULAR,
                                theme::text_secondary(),
                            ))
                            .wrap(),
                        );
                    });
                }
            }
        });
}

/// A picture beside a name over a line of detail.
fn pictured(
    ui: &mut Ui,
    name: &str,
    dimmed: bool,
    picture: impl FnOnce(&mut Ui, egui::Rect),
    detail: &str,
    aside: &str,
) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), PICTURE.y), Sense::hover());
    let frame = egui::Rect::from_min_size(row.min, PICTURE);
    let mut art = ui.new_child(egui::UiBuilder::new().max_rect(frame));
    picture(&mut art, frame);
    let left = frame.right() + 14.0;
    let name = kit::galley(
        ui,
        name,
        kit::size::HEADLINE,
        kit::SEMIBOLD,
        if dimmed {
            theme::text_secondary()
        } else {
            theme::text_primary()
        },
        row.right() - left,
    );
    ui.painter().galley(
        egui::pos2(left, row.center().y - 1.0 - name.size().y),
        name,
        Color32::PLACEHOLDER,
    );
    let detail = kit::galley(
        ui,
        detail,
        kit::size::CAPTION + 0.5,
        kit::REGULAR,
        theme::text_secondary(),
        row.right() - left,
    );
    let end = left + detail.size().x;
    let below = row.center().y + 4.0;
    ui.painter()
        .galley(egui::pos2(left, below), detail, Color32::PLACEHOLDER);
    if !aside.is_empty() {
        let aside = kit::galley(
            ui,
            aside,
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_tertiary(),
            (row.right() - end - 12.0).max(24.0),
        );
        ui.painter()
            .galley(egui::pos2(end + 12.0, below), aside, Color32::PLACEHOLDER);
    }
}

pub(super) fn watchlist(ui: &mut Ui, planned: &PlannedWatchlist) {
    let instruments: Vec<&InstrumentId> = planned
        .list
        .instruments()
        .map(|entry| &entry.instrument)
        .collect();
    let mut seen = HashSet::new();
    let marks: Vec<&InstrumentId> = instruments
        .iter()
        .copied()
        .filter(|id| seen.insert(id.source.base_asset(&id.symbol).to_string()))
        .collect();
    let names: Vec<&str> = instruments
        .iter()
        .take(8)
        .map(|id| id.symbol.as_str())
        .collect();
    card(ui, |ui| {
        pictured(
            ui,
            &planned.list.name,
            planned.markets == 0,
            |ui, rect| {
                pictures::logos(ui, rect, marks.len(), |ui, at, index| {
                    let mark = marks[index];
                    ticker_icon(ui, at, &mark.symbol, &mark.symbol, mark.source);
                });
            },
            &words::markets(planned.markets),
            &names.join(", "),
        );
        notes(ui, &planned.left_out);
    });
}

pub(super) fn script(ui: &mut Ui, planned: &PlannedScript) {
    card(ui, |ui| {
        pictured(
            ui,
            &planned.name,
            false,
            |ui, rect| pictures::source(ui, rect, &planned.source),
            &words::lines(planned.source.lines().count()),
            "",
        );
    });
}
