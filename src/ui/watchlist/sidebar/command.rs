//! What a click in the sidebar's buttons and menus asks for, and how the sidebar answers.

use super::modals::{Dialog, ImportSheet, Prompt, PromptKind};
use super::{WatchlistAction, WatchlistSidebarState};

use crate::model::watchlist::{EntryId, WatchlistFlag, WatchlistInstrument};

/// The menus only read the sidebar: each returns the one thing that was picked in it, if any.
/// Their sections are joined with `Option::or`, never `or_else`: every section has to draw, also
/// after one that was picked from.
pub(super) enum Command {
    /// Something the workspace does.
    Ask(WatchlistAction),
    /// A click on a market's row or tile: pick it and open it.
    OpenRow(WatchlistInstrument),
    ShowList(EntryId),
    /// Ask for a name, starting from the text given.
    Name(Prompt),
    ConfirmDelete,
    Import,
    /// Show only the markets with this flag, or all of them.
    FilterByFlag(Option<WatchlistFlag>),
    ToggleDetail,
}

impl Command {
    /// Ask for a name from an empty field.
    pub(super) fn name(kind: PromptKind) -> Self {
        Self::name_from(kind, String::new())
    }

    /// Ask for a name, starting from `text`.
    pub(super) fn name_from(kind: PromptKind, text: String) -> Self {
        Self::Name(Prompt { kind, text })
    }
}

impl WatchlistSidebarState {
    pub(super) fn carry_out(
        &mut self,
        command: Option<Command>,
        actions: &mut Vec<WatchlistAction>,
    ) {
        match command {
            None => {}
            Some(Command::Ask(action)) => actions.push(action),
            Some(Command::OpenRow(item)) => {
                self.select_entry(item.id);
                actions.push(WatchlistAction::Open(item));
            }
            Some(Command::ShowList(id)) => {
                self.select_list(id);
                self.selection.start_over();
            }
            Some(Command::Name(prompt)) => self.dialog = Some(Dialog::Name(prompt)),
            Some(Command::ConfirmDelete) => self.dialog = Some(Dialog::ConfirmDelete),
            Some(Command::Import) => {
                self.dialog = Some(Dialog::Import(ImportSheet::default()));
                actions.push(WatchlistAction::BeginImport);
            }
            Some(Command::FilterByFlag(flag)) => self.search.filter.flag = flag,
            Some(Command::ToggleDetail) => self.shows_detail = !self.shows_detail,
        }
    }
}
