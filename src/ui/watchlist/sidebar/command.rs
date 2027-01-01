//! What a click in the sidebar's buttons and menus asks for, and how the sidebar answers.

use super::{PromptKind, WatchlistAction, WatchlistSidebarState};

use crate::model::watchlist::{EntryId, WatchlistFlag, WatchlistInstrument};

/// The menus only read the sidebar: each returns the one thing that was picked in it, if any.
pub(super) enum Command {
    /// Something the workspace does.
    Ask(WatchlistAction),
    /// A click on a market's row or tile: pick it and open it.
    OpenRow(WatchlistInstrument),
    ShowList(EntryId),
    /// Ask for a name, starting from `text`.
    Prompt {
        kind: PromptKind,
        text: String,
    },
    ConfirmDelete,
    Import,
    /// Show only the markets with this flag, or all of them.
    FilterByFlag(Option<WatchlistFlag>),
    ToggleDetail,
}

impl Command {
    /// Ask for a name from an empty field.
    pub(super) fn name(kind: PromptKind) -> Self {
        Self::Prompt {
            kind,
            text: String::new(),
        }
    }
}

impl From<WatchlistAction> for Command {
    fn from(action: WatchlistAction) -> Self {
        Self::Ask(action)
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
                self.selected_entry = None;
                self.synced_list = None;
            }
            Some(Command::Prompt { kind, text }) => self.open_prompt(kind, text),
            Some(Command::ConfirmDelete) => self.confirm_delete = true,
            Some(Command::Import) => {
                self.import_text = Some(String::new());
                self.import_error = None;
                actions.push(WatchlistAction::BeginImport);
            }
            Some(Command::FilterByFlag(flag)) => self.filter.flag = flag,
            Some(Command::ToggleDetail) => self.shows_detail = !self.shows_detail,
        }
    }
}
