//! How a drawing is filed in the Object Tree: the name the user gave it and the groups it is in.
//!
//! A group is not stored on its own. Every drawing in it carries the group's id and name, the
//! outermost first, and the tree is read back from the drawings (`groups`). So a group with
//! nothing left in it is gone, as on TradingView, and everything that already carries drawings
//! (undo, the per-market sets, layouts, the clipboard, iCloud) carries their groups with them.

use super::synced::Reach;
use serde::{Deserialize, Serialize};

/// The most groups one inside another, TradingView's own limit.
pub const MAX_GROUP_DEPTH: usize = 50;
/// The most characters of a drawing's or a group's name.
pub const MAX_NAME_CHARS: usize = 100;

/// One group a drawing is in, and what the drawing says about it: its name, and by its place in
/// the path the group it is in. Drawings merged from two computers can disagree; `groups` then
/// takes the newest.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct GroupTag {
    pub id: u64,
    pub name: String,
    /// How many times an edit here changed the group's name or place ([`super::groups::supersede`]).
    /// The highest is the one that counts.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rev: u32,
}

fn is_zero(rev: &u32) -> bool {
    *rev == 0
}

/// A drawing's name and groups. Empty for a drawing the user never filed, and then not saved, so
/// a build without groups reads it as before.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Filing {
    /// The user's own name for the drawing; empty when they gave none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The groups it is in, the outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupTag>,
    /// Where it is stacked among shared drawings ([`super::layers`]); absent on a chart that
    /// shows none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<i64>,
    /// How far a shared drawing is shared, so a copy of it, a menu or an undo knows; `None` for a
    /// chart's own. Never written: a shared drawing's row says it ([`super::synced::Scope`]).
    #[serde(skip)]
    pub reach: Option<Reach>,
    /// The script pane the drawing is on, by the script's instance id ([`PineInstance::id`]);
    /// `None` on the price plot. Its anchors' prices are then the pane's values. A pane drawing
    /// belongs to its chart alone (never shared) and goes with the script.
    ///
    /// [`PineInstance::id`]: crate::model::pine::instance::PineInstance::id
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<u64>,
    /// Whether the drawing goes behind the chart (its candles and everything plotted with them)
    /// instead of over it. Read it through [`Drawing::is_behind`]: it says nothing on a script
    /// pane, whose drawings are always under its plots. A build without it shows the drawing in
    /// front, and one it saves again loses the field (on every Mac, through iCloud): accepted, so
    /// that the drawing stays visible there, instead of raising the drawing's format.
    ///
    /// [`Drawing::is_behind`]: super::Drawing::is_behind
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub behind: bool,
}

impl Filing {
    pub fn is_empty(&self) -> bool {
        !self.is_filed() && self.z.is_none() && self.pane.is_none() && !self.behind
    }

    /// Whether the user named the drawing or put it in a group.
    pub fn is_filed(&self) -> bool {
        !self.name.is_empty() || !self.groups.is_empty()
    }

    /// Brings what was read from outside within the limits the app keeps.
    pub fn sanitize(&mut self) {
        self.name = clean_name(&self.name);
        self.groups.truncate(MAX_GROUP_DEPTH);
        for group in &mut self.groups {
            group.name = clean_name(&group.name);
        }
    }

    /// Whether the drawing is in group `id`, however deep.
    pub fn is_in(&self, id: u64) -> bool {
        self.groups.iter().any(|group| group.id == id)
    }
}

/// A name as it is kept: one line, trimmed, not past [`MAX_NAME_CHARS`].
pub fn clean_name(name: &str) -> String {
    let line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

impl Filing {
    /// Moves the drawing into groups of its own, one new group per old one named in `renamed`:
    /// a copy of grouped drawings makes new groups, not more members of the copied ones.
    pub fn regroup(&mut self, renamed: &mut std::collections::HashMap<u64, u64>) {
        for tag in &mut self.groups {
            tag.id = *renamed.entry(tag.id).or_insert_with(new_group_id);
            tag.rev = 0;
        }
    }
}

/// A new group's id. Random, so two computers making a group at once do not make one group.
pub fn new_group_id() -> u64 {
    let mut bytes = [0; 8];
    // The system's generator does not fail in practice; the clock stands in if it ever does.
    if getrandom::fill(&mut bytes).is_err() {
        bytes = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |elapsed| elapsed.as_nanos() as u64)
            .to_le_bytes();
    }
    // Kept clear of 0 and inside what every JSON reader holds exactly.
    (u64::from_le_bytes(bytes) >> 11).max(1)
}
