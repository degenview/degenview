//! This tab's economic calendar panel: opened at a release from its marker's popover, listing the
//! week from the shared calendar with the filters the store keeps.

use super::ChartWorkspace;
use crate::clock::now_ms;
use crate::ui;
use crate::ui::calendar::panel::{self, Action, PanelState};
use eframe::egui;

impl ChartWorkspace {
    /// Opens the panel where a marker's popover asked for it.
    pub(super) fn take_calendar_requests(&mut self) {
        let asked = self
            .charts
            .iter_mut()
            .filter_map(|chart| chart.chart.take_calendar_request())
            .last();
        if let Some(day) = asked {
            self.calendar_panel = Some(PanelState::at(day));
        }
    }

    pub(super) fn show_calendar_panel(&mut self, ui: &mut egui::Ui) {
        let (Some(host), Some(state)) = (&self.calendar, &mut self.calendar_panel) else {
            return;
        };
        let now_ms = self.replay.end_ms().unwrap_or_else(now_ms);
        let filters = self
            .store
            .lock()
            .map(|store| store.calendar_filters())
            .unwrap_or_default();
        let action = egui::Panel::right(egui::Id::unique(("economic_calendar", self.id)))
            .resizable(true)
            .default_size(340.0)
            .min_size(300.0)
            .max_size(560.0)
            .frame(
                egui::Frame::new()
                    .fill(ui::theme::chrome())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| {
                let monday = state.monday;
                let week = host.week(ui.ctx(), monday);
                let countries = host.countries(ui.ctx());
                let input = panel::Input {
                    releases: &week.events,
                    answered: week.answered,
                    failed: week.error.is_some(),
                    countries: &countries,
                    filters: &filters,
                    now_ms,
                    monday,
                    tab: self.id,
                };
                panel::show(ui, state, &input)
            })
            .inner;
        match action {
            Some(Action::Close) => self.calendar_panel = None,
            Some(Action::SetFilters(filters)) => {
                if let Ok(store) = self.store.lock() {
                    let _ = store.set_calendar_filters(&filters);
                }
            }
            None => {}
        }
    }
}
