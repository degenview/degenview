//! A plot filter's editor: the popover a pill opens, with the condition, what it is compared with
//! and the numbers.

use super::ScreenerTab;
use crate::i18n::{tr, tr_c};
use crate::model::screener::text::figure;
use crate::model::screener::{Condition, FilterKind, Target};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, popover};
use crate::ui::theme;
use eframe::egui::{self, Id, Rect};
use std::collections::HashMap;

/// The filter being edited, where its pill is, and the numbers as typed (a half-typed number
/// is not yet a number).
pub(super) struct Editing {
    pub index: usize,
    anchor: Rect,
    typed: [String; 2],
}

/// What a condition is called, in TradingView's words.
pub(super) fn condition_label(condition: Condition) -> &'static str {
    match condition {
        Condition::Above => tr_c!("filter condition", "Above"),
        Condition::AboveOrEqual => tr!("Above or equal"),
        Condition::Below => tr_c!("filter condition", "Below"),
        Condition::BelowOrEqual => tr!("Below or equal"),
        Condition::AboveByPercent => tr!("Above %"),
        Condition::BelowByPercent => tr!("Below %"),
        Condition::Crosses => tr!("Crosses"),
        Condition::CrossesUp => tr!("Crosses up"),
        Condition::CrossesDown => tr!("Crosses down"),
        Condition::Between => tr!("Between"),
        Condition::Outside => tr!("Outside"),
        Condition::Equal => tr!("Equal"),
    }
}

/// What a target is called; a plot by the script's name for it.
pub(super) fn target_label(target: Target, plots: &HashMap<usize, String>) -> String {
    match target {
        Target::Value => tr!("Value").to_owned(),
        Target::Price => tr_c!("compared with", "Price").to_owned(),
        Target::High => tr_c!("compared with", "High").to_owned(),
        Target::Low => tr_c!("compared with", "Low").to_owned(),
        Target::Open => tr_c!("compared with", "Open").to_owned(),
        Target::Plot(site) => plots
            .get(&site)
            .cloned()
            .unwrap_or_else(|| tr!("Plot").to_owned()),
    }
}

fn typed(value: Option<f64>) -> String {
    value.map(figure).unwrap_or_default()
}

fn parse(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

impl ScreenerTab {
    pub(super) fn begin_editing(&mut self, index: usize, anchor: Rect) {
        let Some(filter) = self.host.spec().filters.get(index) else {
            return;
        };
        let FilterKind::Plot { values, .. } = &filter.kind else {
            return;
        };
        self.editing = Some(Editing {
            index,
            anchor,
            typed: [typed(values[0]), typed(values[1])],
        });
    }

    pub(super) fn show_filter_editor(&mut self, ctx: &egui::Context) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let mut filters = self.host.spec().filters.clone();
        let Some(FilterKind::Plot {
            site,
            mut condition,
            mut target,
            mut values,
        }) = filters.get(editing.index).map(|filter| filter.kind.clone())
        else {
            return;
        };
        let names = self.names();
        let before = (condition, target, values);
        let mut remove = false;
        let mut typed = editing.typed.clone();
        let id = Id::unique(("screener-filter", self.id, editing.index));
        let dismissed = popover::show(ctx, id, editing.anchor, 280.0, 14, true, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let plot = names.plots.get(&site).cloned().unwrap_or_default();
            ui.label(kit::text(
                &plot,
                kit::size::BODY,
                SEMIBOLD,
                theme::text_primary(),
            ));

            let conditions: Vec<String> = Condition::ALL
                .iter()
                .map(|condition| condition_label(*condition).to_owned())
                .collect();
            let current = Condition::ALL
                .iter()
                .position(|candidate| *candidate == condition)
                .unwrap_or(0);
            if let Some(picked) = kit::menu_picker_fitted(ui, 240.0, &conditions, current, true) {
                condition = Condition::ALL[picked];
            }

            if !condition.is_range() {
                let mut targets = vec![Target::Price, Target::High, Target::Low, Target::Open];
                if !condition.is_percent() {
                    targets.insert(0, Target::Value);
                }
                let mut others: Vec<usize> = names
                    .plots
                    .keys()
                    .copied()
                    .filter(|other| *other != site)
                    .collect();
                others.sort_unstable();
                targets.extend(others.into_iter().map(Target::Plot));
                if !targets.contains(&target) {
                    target = targets[0];
                }
                let labels: Vec<String> = targets
                    .iter()
                    .map(|target| target_label(*target, &names.plots))
                    .collect();
                let current = targets.iter().position(|t| *t == target).unwrap_or(0);
                if let Some(picked) = kit::menu_picker_fitted(ui, 240.0, &labels, current, true) {
                    target = targets[picked];
                }
            } else {
                target = Target::Value;
            }

            let needs_numbers =
                condition.is_range() || condition.is_percent() || target == Target::Value;
            if needs_numbers {
                let count = if condition.is_range() { 2 } else { 1 };
                for (index, text) in typed.iter_mut().enumerate().take(count) {
                    let hint = match (condition.is_range(), condition.is_percent(), index) {
                        (true, _, 0) => tr!("From"),
                        (true, _, _) => tr!("To"),
                        (_, true, _) => tr!("Percent"),
                        _ => tr!("Value"),
                    };
                    ui.horizontal(|ui| {
                        ui.label(kit::text(
                            hint,
                            kit::size::SUBHEADLINE,
                            REGULAR,
                            theme::text_secondary(),
                        ));
                        kit::input_frame(false).show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(text)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(110.0),
                            );
                        });
                    });
                    values[index] = parse(text);
                }
            }
            if !needs_numbers {
                values = [None, None];
            }
            ui.add_space(2.0);
            if crate::ui::kit::header_controls::action(
                ui,
                crate::ui::icons::Icon::Trash,
                tr!("Remove Filter"),
            ) {
                remove = true;
            }
        });

        if remove {
            filters.remove(editing.index);
            self.host.set_filters(filters);
            return;
        }
        if (condition, target, values) != before {
            filters[editing.index].kind = FilterKind::Plot {
                site,
                condition,
                target,
                values,
            };
            self.host.set_filters(filters);
        }
        if !dismissed {
            self.editing = Some(Editing { typed, ..editing });
        }
    }
}
