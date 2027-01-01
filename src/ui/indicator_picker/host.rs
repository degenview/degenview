//! What differs between the places the picker is shown in. The picker draws; its host says what
//! the entries can do there and does it. The hosts are `ui::chart::indicator_host` (add to the
//! focused chart) and Pine Studio's `library::picker` (open in the editor).

use super::sections::Section;
use crate::model::indicators::catalog::{CatalogEntry, Depth};
use crate::ui::icons::Icon;
use eframe::egui::{self, Response, Ui};

/// What the picker lists this frame.
pub struct Listing<'a> {
    pub entries: &'a [CatalogEntry],
    /// Moves when `entries` do. A search that reads script sources is kept until it or the query
    /// changes.
    pub revision: u64,
    /// More entries are being read: a place without any is not called empty yet.
    pub loading: bool,
}

/// How an entry was chosen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activation {
    /// The detail panel's button.
    Button,
    Return,
    ShiftReturn,
    DoubleClick,
}

/// Whether the picker stays up after something was asked of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Then {
    Stay,
    Close,
}

/// What a card and the detail panel say about one entry here.
pub struct Look {
    /// A word on the card: what the entry already is here.
    pub badge: Option<&'static str>,
    /// Why the entry cannot be used here; its card is dimmed and its button off.
    pub blocked: Option<&'static str>,
    /// The detail panel's button.
    pub button: &'static str,
}

/// The words that depend on what choosing an entry does.
pub struct Wording {
    pub title: &'static str,
    pub search_prompt: String,
    /// The name of [`Section::All`].
    pub all_title: &'static str,
    /// What the footer says Return does.
    pub return_hint: &'static str,
    /// What the footer says Shift-Return does, where it differs from Return.
    pub shift_return_hint: Option<&'static str>,
    /// How far the search reads.
    pub depth: Depth,
}

pub enum SidebarItem {
    Section(Section),
    /// A row that does something (`Host::sidebar_action`) instead of listing.
    Action(Icon, &'static str),
}

pub struct SidebarGroup {
    pub heading: &'static str,
    pub items: Vec<SidebarItem>,
}

impl SidebarGroup {
    pub fn of(heading: &'static str, sections: impl IntoIterator<Item = Section>) -> Self {
        Self {
            heading,
            items: sections.into_iter().map(SidebarItem::Section).collect(),
        }
    }
}

pub trait Host {
    /// `total` is how many entries the picker lists.
    fn wording(&self, total: usize) -> Wording;

    fn sidebar(&self) -> Vec<SidebarGroup>;

    /// The message when a search finds nothing.
    fn no_match(&self, query: &str) -> String;

    fn look(&self, entry: &CatalogEntry) -> Look;

    /// `entry` was chosen. Never called for a blocked one.
    fn activate(&mut self, entry: &CatalogEntry, how: Activation) -> Then;

    /// Stars the saved script `id`, or takes its star away: the star is the script's own, so the
    /// picker cannot write it.
    fn set_script_favorite(&mut self, ctx: &egui::Context, id: &str, favorite: bool);

    /// The sidebar's action row was clicked.
    fn sidebar_action(&mut self) -> Then {
        Then::Stay
    }

    /// The right-click menu of a card, if this host has one.
    fn card_menu(&mut self, _ui: &mut Ui, _card: &Response, _entry: &CatalogEntry) -> Then {
        Then::Stay
    }

    /// Buttons of this host at the left of the footer, before the key hints.
    fn footer(&mut self, _ui: &mut Ui) -> Then {
        Then::Stay
    }

    /// Draws what `section` shows while it has nothing, in place of its one-line message; false
    /// leaves the message.
    fn empty(&mut self, _ui: &mut Ui, _section: Section) -> bool {
        false
    }
}
