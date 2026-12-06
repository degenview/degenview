//! Measured table layouts kept between frames. A statement does not change while the user scrolls,
//! so a table's columns and widths should be measured only when the statement, its column choices,
//! the views or the language change — not on every frame.

use crate::host::ibkr::IbkrSnapshot;
use crate::model::broker_views::ViewId;
use crate::model::statement::columns::{EffectiveColumns, SectionColumns};
use crate::ui::kit::table;
use degenview_broker_core::{Cell, Section};
use eframe::egui::Ui;
use std::collections::HashMap;

/// The measured layout of one built-in view.
#[derive(Clone, Debug, Default)]
pub(super) struct ViewTable {
    /// The section rows the view reads, in drawing order.
    pub rows: Vec<usize>,
    /// One width per column, in the view's column order.
    pub widths: Vec<f32>,
}

/// The measured layout of a raw section table.
#[derive(Clone, Debug)]
pub(super) struct RawTable {
    /// The choices the measurement was made for; a change makes it stale.
    pub choices: Option<SectionColumns>,
    /// The columns the table draws, in order.
    pub effective: EffectiveColumns,
    /// One width per effective column.
    pub widths: Vec<f32>,
}

#[derive(Default)]
pub(super) struct TableCache {
    key: Option<(u64, u64)>,
    raw: HashMap<String, RawTable>,
    views: HashMap<ViewId, ViewTable>,
}

impl TableCache {
    /// Clears every measurement when the statement, the column choices, the views or the language
    /// changed. The two numbers are the host's revision and the language's.
    fn refresh(&mut self, snapshot: &IbkrSnapshot) {
        let key = (snapshot.revision, crate::i18n::revision());
        if self.key != Some(key) {
            self.raw.clear();
            self.views.clear();
            self.key = Some(key);
        }
    }

    /// The measured raw table for `section`, computed once for these choices.
    pub(super) fn raw(
        &mut self,
        ui: &Ui,
        snapshot: &IbkrSnapshot,
        section: &Section,
        choices: Option<&SectionColumns>,
    ) -> &RawTable {
        self.refresh(snapshot);
        let stale = self
            .raw
            .get(&section.name)
            .is_none_or(|table| table.choices.as_ref() != choices);
        if stale {
            let effective = match choices {
                Some(choices) => choices.effective(section),
                None => SectionColumns::defaults(section).effective(section),
            };
            let widths = effective
                .columns
                .iter()
                .map(|column| {
                    table::texts_width(
                        ui,
                        80.0,
                        section
                            .rows
                            .iter()
                            .map(|row| row.get(column.source).map_or("", Cell::text)),
                    )
                })
                .collect();
            self.raw.insert(
                section.name.clone(),
                RawTable {
                    choices: choices.cloned(),
                    effective,
                    widths,
                },
            );
        }
        &self.raw[&section.name]
    }

    /// The measured table for one built-in view, computed once per statement and language.
    pub(super) fn view(
        &mut self,
        ui: &Ui,
        snapshot: &IbkrSnapshot,
        id: ViewId,
        compute: impl FnOnce(&Ui) -> ViewTable,
    ) -> &ViewTable {
        self.refresh(snapshot);
        if !self.views.contains_key(&id) {
            let table = compute(ui);
            self.views.insert(id, table);
        }
        &self.views[&id]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn a_measured_view_is_reused_until_the_statement_changes() {
        let ctx = egui::Context::default();
        let mut cache = TableCache::default();
        let snapshot = IbkrSnapshot {
            revision: 1,
            ..IbkrSnapshot::default()
        };
        let calls = std::cell::Cell::new(0);
        let frame = |snapshot: &IbkrSnapshot, cache: &mut TableCache| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let _ = cache.view(ui, snapshot, ViewId::Positions, |_| {
                    calls.set(calls.get() + 1);
                    ViewTable::default()
                });
            });
            output.textures_delta.clear();
        };
        frame(&snapshot, &mut cache);
        frame(&snapshot, &mut cache);
        assert_eq!(calls.get(), 1, "the second frame reuses the measurement");
        let newer = IbkrSnapshot {
            revision: 2,
            ..IbkrSnapshot::default()
        };
        frame(&newer, &mut cache);
        assert_eq!(calls.get(), 2, "a new statement measures again");
    }
}
