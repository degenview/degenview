//! The filter strip under the bar: one pill for each filter, the plus that adds one, the menu of
//! what to do with them all, and at the right what the results are doing.

use super::ScreenerTab;
use super::filters::{condition_label, target_label};
use crate::host::screener::ScriptView;
use crate::i18n::{tr, tr_n};
use crate::model::screener::text::figure;
use crate::model::screener::{Filter, FilterKind, Target};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, header_controls};
use crate::ui::theme;
use eframe::egui::{
    self, Align, Color32, CursorIcon, Layout, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
    pos2, vec2,
};
use std::collections::HashMap;

pub const HEIGHT: f32 = 32.0;
const PILL_HEIGHT: f32 = 22.0;

/// The names a script gave its plots and alert conditions, by call site.
pub(super) struct Names {
    pub plots: HashMap<usize, String>,
    pub alerts: HashMap<usize, String>,
}

impl ScreenerTab {
    pub(super) fn names(&self) -> Names {
        match self.host.script() {
            ScriptView::Ready(loaded) => Names {
                plots: loaded
                    .columns
                    .plots
                    .iter()
                    .map(|column| (column.site, column.name()))
                    .collect(),
                alerts: loaded
                    .columns
                    .alerts
                    .iter()
                    .map(|alert| (alert.site, alert.name()))
                    .collect(),
            },
            _ => Names {
                plots: HashMap::new(),
                alerts: HashMap::new(),
            },
        }
    }

    pub(super) fn show_strip(&mut self, ui: &mut Ui) {
        let bar = ui.max_rect();
        ui.painter().rect_filled(bar, 0.0, theme::chrome());
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0, theme::separator()),
        );
        if !matches!(self.host.script(), ScriptView::Ready(_)) {
            return;
        }
        let names = self.names();
        let mut filters = self.host.spec().filters.clone();
        let mut changed = false;
        let mut open: Option<(usize, Rect)> = None;

        let inner = bar.shrink2(vec2(12.0, 0.0));
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (index, filter) in filters.iter_mut().enumerate() {
                    let label = pill_label(filter, &names);
                    let lit = filter.is_active();
                    let (clicked, rect) = pill(ui, &label, lit);
                    match filter.kind {
                        FilterKind::Alert { ref mut on, .. } if clicked => {
                            *on = !*on;
                            changed = true;
                        }
                        FilterKind::Plot { .. } if clicked => open = Some((index, rect)),
                        _ => {}
                    }
                }
                changed |= self.add_button(ui, &mut filters, &mut open);
                changed |= self.more_button(ui, &mut filters);
            },
        );
        if changed {
            if self
                .editing
                .as_ref()
                .is_some_and(|editing| editing.index >= filters.len())
            {
                self.editing = None;
            }
            self.host.set_filters(filters);
        }
        if let Some((index, anchor)) = open {
            self.begin_editing(index, anchor);
        }

        let status = self.status(ui.ctx());
        if !status.is_empty() {
            let galley = kit::galley(
                ui,
                &status,
                kit::size::CAPTION,
                REGULAR,
                theme::text_secondary(),
                (inner.width() / 2.0).max(120.0),
            );
            ui.painter().galley(
                pos2(
                    inner.right() - galley.size().x,
                    inner.center().y - galley.size().y / 2.0,
                ),
                galley,
                Color32::PLACEHOLDER,
            );
        }
    }

    /// What the results are doing, in a few words.
    fn status(&self, ctx: &egui::Context) -> String {
        if self.host.is_scanning() {
            let (done, total) = self.host.progress();
            return tr!("Scanning {done} of {total}", done = done, total = total);
        }
        if let Some(notice) = self.notice(ctx) {
            return notice.to_owned();
        }
        if self.host.is_stale() {
            return tr!("Out of date: scan again").to_owned();
        }
        let failed = self
            .host
            .rows()
            .iter()
            .filter(|row| matches!(row.state, crate::model::screener::RowState::Failed(_)))
            .count();
        if failed > 0 {
            return tr_n!(
                failed,
                "{count} market could not be read",
                "{count} markets could not be read"
            );
        }
        String::new()
    }

    fn add_button(
        &mut self,
        ui: &mut Ui,
        filters: &mut Vec<Filter>,
        open: &mut Option<(usize, Rect)>,
    ) -> bool {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(PILL_HEIGHT), Sense::click());
        paint_icon_button(ui, rect, &response, Icon::Plus);
        let response = response.on_hover_text(tr!("Add a filter"));
        let ScriptView::Ready(loaded) = self.host.script() else {
            return false;
        };
        let plots: Vec<(usize, String)> = loaded
            .columns
            .shown(&self.host.spec().columns)
            .into_iter()
            .map(|column| (column.site, column.name()))
            .collect();
        let alerts: Vec<(usize, String)> = loaded
            .columns
            .alerts
            .iter()
            .map(|alert| (alert.site, alert.name()))
            .collect();
        let mut labels: Vec<&str> = plots.iter().map(|(_, name)| name.as_str()).collect();
        labels.extend(alerts.iter().map(|(_, name)| name.as_str()));
        let mut changed = false;
        kit::fitted_menu(
            ui,
            &response,
            egui::RectAlign::BOTTOM_START,
            &labels,
            |ui| {
                for (site, name) in &plots {
                    if header_controls::action(ui, Icon::ChartLine, name) {
                        filters.push(Filter::plot(*site));
                        *open = Some((filters.len() - 1, rect));
                        changed = true;
                    }
                }
                if !plots.is_empty() && !alerts.is_empty() {
                    header_controls::separator(ui);
                }
                for (site, name) in &alerts {
                    let present = filters.iter().any(|filter| {
                    matches!(filter.kind, FilterKind::Alert { site: s, .. } if s == *site)
                });
                    if header_controls::action(ui, Icon::Bell, name) && !present {
                        filters.push(Filter::alert(*site));
                        changed = true;
                    }
                }
            },
        );
        changed
    }

    fn more_button(&mut self, ui: &mut Ui, filters: &mut Vec<Filter>) -> bool {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(PILL_HEIGHT), Sense::click());
        paint_icon_button(ui, rect, &response, Icon::Ellipsis);
        let response = response.on_hover_text(tr!("Filter options"));
        let reset = tr!("Reset All Filters");
        let inactive = tr!("Remove Inactive Filters");
        let all = tr!("Remove All Filters");
        let starting = self.host.starting_filters();
        let mut changed = false;
        kit::fitted_menu(
            ui,
            &response,
            egui::RectAlign::BOTTOM_START,
            &[reset, inactive, all],
            |ui| {
                if header_controls::action(ui, Icon::Restart, reset) {
                    *filters = starting.clone();
                    changed = true;
                }
                if header_controls::action(ui, Icon::Minus, inactive) {
                    filters.retain(Filter::is_active);
                    changed = true;
                }
                if header_controls::action(ui, Icon::Trash, all) {
                    filters.clear();
                    changed = true;
                }
            },
        );
        changed
    }
}

fn paint_icon_button(ui: &Ui, rect: Rect, response: &egui::Response, icon: Icon) {
    let response = response.clone().on_hover_cursor(CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, theme::ink(14));
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
        icon,
        theme::text_secondary(),
    );
}

/// A filter as a pill: flat, lit text while it asks something.
fn pill(ui: &mut Ui, label: &str, lit: bool) -> (bool, Rect) {
    let colour = if lit {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let galley = kit::galley(ui, label, kit::size::CAPTION + 1.0, SEMIBOLD, colour, 280.0);
    let size = vec2(galley.size().x + 18.0, PILL_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let fill = if response.hovered() {
        theme::quaternary(0.9)
    } else {
        theme::quaternary(0.5)
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    ui.painter().rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, theme::separator().gamma_multiply(0.6)),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(rect.left() + 9.0, rect.center().y - galley.size().y / 2.0),
        galley,
        Color32::PLACEHOLDER,
    );
    (response.clicked(), rect)
}

/// The words on a filter's pill.
fn pill_label(filter: &Filter, names: &Names) -> String {
    match &filter.kind {
        FilterKind::Alert { site, .. } => names
            .alerts
            .get(site)
            .cloned()
            .unwrap_or_else(|| tr!("Alert").to_owned()),
        FilterKind::Plot {
            site,
            condition,
            target,
            values,
        } => {
            let plot = names
                .plots
                .get(site)
                .cloned()
                .unwrap_or_else(|| tr!("Plot").to_owned());
            let condition_text = condition_label(*condition);
            let number = |index: usize| values[index].map_or_else(|| "…".to_owned(), figure);
            let tail = if condition.is_range() {
                tr!("{from} and {to}", from = number(0), to = number(1))
            } else if condition.is_percent() {
                tr!(
                    "{percent}% of {target}",
                    percent = number(0),
                    target = target_label(*target, &names.plots)
                )
            } else if *target == Target::Value {
                number(0)
            } else {
                target_label(*target, &names.plots)
            };
            tr!(
                "{plot} {condition} {value}",
                plot = plot,
                condition = condition_text,
                value = tail
            )
        }
    }
}
