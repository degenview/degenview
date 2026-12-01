//! The release notes the update sheet shows. A release carries them as `DegenView-<tag>-notes.json`
//! (written by `tools/changelog.sh asset`): every version up to it, each with its changes in every
//! language and a rank. `ReleaseNotes::read` takes the versions an update brings and groups them.
//!
//! The file comes from the network, so it is read with bounds, and what cannot be read in it (an
//! unknown kind, a change without English, a version that is not one) is left out rather than
//! costing the rest.

mod version;

#[cfg(test)]
mod body;
#[cfg(test)]
mod tests;
// The release script is a shell script, so these run where `sh` does.
#[cfg(all(test, unix))]
mod pipeline_tests;

pub use version::{Stability, Version};

use crate::i18n::Locale;
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

/// The largest notes file read, in bytes. `tools/changelog.sh` writes at most half of it.
pub const MAX_NOTES_BYTES: u64 = 2 * 1024 * 1024;
/// The most versions one file yields.
const MAX_VERSIONS: usize = 500;
/// The most changes one version keeps.
const MAX_CHANGES: usize = 500;
/// The longest text kept, in characters; a longer one is cut with an ellipsis.
const MAX_TEXT_CHARS: usize = 1_000;
/// The highest rank.
const MAX_RANK: u8 = 10;

/// One change, in every language it was written in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    english: String,
    translations: Vec<(Locale, String)>,
}

impl Change {
    /// The change in `locale`, or in English when it was not written in it.
    pub fn text(&self, locale: Locale) -> &str {
        self.translations
            .iter()
            .find(|(written, _)| *written == locale)
            .map_or(&self.english, |(_, text)| text)
    }

    /// A change written in English only.
    #[cfg(test)]
    pub fn english(text: &str) -> Self {
        Self {
            english: text.to_owned(),
            translations: Vec::new(),
        }
    }
}

/// The changes listed under one version, each list most important first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Group {
    /// Without a leading `v`: "0.6.0-rc.33".
    pub version: String,
    /// Year, month and day of the release.
    pub date: Option<(i64, i64, i64)>,
    pub new: Vec<Change>,
    pub fixed: Vec<Change>,
}

/// What an update brings, version by version.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReleaseNotes {
    /// Newest first.
    pub groups: Vec<Group>,
    /// The file left out versions older than the ones listed, and the reader's own version is older
    /// than those too.
    pub older_omitted: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    New,
    Fixed,
    /// A bug only release candidates had.
    CandidateFix,
}

#[derive(Deserialize)]
struct FileDto {
    versions: Vec<serde_json::Value>,
    #[serde(default)]
    older_omitted: bool,
}

#[derive(Deserialize)]
struct VersionDto {
    version: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    changes: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct ChangeDto {
    kind: String,
    #[serde(default)]
    rank: i64,
    text: HashMap<String, String>,
}

struct Ranked {
    kind: Kind,
    rank: u8,
    change: Change,
}

struct Listed {
    /// The version as written, without a leading `v`.
    label: String,
    date: Option<(i64, i64, i64)>,
    changes: Vec<Ranked>,
}

fn read_change(value: serde_json::Value) -> Option<Ranked> {
    let dto = ChangeDto::deserialize(value).ok()?;
    let kind = match dto.kind.as_str() {
        "new" => Kind::New,
        "fixed" => Kind::Fixed,
        "fixed-rc" => Kind::CandidateFix,
        _ => return None,
    };
    let mut english = None;
    let mut translations = Vec::new();
    for (tag, text) in dto.text {
        let (Some(locale), Some(text)) = (Locale::from_tag(&tag), clean(&text)) else {
            continue;
        };
        if locale == Locale::ENGLISH {
            english = Some(text);
        } else {
            translations.push((locale, text));
        }
    }
    Some(Ranked {
        kind,
        rank: dto.rank.clamp(0, i64::from(MAX_RANK)) as u8,
        change: Change {
            english: english?,
            translations,
        },
    })
}

/// One line of at most `MAX_TEXT_CHARS` characters, or nothing when there is no text.
fn clean(text: &str) -> Option<String> {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    Some(match line.char_indices().nth(MAX_TEXT_CHARS) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line.to_owned(),
    })
}

/// "2026-11-20" as year, month and day.
fn read_date(text: &str) -> Option<(i64, i64, i64)> {
    let mut parts = text.split('-').map(|part| part.parse::<i64>().ok());
    let date = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(date)
}

impl ReleaseNotes {
    /// The changes after `running` up to and including `offered`, from a release's notes file; none
    /// when the file cannot be read or does not hold the offered version.
    ///
    /// A release candidate reads one group per version, and the fixes for bugs only candidates had
    /// among its fixes. A stable build never saw the candidates: each is folded into the stable
    /// version that follows it, and those fixes are left out. A candidate offered to a stable build
    /// with no stable version after it keeps a group of its own.
    pub fn read(file: &[u8], running: &Version, offered: &Version) -> Option<Self> {
        if file.len() as u64 > MAX_NOTES_BYTES {
            return None;
        }
        let file: FileDto = serde_json::from_slice(file).ok()?;
        let mut versions: BTreeMap<Version, Listed> = BTreeMap::new();
        for value in file.versions.into_iter().take(MAX_VERSIONS) {
            let Ok(dto) = VersionDto::deserialize(value) else {
                continue;
            };
            let Some(version) = Version::parse(&dto.version) else {
                continue;
            };
            versions.entry(version).or_insert_with(|| Listed {
                label: dto.version.trim().trim_start_matches(['v', 'V']).to_owned(),
                date: read_date(&dto.date),
                changes: dto
                    .changes
                    .into_iter()
                    .filter_map(read_change)
                    .take(MAX_CHANGES)
                    .collect(),
            });
        }
        if !versions.contains_key(offered) {
            return None;
        }
        let older_omitted = file.older_omitted
            && versions
                .keys()
                .next()
                .is_some_and(|oldest| oldest > running);

        let stable_reader = !running.is_prerelease();
        let in_range: Vec<Version> = versions
            .keys()
            .filter(|version| *version > running && *version <= offered)
            .cloned()
            .collect();
        // The group each version is listed under: its own, or the stable release it led to.
        let group_of = |version: &Version| {
            in_range
                .iter()
                .find(|stable| stable_reader && !stable.is_prerelease() && *stable >= version)
                .unwrap_or(version)
                .clone()
        };
        // Newest first within a group, so equal ranks list the newer change first.
        let mut grouped: BTreeMap<Version, Vec<Ranked>> = BTreeMap::new();
        for version in in_range.iter().rev() {
            let target = group_of(version);
            let changes = versions
                .get_mut(version)
                .map(|listed| std::mem::take(&mut listed.changes))
                .unwrap_or_default();
            grouped.entry(target).or_default().extend(changes);
        }
        let groups = grouped
            .into_iter()
            .rev()
            .map(|(version, mut changes)| {
                // Stable: equal ranks keep the order they were gathered in.
                changes.sort_by_key(|change| Reverse(change.rank));
                let listed = versions.get(&version);
                let mut group = Group {
                    version: listed
                        .map(|listed| listed.label.clone())
                        .unwrap_or_default(),
                    date: listed.and_then(|listed| listed.date),
                    ..Group::default()
                };
                for ranked in changes {
                    match ranked.kind {
                        Kind::New => group.new.push(ranked.change),
                        Kind::Fixed => group.fixed.push(ranked.change),
                        Kind::CandidateFix if !stable_reader => group.fixed.push(ranked.change),
                        Kind::CandidateFix => {}
                    }
                }
                group
            })
            .collect();
        Some(Self {
            groups,
            older_omitted,
        })
    }
}
