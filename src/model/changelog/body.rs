//! How apps up to 0.6.0-rc.41 read the notes: the sections of a release page. The release workflow
//! still writes pages those apps read (`tools/changelog.sh notes`), so this parser, kept as a test
//! helper, pins the shape that contract needs; this app reads the notes file instead.

/// The longest release body read, in bytes.
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024;
/// The most sections one body yields.
pub(super) const MAX_SECTIONS: usize = 64;
/// The most entries one section keeps in each of its three lists.
pub(super) const MAX_ENTRIES: usize = 100;
/// The longest entry kept, in characters; a longer one is cut with an ellipsis.
pub(super) const MAX_ENTRY_CHARS: usize = 400;

/// What one release added to the changelog.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Section {
    /// Without a leading `v`: "0.6.0-rc.33".
    pub version: String,
    pub new: Vec<String>,
    pub fixed: Vec<String>,
    /// Fixes for bugs that only release candidates had, kept apart so a person updating from a
    /// stable release (who never had them) is not shown them.
    pub fixed_rc: Vec<String>,
    /// Entries the reader's caps left out. A section past `MAX_SECTIONS` has no place of its own, so
    /// its entries are counted here, in the last section kept.
    pub omitted: usize,
    /// The same for the release-candidate fixes, counted apart: a reader who is not shown those
    /// fixes (`ReleaseNotes::from_sections`) was not told about them, so they are not "more".
    pub omitted_rc: usize,
    /// The body ended before the text did while this section was being read (`MAX_BODY_BYTES`), so
    /// it may hold more than it lists, and later sections may be missing. `omitted` cannot say how
    /// many.
    pub truncated: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Category {
    New,
    Fixed,
    FixedInCandidates,
}

/// The sections of `text`, in the order they appear. A `## ` heading whose first word is a version
/// opens one; any other `#` or `##` heading closes it, as does the end of the text.
pub(super) fn parse(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut open = false;
    // Inside a section past `MAX_SECTIONS`: its entries are counted, not kept.
    let mut dropped = false;
    let mut category = None;
    // How many `<details>` blocks the line is inside: the commit list lives in one.
    let mut folded = 0_usize;
    let (text, cut) = bounded(text);
    for line in text.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("<details") {
            folded += 1;
            continue;
        }
        if lower.starts_with("</details") {
            folded = folded.saturating_sub(1);
            continue;
        }
        if folded > 0 {
            continue;
        }
        if let Some((level, title)) = heading(trimmed) {
            match level {
                1 | 2 => {
                    category = None;
                    open = false;
                    dropped = false;
                    if level == 2
                        && let Some(version) = version_of(title)
                    {
                        if sections.len() < MAX_SECTIONS {
                            sections.push(Section {
                                version,
                                ..Section::default()
                            });
                            open = true;
                        } else {
                            dropped = true;
                        }
                    }
                }
                _ if open || dropped => category = category_of(title),
                _ => {}
            }
            continue;
        }
        let (Some(category), Some(entry)) = (category, bullet(line)) else {
            continue;
        };
        let Some(section) = sections.last_mut().filter(|_| open || dropped) else {
            continue;
        };
        let list = match category {
            Category::New => &mut section.new,
            Category::Fixed => &mut section.fixed,
            Category::FixedInCandidates => &mut section.fixed_rc,
        };
        if open && list.len() < MAX_ENTRIES {
            list.push(entry);
        } else {
            let left_out = if category == Category::FixedInCandidates {
                &mut section.omitted_rc
            } else {
                &mut section.omitted
            };
            *left_out = left_out.saturating_add(1);
        }
    }
    // The cut fell in a section's own text (not in a folded commit list or between sections), so
    // what follows may have been changes.
    if cut
        && (open || dropped)
        && folded == 0
        && let Some(section) = sections.last_mut()
    {
        section.truncated = true;
    }
    sections
}

/// `text` up to `MAX_BODY_BYTES`, cut back to the end of a whole line, and whether it was cut. A
/// line cut in half could be a shorter entry that reads as complete.
fn bounded(text: &str) -> (&str, bool) {
    if text.len() <= MAX_BODY_BYTES {
        return (text, false);
    }
    let mut end = MAX_BODY_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let whole_lines = text[..end].rfind('\n').map_or(0, |at| at + 1);
    (&text[..whole_lines], true)
}

/// A markdown ATX heading: how many `#`, and its text.
fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&byte| byte == b'#').count();
    let title = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, title.trim()))
}

/// The version a section heading opens, without a leading `v`: its first word, when that is
/// `X.Y.Z` with an optional `-prerelease`/`+build` tail.
pub(super) fn version_of(title: &str) -> Option<String> {
    let word = title.split_whitespace().next()?;
    let word = word.strip_prefix('v').unwrap_or(word);
    let (core, tail) = match word.find(['-', '+']) {
        Some(at) => word.split_at(at),
        None => (word, ""),
    };
    let mut numbers = core.split('.');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    };
    let core_ok = numeric(numbers.next())
        && numeric(numbers.next())
        && numeric(numbers.next())
        && numbers.next().is_none();
    let tail_ok = tail
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'));
    (core_ok && tail_ok).then(|| word.to_owned())
}

fn category_of(title: &str) -> Option<Category> {
    if title.eq_ignore_ascii_case("new") {
        Some(Category::New)
    } else if title.eq_ignore_ascii_case("fixed") {
        Some(Category::Fixed)
    } else if title.eq_ignore_ascii_case("fixed in release candidates") {
        Some(Category::FixedInCandidates)
    } else {
        None
    }
}

/// The text of a top-level `- ` or `* ` bullet, trimmed and cut to `MAX_ENTRY_CHARS`; none for a
/// line that is not one, or an empty one.
fn bullet(line: &str) -> Option<String> {
    let text = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))?;
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(MAX_ENTRY_CHARS).collect();
    Some(if chars.next().is_some() {
        format!("{}…", kept.trim_end())
    } else {
        kept
    })
}
