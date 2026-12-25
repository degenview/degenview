//! The one list of indicators the add-indicator UIs draw from: the native built-ins, the Pine
//! indicators bundled with the app, and the user's saved scripts. Pure data and search; nothing
//! here draws or touches storage.

use crate::i18n::tr;
use crate::model::BuiltIn;
use crate::model::pine::bundled::{self, BundledIndicator};
use crate::model::pine::script::{LocalScript, ScriptType};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What an indicator measures. The picker's "Families" sidebar and its counts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Family {
    Trend,
    Momentum,
    Volatility,
    VolumeFlow,
    Structure,
}

impl Family {
    pub const ALL: [Self; 5] = [
        Self::Trend,
        Self::Momentum,
        Self::Volatility,
        Self::VolumeFlow,
        Self::Structure,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Trend => tr!("Trend"),
            Self::Momentum => tr!("Momentum"),
            Self::Volatility => tr!("Volatility"),
            Self::VolumeFlow => tr!("Volume & Flow"),
            Self::Structure => tr!("Structure"),
        }
    }
}

/// Where an indicator comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    /// Computed natively and drawn by the chart (`BuiltIn`).
    Native,
    /// A Pine script compiled into the app, always available.
    Bundled,
    /// A script the user saved.
    Script,
}

/// How far a search reads into an entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Depth {
    /// Titles and aliases.
    Names,
    /// And the text of a saved script, which is where a person looks for one they edit.
    Sources,
}

/// A stable identity for an indicator: tells one row from another, and is what favorites keep.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum EntryKey {
    Native(BuiltIn),
    Bundled(&'static str),
    Script(String),
}

impl EntryKey {
    /// The entry a chart instance's script id names: `builtin:<id>` is a bundled indicator, any
    /// other a saved script.
    pub fn of_script_id(id: &str) -> Self {
        id.strip_prefix(bundled::SCRIPT_ID_PREFIX)
            .and_then(bundled::find)
            .map_or_else(
                || Self::Script(id.to_owned()),
                |indicator| Self::Bundled(indicator.id),
            )
    }

    /// The text stored in the favorites list: `native:rsi`, `bundled:macd`, `script:<id>`.
    pub fn stored(&self) -> String {
        match self {
            Self::Native(kind) => format!("native:{}", kind.id()),
            Self::Bundled(id) => format!("bundled:{id}"),
            Self::Script(id) => format!("script:{id}"),
        }
    }

    /// The key a stored string names, if it still names one that exists.
    pub fn parse(stored: &str) -> Option<Self> {
        let (kind, id) = stored.split_once(':')?;
        match kind {
            // RSI was a native indicator until it got a pane of its own as a bundled one: a
            // favorite stored then names the bundled one now.
            "native" if id == "rsi" => {
                bundled::find("rsi").map(|indicator| Self::Bundled(indicator.id))
            }
            "native" => BuiltIn::ALL
                .into_iter()
                .find(|built_in| built_in.id() == id)
                .map(Self::Native),
            "bundled" => bundled::find(id).map(|indicator| Self::Bundled(indicator.id)),
            "script" => Some(Self::Script(id.to_owned())),
            _ => None,
        }
    }
}

/// One row the add-indicator UIs can show and add.
#[derive(Clone, Debug)]
#[expect(
    dead_code,
    reason = "the indicator picker (next change) reads the detail fields"
)]
pub struct CatalogEntry {
    pub key: EntryKey,
    pub title: String,
    pub summary: String,
    pub description: String,
    pub family: Option<Family>,
    pub aliases: Vec<String>,
    /// Draws on the price pane (`true`) or in a pane of its own.
    pub overlay: bool,
    pub origin: Origin,
    pub author: &'static str,
    pub license: &'static str,
    pub script: Option<Arc<LocalScript>>,
}

impl PartialEq for CatalogEntry {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl CatalogEntry {
    fn native(kind: BuiltIn) -> Self {
        let (family, summary, description, aliases): (_, _, _, &[&str]) = match kind {
            BuiltIn::Volume => (
                Family::VolumeFlow,
                tr!("Traded volume under the candles."),
                tr!(
                    "Bars of the volume traded in each candle, coloured by whether the candle closed up or down. Not available on line charts, which carry no volume."
                ),
                &["vol"],
            ),
            BuiltIn::Ema => (
                Family::Trend,
                tr!("Exponential moving average of the close."),
                tr!(
                    "A moving average that weights recent closes more. Choose its period from the chip on the chart (9, 20, 50, 100 or 200)."
                ),
                &["exponential moving average", "moving average", "ma"],
            ),
            BuiltIn::Bollinger => (
                Family::Volatility,
                tr!("Bollinger Bands, 20 periods and 2 deviations."),
                tr!(
                    "A 20-period average with bands two standard deviations above and below. The bands widen when price is volatile and narrow when it is quiet."
                ),
                &["bbands", "bb", "bollinger bands"],
            ),
            BuiltIn::TrendFlips => (
                Family::Trend,
                tr!("Marks where a Supertrend (10, 3) changes direction."),
                tr!(
                    "Computes a Supertrend with an ATR length of 10 and a multiplier of 3 and marks each bar where its direction flips, up or down."
                ),
                &["supertrend", "trend flip", "reversal"],
            ),
        };
        Self {
            key: EntryKey::Native(kind),
            title: kind.display_title().to_owned(),
            summary: summary.to_owned(),
            description: description.to_owned(),
            family: Some(family),
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
            overlay: kind.is_overlay(),
            origin: Origin::Native,
            author: "DegenView",
            license: "GPL-3.0-only",
            script: None,
        }
    }

    fn bundled(indicator: &'static BundledIndicator) -> Self {
        Self {
            key: EntryKey::Bundled(indicator.id),
            title: indicator.name.text().to_owned(),
            summary: indicator.summary.text().to_owned(),
            description: indicator.description.text().to_owned(),
            family: Some(indicator.family),
            aliases: indicator
                .aliases
                .iter()
                .map(|alias| (*alias).to_owned())
                .collect(),
            overlay: indicator.overlay,
            origin: Origin::Bundled,
            author: indicator.author,
            license: indicator.license,
            script: None,
        }
    }

    fn script(script: &Arc<LocalScript>) -> Self {
        let (summary, description) = match (script.language, script.script_type) {
            (crate::model::pine::script::ScriptLanguage::Pine, ScriptType::Library) => (
                tr!("Your saved Pine library."),
                tr!("A Pine library from your Scripts folder."),
            ),
            (crate::model::pine::script::ScriptLanguage::Pine, ScriptType::Strategy) => (
                tr!("Your saved Pine strategy."),
                tr!("A Pine strategy from your Scripts folder."),
            ),
            (crate::model::pine::script::ScriptLanguage::Pine, ScriptType::Indicator) => (
                tr!("Your saved Pine indicator."),
                tr!("A Pine indicator from your Scripts folder."),
            ),
            (crate::model::pine::script::ScriptLanguage::Mql5, ScriptType::Library) => (
                tr!("Your saved MQL5 library."),
                tr!("An MQL5 library from your Scripts folder."),
            ),
            (crate::model::pine::script::ScriptLanguage::Mql5, _) => (
                tr!("Your saved MQL5 indicator."),
                tr!("An MQL5 indicator from your Scripts folder."),
            ),
        };
        Self {
            key: EntryKey::Script(script.id.clone()),
            title: script.name.clone(),
            summary: summary.to_owned(),
            description: description.to_owned(),
            family: None,
            aliases: Vec::new(),
            overlay: false,
            origin: Origin::Script,
            author: tr!("You"),
            license: "",
            script: Some(script.clone()),
        }
    }

    /// 0 when `needle` (already lower case, non-empty) is the start of the title, 1 when it is
    /// inside it or an alias, 2 when only a script's text has it (with [`Depth::Sources`]), `None`
    /// when it matches nothing.
    fn rank(&self, needle: &str, depth: Depth) -> Option<u8> {
        let title = self.title.to_lowercase();
        if title.starts_with(needle) {
            Some(0)
        } else if title.contains(needle)
            || self
                .aliases
                .iter()
                .any(|alias| alias.to_lowercase().contains(needle))
        {
            Some(1)
        } else if depth == Depth::Sources
            && self
                .script
                .as_ref()
                .is_some_and(|script| script.source.to_lowercase().contains(needle))
        {
            Some(2)
        } else {
            None
        }
    }
}

/// Every native built-in, then every bundled Pine indicator, then the saved scripts, each in its
/// own order.
pub fn all(scripts: &[Arc<LocalScript>]) -> Vec<CatalogEntry> {
    let mut found: Vec<CatalogEntry> = BuiltIn::ALL.into_iter().map(CatalogEntry::native).collect();
    found.extend(bundled::ALL.iter().map(CatalogEntry::bundled));
    found.extend(scripts.iter().map(CatalogEntry::script));
    found
}

/// The entries matching `query` (case-insensitive, surrounding spaces ignored): titles that start
/// with it first, then titles or aliases that contain it, then (with [`Depth::Sources`]) scripts
/// whose text has it. An empty query keeps everything.
pub fn search(entries: &[CatalogEntry], query: &str, depth: Depth) -> Vec<CatalogEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return entries.to_vec();
    }
    let mut ranked: Vec<(u8, &CatalogEntry)> = entries
        .iter()
        .filter_map(|entry| entry.rank(&needle, depth).map(|rank| (rank, entry)))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, entry)| entry.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pine::script_catalog::sample;

    fn scripts() -> Vec<Arc<LocalScript>> {
        vec![Arc::new(sample(
            "a",
            "Squeeze Momentum",
            ScriptType::Indicator,
        ))]
    }

    #[test]
    fn natives_come_first_then_bundled_then_scripts() {
        let found = all(&scripts());
        let origins: Vec<Origin> = found.iter().map(|entry| entry.origin).collect();
        let first_bundled = origins.iter().position(|o| *o == Origin::Bundled).unwrap();
        let first_script = origins.iter().position(|o| *o == Origin::Script).unwrap();
        assert_eq!(first_bundled, BuiltIn::ALL.len());
        assert_eq!(first_script, BuiltIn::ALL.len() + bundled::ALL.len());
        assert_eq!(found.len(), first_script + 1);
    }

    #[test]
    fn every_family_has_an_indicator() {
        let found = all(&[]);
        for family in Family::ALL {
            assert!(
                found.iter().any(|entry| entry.family == Some(family)),
                "{} is empty",
                family.title()
            );
        }
    }

    #[test]
    fn search_ranks_prefixes_before_aliases_and_finds_by_alias() {
        let found = all(&[]);
        let titles = |query: &str| -> Vec<String> {
            search(&found, query, Depth::Names)
                .into_iter()
                .map(|e| e.title)
                .collect()
        };
        // "macd" is a prefix of a title; "supertrend" is only an alias of Trend Flips.
        assert_eq!(titles("macd"), ["MACD"]);
        assert!(titles("supertrend").contains(&"Trend Flips".to_owned()));
        assert!(titles("zzzz").is_empty());
        let rsi = titles("rsi");
        assert_eq!(rsi[0], "RSI", "{rsi:?}");
        assert!(rsi.contains(&"Stochastic RSI".to_owned()), "{rsi:?}");
        assert_eq!(search(&found, "   ", Depth::Names).len(), found.len());
    }

    #[test]
    fn mql5_scripts_are_described_as_mql5() {
        let mut indicator = sample("i", "MQL Indicator", ScriptType::Indicator);
        indicator.language = crate::model::pine::script::ScriptLanguage::Mql5;
        let mut library = sample("l", "MQL Library", ScriptType::Library);
        library.language = crate::model::pine::script::ScriptLanguage::Mql5;
        let found = all(&[Arc::new(indicator), Arc::new(library)]);
        let entry = |name: &str| {
            found
                .iter()
                .find(|entry| entry.title == name)
                .expect("the script")
        };
        assert_eq!(
            entry("MQL Indicator").description,
            "An MQL5 indicator from your Scripts folder."
        );
        assert_eq!(
            entry("MQL Library").description,
            "An MQL5 library from your Scripts folder."
        );
    }

    #[test]
    fn a_scripts_text_is_searched_only_when_asked_and_ranks_last() {
        let scripts = vec![
            Arc::new(sample("a", "Zed", ScriptType::Library)),
            Arc::new(sample("b", "Close Cross", ScriptType::Indicator)),
        ];
        let found = all(&scripts);
        // Both scripts plot `close`; only one has it in its name.
        let titles = |depth| -> Vec<String> {
            search(&found, "close", depth)
                .into_iter()
                .filter(|entry| entry.origin == Origin::Script)
                .map(|entry| entry.title)
                .collect()
        };
        assert_eq!(titles(Depth::Names), ["Close Cross"]);
        assert_eq!(titles(Depth::Sources), ["Close Cross", "Zed"]);
    }

    #[test]
    fn stored_keys_round_trip_and_unknown_ones_are_dropped() {
        for entry in all(&scripts()) {
            assert_eq!(EntryKey::parse(&entry.key.stored()), Some(entry.key));
        }
        // RSI was a native indicator before it became the bundled one with a pane of its own.
        assert_eq!(
            EntryKey::parse("native:rsi"),
            Some(EntryKey::Bundled("rsi")),
            "a favorite stored then still finds it"
        );
        assert_eq!(EntryKey::parse("bundled:gone"), None);
        assert_eq!(EntryKey::parse("native:gone"), None);
        assert_eq!(EntryKey::parse("nonsense"), None);
    }
}
