//! The indicator picker as the chart toolbar's **Indicators** button shows it: choosing an entry
//! adds it to the focused chart. A pick is reported as an [`Output`]; the workspace applies it.

use super::indicator_action::Action;
use crate::i18n::tr;
use crate::model::IndicatorConfig;
use crate::model::indicators::catalog::{self, CatalogEntry, Depth, EntryKey};
use crate::model::pine::bundled;
use crate::ui::icons::Icon;
use crate::ui::indicator_picker::{
    Activation, BUILT_IN, Host, IndicatorPicker, LIBRARY, Listing, Look, SidebarGroup, SidebarItem,
    Then, Wording, YOURS, family_sections,
};
use crate::ui::pine::script_catalog;
use degenview_market_core::{DataSource, IndicatorFeed};
use eframe::egui;

/// The chart an indicator would be added to.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub config: IndicatorConfig,
    pub source: DataSource,
    /// The script ids already on the chart (a bundled one is `builtin:<id>`).
    pub on_chart: Vec<String>,
}

impl Target {
    fn has(&self, entry: &CatalogEntry) -> bool {
        match &entry.key {
            EntryKey::Native(kind) => kind.applied(&self.config),
            EntryKey::Bundled(id) => self
                .on_chart
                .iter()
                .any(|script| script == &format!("{}{id}", bundled::SCRIPT_ID_PREFIX)),
            EntryKey::Script(id) => self.on_chart.contains(id),
        }
    }
}

/// What the add button does for one entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Add,
    /// A script or bundled indicator that is already on the chart: another copy can be added.
    AddAnother,
    /// A native indicator that is on the chart: the button takes it off.
    Remove,
    Blocked(&'static str),
}

/// What the entry can do on `target`.
pub fn availability(entry: &CatalogEntry, target: Option<&Target>) -> Availability {
    let Some(target) = target else {
        return Availability::Blocked(tr!("Open a chart to add indicators to it."));
    };
    let feed = target.source.indicator_feed();
    if feed == IndicatorFeed::Nothing {
        return Availability::Blocked(tr!("This chart takes no indicators."));
    }
    match &entry.key {
        EntryKey::Native(kind) if !kind.works_on(feed) => Availability::Blocked(tr!(
            "This indicator needs highs, lows or volume, which this market does not have."
        )),
        EntryKey::Bundled(_) | EntryKey::Script(_) if !target.source.takes_scripts() => {
            Availability::Blocked(tr!("Pine scripts do not run on this market."))
        }
        EntryKey::Native(kind) if kind.applied(&target.config) => Availability::Remove,
        _ if target.has(entry) => Availability::AddAnother,
        _ => Availability::Add,
    }
}

/// The chart action behind an entry's button, or `None` when it is blocked.
pub fn action_for(entry: &CatalogEntry, availability: Availability) -> Option<Action> {
    match (availability, &entry.key) {
        (Availability::Blocked(_), _) => None,
        (Availability::Remove, EntryKey::Native(kind)) => Some(Action::Remove(*kind)),
        (_, EntryKey::Native(kind)) => Some(Action::Add(*kind)),
        (_, EntryKey::Bundled(id)) => bundled::find(id).map(Action::AddBundled),
        (_, EntryKey::Script(_)) => entry.script.clone().map(Action::AddScript),
    }
}

/// What the picker asks the workspace to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Apply to the focused chart; `keep_open` leaves the picker up for the next one.
    Apply { action: Action, keep_open: bool },
    /// "Open Pine Studio" in the sidebar.
    OpenPineStudio,
}

/// Shows the picker while it is open and returns what was asked of it this frame.
pub fn show(
    picker: &mut IndicatorPicker,
    ctx: &egui::Context,
    target: Option<&Target>,
) -> Option<Output> {
    if !picker.is_open() {
        return None;
    }
    let scripts = script_catalog::scripts(ctx);
    // Charts that take no scripts list none of the saved ones.
    let scripts: &[_] = match target {
        Some(target) if !target.source.takes_scripts() => &[],
        _ => &scripts[..],
    };
    let entries = catalog::all(scripts);
    let mut host = ChartHost {
        target,
        output: None,
    };
    let listing = Listing {
        entries: &entries,
        revision: 0,
    };
    picker.show(ctx, listing, &mut host);
    host.output
}

struct ChartHost<'a> {
    target: Option<&'a Target>,
    output: Option<Output>,
}

impl Host for ChartHost<'_> {
    fn wording(&self, total: usize) -> Wording {
        Wording {
            title: tr!("Indicators"),
            search_prompt: tr!(
                "Search {total} indicators, concepts or aliases",
                total = total
            ),
            all_title: tr!("All indicators"),
            return_hint: tr!("Add"),
            shift_return_hint: Some(tr!("Add, keep open")),
            depth: Depth::Names,
        }
    }

    fn sidebar(&self) -> Vec<SidebarGroup> {
        let mut yours = SidebarGroup::of(tr!("Yours"), YOURS);
        yours.items.push(SidebarItem::Action(
            Icon::AngleBrackets,
            tr!("Open Pine Studio"),
        ));
        vec![
            yours,
            SidebarGroup::of(tr!("Built-in"), BUILT_IN),
            SidebarGroup::of(tr!("Library"), LIBRARY),
            SidebarGroup::of(tr!("Families"), family_sections()),
        ]
    }

    fn no_match(&self, query: &str) -> String {
        tr!("No indicators match “{query}”.", query = query)
    }

    fn look(&self, entry: &CatalogEntry) -> Look {
        let status = availability(entry, self.target);
        Look {
            badge: self
                .target
                .is_some_and(|target| target.has(entry))
                .then(|| tr!("On chart")),
            blocked: match status {
                Availability::Blocked(reason) => Some(reason),
                _ => None,
            },
            button: match status {
                Availability::Remove => tr!("Remove from chart"),
                Availability::AddAnother => tr!("Add another copy"),
                _ => tr!("Add to chart"),
            },
        }
    }

    fn activate(&mut self, entry: &CatalogEntry, how: Activation) -> Then {
        let status = availability(entry, self.target);
        // Only the button takes an indicator off.
        if status == Availability::Remove && how != Activation::Button {
            return Then::Stay;
        }
        let Some(action) = action_for(entry, status) else {
            return Then::Stay;
        };
        let keep_open = how == Activation::ShiftReturn;
        self.output = Some(Output::Apply { action, keep_open });
        if keep_open { Then::Stay } else { Then::Close }
    }

    fn set_script_favorite(&mut self, ctx: &egui::Context, id: &str, favorite: bool) {
        script_catalog::set_favorite(ctx, id, favorite);
    }

    fn sidebar_action(&mut self) -> Then {
        self.output = Some(Output::OpenPineStudio);
        Then::Close
    }
}
