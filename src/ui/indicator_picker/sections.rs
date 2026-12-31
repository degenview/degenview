//! What the picker lists for a sidebar choice. Pure: entries in, blocks of entries out.

use crate::i18n::tr;
use crate::model::indicators::catalog::{self, CatalogEntry, Depth, EntryKey, Family, Origin};
use crate::model::pine::script::ScriptType;
use crate::ui::icons::Icon;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One sidebar row that lists indicators. The one a picker was left on is saved under these names,
/// so a renamed variant is forgotten.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    Favorites,
    /// What was used last, newest first.
    Recents,
    MyScripts,
    /// The saved scripts of one type.
    Kind(ScriptType),
    /// Built-in indicators that draw on the price pane.
    Overlays,
    /// Built-in indicators with a pane of their own.
    Panes,
    Discover,
    All,
    Family(Family),
}

/// The sidebar's groups, in order. Every host's "Yours" begins with these.
pub const YOURS: [Section; 3] = [Section::Favorites, Section::Recents, Section::MyScripts];
pub const BUILT_IN: [Section; 2] = [Section::Overlays, Section::Panes];
pub const LIBRARY: [Section; 2] = [Section::Discover, Section::All];

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::Favorites => tr!("Favorites"),
            Self::Recents => tr!("Recents"),
            Self::MyScripts => tr!("My scripts"),
            Self::Kind(ScriptType::Indicator) => tr!("Indicators"),
            Self::Kind(ScriptType::Strategy) => tr!("Strategies"),
            Self::Kind(ScriptType::Library) => tr!("Libraries"),
            Self::Overlays => tr!("Overlays"),
            Self::Panes => tr!("Separate pane"),
            Self::Discover => tr!("Discover"),
            Self::All => tr!("All indicators"),
            Self::Family(family) => family.title(),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Favorites => Icon::Star,
            Self::Recents => Icon::ClockArrow,
            Self::MyScripts => Icon::PersonCircle,
            Self::Kind(kind) => type_glyph(kind),
            Self::Overlays => Icon::ChartUptrend,
            Self::Panes => Icon::Waveform,
            Self::Discover => Icon::Sparkles,
            Self::All => Icon::Layers,
            Self::Family(Family::Trend) => Icon::LineTrend,
            Self::Family(Family::Momentum) => Icon::Gauge,
            Self::Family(Family::Volatility) => Icon::Bands,
            Self::Family(Family::VolumeFlow) => Icon::BarChart,
            Self::Family(Family::Structure) => Icon::Diamond,
        }
    }

    /// What the grid says when this section has nothing in it.
    pub fn empty_message(self) -> &'static str {
        match self {
            Self::Favorites => tr!("No favorites yet. Star an indicator to keep it here."),
            Self::Recents => tr!("Nothing used yet. What you use shows up here."),
            Self::MyScripts => tr!("No saved scripts yet. Open the Pine Editor to write one."),
            _ => tr!("Nothing here."),
        }
    }

    /// The entries of `all` in this section: Recents in the order used, the others in catalog
    /// order (Discover's own order is made by [`blocks`]).
    fn entries<'a>(self, all: &'a [CatalogEntry], lists: &Lists) -> Vec<&'a CatalogEntry> {
        if self == Self::Recents {
            // One the host does not list (a native one in the Pine editor) is passed over.
            return lists
                .recents
                .iter()
                .filter_map(|key| all.iter().find(|entry| entry.key == *key))
                .collect();
        }
        all.iter()
            .filter(|entry| self.contains(entry, &lists.favorites))
            .collect()
    }

    fn contains(self, entry: &CatalogEntry, favorites: &HashSet<EntryKey>) -> bool {
        let built_in = entry.origin != Origin::Script;
        match self {
            Self::Favorites => favorites.contains(&entry.key),
            Self::Recents => false,
            Self::MyScripts => entry.origin == Origin::Script,
            Self::Kind(kind) => entry
                .script
                .as_ref()
                .is_some_and(|script| script.script_type == kind),
            Self::Overlays => built_in && entry.overlay,
            Self::Panes => built_in && !entry.overlay,
            Self::Discover => built_in,
            Self::All => true,
            Self::Family(family) => entry.family == Some(family),
        }
    }
}

/// The glyph that says what a script is at a glance: a waveform for an indicator, two opposed
/// arrows for a strategy (it trades), a stack for a library (it is built upon).
pub fn type_glyph(script_type: ScriptType) -> Icon {
    match script_type {
        ScriptType::Indicator => Icon::Waveform,
        ScriptType::Strategy => Icon::Exchange,
        ScriptType::Library => Icon::Layers,
    }
}

/// The person's own lists, which two sections show.
#[derive(Default)]
pub struct Lists {
    pub favorites: HashSet<EntryKey>,
    pub recents: Vec<EntryKey>,
}

/// A run of cards under an optional heading.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub heading: Option<&'static str>,
    pub entries: Vec<CatalogEntry>,
    /// The heading carries the Shuffle button.
    pub shuffles: bool,
}

/// The stored keys of the indicators Discover leads with, when they exist.
const POPULAR: [&str; 8] = [
    "bundled:rsi",
    "native:ema",
    "native:bollinger",
    "bundled:macd",
    "native:volume",
    "bundled:ichimoku-cloud",
    "bundled:vwap",
    "bundled:atr",
];

/// A stable pseudo-random order for a seed (FNV-1a over the seed and the key), so a shuffle is
/// repeatable and needs no random source.
fn scramble(seed: u64, key: &EntryKey) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ seed;
    for byte in key.stored().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// What the grid lists for `section`. Discover is a "Popular" row, then the rest in the order
/// `shuffle` gives; every other section is one block without a heading.
pub fn blocks(section: Section, all: &[CatalogEntry], lists: &Lists, shuffle: u64) -> Vec<Block> {
    if section != Section::Discover {
        return vec![Block {
            heading: None,
            entries: section.entries(all, lists).into_iter().cloned().collect(),
            shuffles: false,
        }];
    }
    let popular: Vec<CatalogEntry> = POPULAR
        .iter()
        .filter_map(|stored| all.iter().find(|entry| entry.key.stored() == *stored))
        .cloned()
        .collect();
    let mut rest: Vec<CatalogEntry> = all
        .iter()
        .filter(|entry| entry.origin != Origin::Script && !popular.contains(entry))
        .cloned()
        .collect();
    rest.sort_by_key(|entry| scramble(shuffle, &entry.key));
    vec![
        Block {
            heading: Some(tr!("Popular")),
            entries: popular,
            shuffles: false,
        },
        Block {
            heading: Some(tr!("More to explore")),
            entries: rest,
            shuffles: true,
        },
    ]
}

/// The results of a search across everything, as one block.
pub fn search_blocks(all: &[CatalogEntry], query: &str, depth: Depth) -> Vec<Block> {
    vec![Block {
        heading: Some(tr!("Results")),
        entries: catalog::search(all, query, depth),
        shuffles: false,
    }]
}

/// The number beside a sidebar row (none for Discover).
pub fn count(section: Section, all: &[CatalogEntry], lists: &Lists) -> Option<usize> {
    (section != Section::Discover).then(|| section.entries(all, lists).len())
}

/// Every entry of the blocks, in the order the keyboard walks them.
pub fn flatten(blocks: &[Block]) -> Vec<&CatalogEntry> {
    blocks.iter().flat_map(|block| &block.entries).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::indicators::catalog::all;
    use crate::model::pine::script::{LocalScript, ScriptType};
    use crate::ui::pine::script_catalog::sample;
    use std::sync::Arc;

    fn catalog() -> Vec<CatalogEntry> {
        let scripts: Vec<Arc<LocalScript>> =
            vec![Arc::new(sample("s1", "My Script", ScriptType::Indicator))];
        all(&scripts)
    }

    fn titles(blocks: &[Block]) -> Vec<&str> {
        flatten(blocks)
            .into_iter()
            .map(|entry| entry.title.as_str())
            .collect()
    }

    #[test]
    fn overlays_and_panes_split_the_built_ins_and_leave_scripts_out() {
        let all = catalog();
        let none = Lists::default();
        let overlays = blocks(Section::Overlays, &all, &none, 1);
        let panes = blocks(Section::Panes, &all, &none, 1);
        let built_ins = all
            .iter()
            .filter(|entry| entry.origin != Origin::Script)
            .count();
        assert_eq!(
            overlays[0].entries.len() + panes[0].entries.len(),
            built_ins
        );
        assert!(titles(&overlays).contains(&"Ichimoku Cloud"));
        assert!(titles(&panes).contains(&"MACD"));
        assert!(!titles(&panes).contains(&"My Script"));
        assert_eq!(
            titles(&blocks(Section::MyScripts, &all, &none, 1)),
            ["My Script"]
        );
    }

    #[test]
    fn a_family_section_lists_only_that_family() {
        let all = catalog();
        let momentum = blocks(
            Section::Family(Family::Momentum),
            &all,
            &Lists::default(),
            1,
        );
        assert!(titles(&momentum).contains(&"RSI"));
        assert!(!titles(&momentum).contains(&"ATR"));
        for entry in flatten(&momentum) {
            assert_eq!(entry.family, Some(Family::Momentum));
        }
    }

    #[test]
    fn favorites_list_what_was_starred_and_ignore_the_rest() {
        let all = catalog();
        let favorites = Lists {
            favorites: [EntryKey::Bundled("macd"), EntryKey::Script("s1".to_owned())].into(),
            recents: Vec::new(),
        };
        let found = blocks(Section::Favorites, &all, &favorites, 1);
        assert_eq!(titles(&found), ["MACD", "My Script"]);
        assert_eq!(count(Section::Favorites, &all, &favorites), Some(2));
        assert!(
            blocks(Section::Favorites, &all, &Lists::default(), 1)[0]
                .entries
                .is_empty()
        );
    }

    #[test]
    fn discover_leads_with_popular_and_shuffles_the_rest_repeatably() {
        let all = catalog();
        let none = Lists::default();
        let first = blocks(Section::Discover, &all, &none, 1);
        assert_eq!(first[0].heading, Some("Popular"));
        assert_eq!(first[0].entries.len(), POPULAR.len());
        assert_eq!(first, blocks(Section::Discover, &all, &none, 1));
        let other = blocks(Section::Discover, &all, &none, 2);
        assert_ne!(
            titles(&first[1..]),
            titles(&other[1..]),
            "a new seed reorders"
        );
        // Nothing is listed twice, and saved scripts are not "discovered".
        let listed = titles(&first);
        let unique: HashSet<_> = listed.iter().collect();
        assert_eq!(unique.len(), listed.len());
        assert!(!listed.contains(&"My Script"));
        assert_eq!(count(Section::Discover, &all, &none), None);
    }

    #[test]
    fn the_all_count_is_every_entry_and_search_spans_every_section() {
        let all = catalog();
        assert_eq!(
            count(Section::All, &all, &Lists::default()),
            Some(all.len())
        );
        let found = search_blocks(&all, "script", Depth::Names);
        assert_eq!(titles(&found), ["My Script"]);
    }

    #[test]
    fn recents_keep_the_order_used_and_pass_over_what_is_not_listed() {
        let all = catalog();
        let lists = Lists {
            favorites: HashSet::new(),
            recents: vec![
                EntryKey::Script("s1".to_owned()),
                EntryKey::Script("deleted".to_owned()),
                EntryKey::Bundled("macd"),
            ],
        };
        let found = blocks(Section::Recents, &all, &lists, 1);
        assert_eq!(titles(&found), ["My Script", "MACD"]);
        assert_eq!(count(Section::Recents, &all, &lists), Some(2));
    }

    #[test]
    fn a_kind_section_lists_the_saved_scripts_of_that_type() {
        let scripts: Vec<Arc<LocalScript>> = vec![
            Arc::new(sample("i", "Mine", ScriptType::Indicator)),
            Arc::new(sample("l", "Helpers", ScriptType::Library)),
        ];
        let all = all(&scripts);
        let libraries = blocks(
            Section::Kind(ScriptType::Library),
            &all,
            &Lists::default(),
            1,
        );
        assert_eq!(titles(&libraries), ["Helpers"]);
    }
}
