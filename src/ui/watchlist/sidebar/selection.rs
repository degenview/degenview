//! The highlighted row: which market it is, and whether the keys act on it.

use crate::model::watchlist::layout::Row;
use crate::model::watchlist::{EntryId, Watchlist, WatchlistInstrument};
use degenview_market_core::InstrumentId;
use eframe::egui::{self, Rect};

#[derive(Default)]
pub(super) struct Selection {
    entry: Option<EntryId>,
    /// Whether Enter and Delete act on the row. Only the person's own pick arms it: a row lit
    /// because the focused chart shows that market is not theirs to remove, or the key that
    /// deletes a drawing would also drop the symbol from its list. A press outside the sidebar
    /// takes it back.
    keys_armed: bool,
    /// The focused chart's market and the list the highlight last followed it in.
    followed: Option<(Option<String>, EntryId)>,
}

impl Selection {
    pub(super) fn entry(&self) -> Option<EntryId> {
        self.entry
    }

    /// The row the keys act on.
    pub(super) fn armed(&self) -> Option<EntryId> {
        self.entry.filter(|_| self.keys_armed)
    }

    /// The person picked the row of `id`.
    pub(super) fn pick(&mut self, id: EntryId) {
        self.entry = Some(id);
        self.keys_armed = true;
    }

    pub(super) fn clear(&mut self) {
        self.entry = None;
    }

    /// Another list is shown: nothing is highlighted in it until the focused chart is looked up.
    pub(super) fn start_over(&mut self) {
        self.entry = None;
        self.followed = None;
    }

    /// The row's market, while `list` has it.
    pub(super) fn item<'a>(&self, list: &'a Watchlist) -> Option<&'a WatchlistInstrument> {
        let id = self.entry?;
        list.instruments().find(|item| item.id == id)
    }

    /// Takes the keys back from the rows when a press lands outside `panel`: the person is
    /// working somewhere else, and Delete there is not for a symbol.
    pub(super) fn disarm_outside(&mut self, ui: &egui::Ui, panel: Rect) {
        let pressed_elsewhere = ui.input(|input| {
            input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pos| !panel.contains(pos))
        });
        if pressed_elsewhere {
            self.keys_armed = false;
        }
    }

    /// Keeps the highlight on a row that is drawn: a filter, a collapsed section or
    /// another list can hide it, and Enter/Delete and the detail card act on it.
    pub(super) fn keep_to(&mut self, rows: &[Row]) {
        if let Some(id) = self.entry
            && !rows
                .iter()
                .any(|row| matches!(row, Row::Instrument { item, .. } if item.id == id))
        {
            self.entry = None;
        }
    }

    /// Moves the highlight to the focused chart's market when that, or the list, changes.
    pub(super) fn follow(&mut self, list: &Watchlist, focused: Option<&InstrumentId>) {
        let now = (focused.map(InstrumentId::key), list.id);
        if self.followed.as_ref() == Some(&now) {
            return;
        }
        let entry = now.0.as_ref().and_then(|key| {
            list.instruments()
                .find(|item| item.instrument.key() == *key)
                .map(|item| item.id)
        });
        if entry != self.entry {
            self.keys_armed = false;
        }
        self.entry = entry;
        self.followed = Some(now);
    }
}
