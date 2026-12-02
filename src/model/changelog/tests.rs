use super::body::{
    MAX_BODY_BYTES, MAX_ENTRIES, MAX_ENTRY_CHARS, MAX_SECTIONS, Section, parse, version_of,
};
use super::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn section(version: &str, new: &[&str], fixed: &[&str]) -> Section {
    Section {
        version: version.to_owned(),
        new: new.iter().map(|&text| text.to_owned()).collect(),
        fixed: fixed.iter().map(|&text| text.to_owned()).collect(),
        ..Section::default()
    }
}

#[test]
fn a_release_body_yields_its_sections_newest_first_as_written() {
    let body = "\
## 0.6.0-rc.33 (2026-11-20)

### New

- Alpha.
* Bravo.

### Fixed

- Charlie.

## 0.6.0-rc.32 (2026-11-19)

### Fixed

- Delta.
";
    assert_eq!(
        parse(body),
        [
            section("0.6.0-rc.33", &["Alpha.", "Bravo."], &["Charlie."]),
            section("0.6.0-rc.32", &[], &["Delta."]),
        ]
    );
}

#[test]
fn the_old_commit_log_bodies_yield_nothing() {
    let body = "\
## Changes since v0.6.0-rc.31

- Pine: loop counters save an outer value only when they hide one (43b9b42)
- Alpaca SIP: make no request for a start inside the free plan's delay (14ff493)

**Full diff:** https://github.com/degenview/degenview/compare/v0.6.0-rc.31...v0.6.0-rc.32

## Downloads

| Platform | Arch | Link |
| --- | --- | --- |
";
    assert_eq!(parse(body), []);
    assert_eq!(parse(""), []);
}

#[test]
fn a_release_body_with_the_commit_list_folded_after_the_sections() {
    let body = "\
## 0.6.0-rc.33 (2026-11-20)

### New

- Alpha.

<details>
<summary>All commits</summary>

- Something internal (abc1234)
## 9.9.9 (2099-01-01)

### New

- Not a release.

</details>

**Full diff:** https://example.test

## Downloads

### New

- Not a change.
";
    assert_eq!(parse(body), [section("0.6.0-rc.33", &["Alpha."], &[])]);
}

#[test]
fn only_a_version_heading_opens_a_section_and_any_other_heading_closes_it() {
    let body = "\
### New

- Before any section.

## v0.6.0 (2026-11-22)

### new

- Lowercase heading.

### Other

- Under a heading that is not New or Fixed.

### FIXED

- Upper case heading.

# Notes

### New

- After a closing heading.

## Not a version 1.2.3

### New

- Also closed.

## 0.6 (no patch)

### New

- Two numbers are not a version.
";
    assert_eq!(
        parse(body),
        [section(
            "0.6.0",
            &["Lowercase heading."],
            &["Upper case heading."]
        )]
    );
}

#[test]
fn versions_may_carry_a_prerelease_a_build_and_a_v() {
    for (heading, version) in [
        ("## 1.2.3", Some("1.2.3")),
        ("## v1.2.3-rc.4 (2026-01-01)", Some("1.2.3-rc.4")),
        ("## 1.2.3+build.5", Some("1.2.3+build.5")),
        ("## 1.2.3.4", None),
        ("## 1.2.x", None),
        ("## 1.2.3-rc_1", None),
        ("##1.2.3", None),
        ("### 1.2.3", None),
    ] {
        let found = parse(&format!("{heading}\n\n### New\n\n- A.\n"));
        let found: Vec<_> = found.iter().map(|s| s.version.as_str()).collect();
        assert_eq!(found, version.into_iter().collect::<Vec<_>>(), "{heading}");
    }
}

#[test]
fn windows_line_endings_and_stray_spacing_are_read_the_same() {
    let body = "## 1.0.0 (2026-01-01)\r\n\r\n### New\r\n\r\n-   Spaced out.  \r\n-\r\n- \r\n  - Indented.\r\n";
    assert_eq!(parse(body), [section("1.0.0", &["Spaced out."], &[])]);
}

#[test]
fn what_is_not_a_bullet_under_a_subheading_is_ignored() {
    let body = "\
## 1.0.0

### New

Prose between the lists.
1. A numbered line.
-Not a bullet.
- A bullet.
";
    assert_eq!(parse(body), [section("1.0.0", &["A bullet."], &[])]);
}

#[test]
fn a_hostile_body_is_bounded() {
    let many_entries = format!("## 1.0.0\n\n### New\n\n{}", "- Line.\n".repeat(10_000));
    let parsed = parse(&many_entries);
    assert_eq!(parsed[0].new.len(), MAX_ENTRIES);
    assert!(parsed[0].omitted > 0);

    let long_entry = format!("## 1.0.0\n\n### New\n\n- {}\n", "é".repeat(5_000));
    let entry = &parse(&long_entry)[0].new[0];
    assert_eq!(entry.chars().count(), MAX_ENTRY_CHARS + 1);
    assert!(entry.ends_with('…'));

    let many_sections = "## 1.0.0\n\n### New\n\n- A.\n\n".repeat(1_000);
    assert_eq!(parse(&many_sections).len(), MAX_SECTIONS);

    // Text past the cap is not read at all, and a cut inside a character does not panic.
    let padding = "x".repeat(MAX_BODY_BYTES - 1);
    let late = format!("{padding}é\n## 1.0.0\n\n### New\n\n- Too late.\n");
    assert_eq!(parse(&late), []);
}

#[test]
fn entries_over_a_cap_are_counted_not_lost_silently() {
    let body = format!(
        "## 2.0.0\n\n### New\n\n{}\n### Fixed\n\n{}",
        "- Line.\n".repeat(MAX_ENTRIES + 3),
        "- Fix.\n".repeat(MAX_ENTRIES + 4),
    );
    let section = &parse(&body)[0];
    assert_eq!(
        (section.new.len(), section.fixed.len(), section.omitted),
        (MAX_ENTRIES, MAX_ENTRIES, 7)
    );
    // Within the caps nothing is left out.
    assert_eq!(parse("## 1.0.0\n\n### New\n\n- A.\n")[0].omitted, 0);
}

#[test]
fn a_section_past_the_section_cap_is_counted_in_the_last_one_kept() {
    let one = "## 1.0.0\n\n### New\n\n- A.\n\n### Fixed\n\n- B.\n\n";
    let sections = parse(&one.repeat(MAX_SECTIONS + 3));
    assert_eq!(sections.len(), MAX_SECTIONS);
    let omitted: Vec<usize> = sections.iter().map(|section| section.omitted).collect();
    assert_eq!(
        omitted[MAX_SECTIONS - 1],
        6,
        "three sections of two entries"
    );
    assert!(omitted[..MAX_SECTIONS - 1].iter().all(|&count| count == 0));

    // Text under a heading that is not a section, or after one that closes it, is not counted.
    let body = format!(
        "{}## 9.9.9\n\n### Other\n\n- Not a change.\n\n# Notes\n\n### New\n\n- Closed.\n",
        one.repeat(MAX_SECTIONS)
    );
    assert_eq!(parse(&body)[MAX_SECTIONS - 1].omitted, 0);
}

#[test]
fn the_release_candidate_fixes_subheading_is_read_into_its_own_list() {
    let body = "\
## 0.6.0-rc.2 (2026-11-20)

### New

- Alpha.

### Fixed

- Bravo.

### Fixed in release candidates

- Charlie.

### FIXED IN RELEASE CANDIDATES

- Delta.

### Fixed in release

- Not that subheading.
";
    let mut expected = section("0.6.0-rc.2", &["Alpha."], &["Bravo."]);
    expected.fixed_rc = vec!["Charlie.".to_owned(), "Delta.".to_owned()];
    assert_eq!(parse(body), [expected]);
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn versions_order_numerically_not_textually() {
    let v = version;
    assert!(v("0.10.0") > v("0.9.9"));
    assert!(v("v1.0.0") > v("0.99.99"));
    assert!(v("0.2.0-rc.1") < v("0.2.0"));
    assert!(v("0.2.0-rc1") < v("0.2.0"));
    assert_eq!(v("v0.1.0"), v("0.1.0+build5"));
    assert!(Version::parse("0.1").is_none());
    assert!(Version::parse("nightly").is_none());
    assert!(Version::parse("1.2.3.4").is_none());
}

/// The client reads remote repository state, so it shares the contract of `tools/release.sh`.
#[test]
fn versions_must_be_strict_semver() {
    for tag in [
        "vv1.0.0",
        "01.0.0",
        "1.00.0",
        "1.0.0-01",
        "+1.0.0",
        "1.0.0-",
        "1.0.0-rc..1",
        "1.0.0-rc.1+",
        "1.0.0+a..b",
        "1.0.0-rc_1",
        "1.-1.0",
        "99999999999999999999.0.0",
    ] {
        assert!(Version::parse(tag).is_none(), "{tag}");
    }
    for tag in [
        "v1.0.0",
        "V1.0.0",
        "0.0.0",
        "1.0.0-rc.1",
        "1.0.0-0.3.7",
        "1.0.0+20130313",
    ] {
        assert!(Version::parse(tag).is_some(), "{tag}");
    }
}

#[test]
fn prereleases_follow_semver_precedence() {
    let v = version;
    // Numeric parts compare as numbers: rc.10 is after rc.2.
    assert!(v("0.6.0-rc.2") < v("0.6.0-rc.10"));
    assert!(v("0.6.0-rc.10") < v("0.6.0"));
    assert!(v("0.6.0-alpha.1") < v("0.6.0-beta.1"));
    assert!(v("0.6.0-beta.9") < v("0.6.0-rc.1"));
    // A longer list wins when the shorter is its prefix, and a candidate for the next
    // version is after the current release.
    assert!(v("0.6.0-rc") < v("0.6.0-rc.1"));
    assert!(v("0.5.1") < v("0.6.0-rc.1"));
}

// MARK: The repository's own files

pub(super) fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// Panics, naming the line, unless `text` is a changelog the app can read: the heading, then
/// sections in the shape `tools/changelog.sh` writes, each of which `parse` reads on its own.
///
/// Section by section, not the whole file at once: `parse` caps a release body (`MAX_SECTIONS`,
/// `MAX_BODY_BYTES`), a limit that suits what one release carries and that the archive, which grows
/// with every release, must not be held to.
pub(super) fn assert_changelog_readable(text: &str) {
    assert!(text.starts_with("# Changelog\n"));
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut subheading = None;
    for (index, line) in text.lines().enumerate().skip(1) {
        let at = || format!("CHANGELOG.md:{}: {line}", index + 1);
        if let Some(rest) = line.strip_prefix("## ") {
            // `## <version> (<date>)`, the shape tools/changelog.sh writes.
            let (version, date) = rest.split_once(" (").unwrap_or_else(|| panic!("{}", at()));
            let version = version_of(version).unwrap_or_else(|| panic!("{}", at()));
            let date = date.strip_suffix(')').unwrap_or_else(|| panic!("{}", at()));
            let digits = |part: &str, len: usize| {
                part.len() == len && part.bytes().all(|byte| byte.is_ascii_digit())
            };
            let mut parts = date.split('-');
            assert!(
                digits(parts.next().unwrap_or(""), 4)
                    && digits(parts.next().unwrap_or(""), 2)
                    && digits(parts.next().unwrap_or(""), 2)
                    && parts.next().is_none(),
                "{}",
                at()
            );
            sections.push((version, String::new()));
            subheading = None;
        } else if matches!(
            line,
            "### New" | "### Fixed" | "### Fixed in release candidates"
        ) {
            assert!(!sections.is_empty() && subheading != Some(line), "{}", at());
            subheading = Some(line);
        } else if let Some(entry) = line.strip_prefix("- ") {
            assert!(subheading.is_some() && !entry.trim().is_empty(), "{}", at());
        } else if !line.is_empty() && !sections.is_empty() {
            panic!("{}", at());
        }
        if let Some((_, chunk)) = sections.last_mut() {
            chunk.push_str(line);
            chunk.push('\n');
        }
    }
    for (version, chunk) in &sections {
        let read = parse(chunk);
        assert!(
            matches!(read.as_slice(), [one] if one.version == *version),
            "the section for {version} is not read as one section: {read:?}"
        );
    }
}

#[test]
fn the_changelog_is_made_of_sections_the_app_can_read() {
    let text = std::fs::read_to_string(repo("CHANGELOG.md")).expect("CHANGELOG.md exists");
    assert_changelog_readable(&text);
}

#[test]
fn an_archive_longer_than_a_release_body_may_be_is_still_valid() {
    let section = |release: usize| {
        let entries: String = (0..14)
            .map(|n| format!("- Change {n} of release {release}, worded at some length.\n"))
            .collect();
        format!("## 0.6.{release} (2026-11-20)\n\n### New\n\n{entries}\n### Fixed\n\n{entries}\n")
    };
    let archive: String = std::iter::once("# Changelog\n\nIntro.\n\n".to_owned())
        .chain((0..MAX_SECTIONS + 6).rev().map(section))
        .collect();
    assert!(archive.len() > MAX_BODY_BYTES);
    assert!(
        parse(&archive).len() <= MAX_SECTIONS,
        "the display cap holds"
    );

    assert_changelog_readable(&archive);
}

/// The committed archive and CHANGELOG.md are written together: every archived version has its
/// section, with the same English.
#[test]
fn the_archive_and_the_changelog_say_the_same() {
    let archive: Value = serde_json::from_str(
        &std::fs::read_to_string(repo("release-notes.json")).expect("release-notes.json exists"),
    )
    .expect("JSON");
    let changelog = std::fs::read_to_string(repo("CHANGELOG.md")).expect("CHANGELOG.md exists");
    for version in archive["versions"].as_array().expect("versions") {
        let name = version["version"].as_str().expect("a version");
        let heading = format!("## {name} (");
        let from = changelog.find(&heading).unwrap_or_else(|| panic!("{name}"));
        let section = &changelog[from..];
        let section = &section[..section[3..]
            .find("\n## ")
            .map_or(section.len(), |at| at + 3)];
        for change in version["changes"].as_array().expect("changes") {
            let english = change["text"]["en"].as_str().expect("English");
            assert!(
                section.contains(&format!("- {english}\n")),
                "{name}: {english}"
            );
        }
    }
}

/// The changelog the repository ships and its archive list newest first, as `tools/changelog.sh`
/// reads them.
#[test]
fn the_changelog_lists_versions_newest_first() {
    let text = include_str!("../../../CHANGELOG.md");
    // Section by section: `parse` caps one release body, and the archive outgrows that.
    let versions: Vec<Version> = text
        .split("\n## ")
        .skip(1)
        .flat_map(|section| parse(&format!("## {section}")))
        .map(|section| Version::parse(&section.version).expect("a readable version"))
        .collect();
    assert_eq!(versions.len(), text.matches("\n## ").count());
    assert!(
        versions.windows(2).all(|pair| pair[0] > pair[1]),
        "CHANGELOG.md sections are not strictly newest first"
    );

    let archive: Value = serde_json::from_str(include_str!("../../../release-notes.json"))
        .expect("release-notes.json is JSON");
    let versions: Vec<Version> = archive["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|entry| Version::parse(entry["version"].as_str().expect("text")).expect("a version"))
        .collect();
    assert!(
        versions.windows(2).all(|pair| pair[0] > pair[1]),
        "release-notes.json is not strictly newest first"
    );
}

/// The committed archive is a file the app reads, so it reads as notes for its newest version.
#[test]
fn the_committed_archive_reads_as_release_notes() {
    let file = include_bytes!("../../../release-notes.json");
    let archive: Value = serde_json::from_slice(file).expect("JSON");
    if let Some(newest) = archive["versions"][0]["version"].as_str() {
        let newest = Version::parse(newest).expect("a version");
        let before = Version::parse("0.0.1").expect("a version");
        assert!(ReleaseNotes::read(file, &before, &newest).is_some());
    }
}

// MARK: Reading the notes file

fn change(kind: &str, rank: i64, english: &str) -> Value {
    json!({"kind": kind, "rank": rank, "text": {"en": english, "de": format!("de: {english}")}})
}

fn notes_file(versions: &[(&str, Vec<Value>)]) -> Vec<u8> {
    let versions: Vec<Value> = versions
        .iter()
        .map(|(version, changes)| {
            json!({"version": version, "date": "2026-11-20", "changes": changes})
        })
        .collect();
    json!({ "versions": versions }).to_string().into_bytes()
}

fn read(file: &[u8], running: &str, offered: &str) -> Option<ReleaseNotes> {
    ReleaseNotes::read(file, &version(running), &version(offered))
}

fn english(changes: &[Change]) -> Vec<&str> {
    changes
        .iter()
        .map(|change| change.text(Locale::ENGLISH))
        .collect()
}

fn titles(notes: &ReleaseNotes) -> Vec<&str> {
    notes
        .groups
        .iter()
        .map(|group| group.version.as_str())
        .collect()
}

/// Newest first, the way the release workflow writes the file.
fn series() -> Vec<u8> {
    notes_file(&[
        ("0.6.0", vec![change("new", 6, "Last minute.")]),
        (
            "0.6.0-rc.2",
            vec![
                change("new", 9, "Headline."),
                change("fixed", 4, "A fix."),
                change("fixed-rc", 10, "Candidate only."),
            ],
        ),
        (
            "0.6.0-rc.1",
            vec![
                change("new", 3, "Early minor."),
                change("new", 9, "Early headline."),
            ],
        ),
        ("0.5.1", vec![change("new", 10, "Already installed.")]),
    ])
}

#[test]
fn a_stable_build_sees_the_candidates_folded_into_the_release_they_led_to() {
    let notes = read(&series(), "0.5.1", "0.6.0").expect("notes");
    assert_eq!(titles(&notes), ["0.6.0"]);
    let group = &notes.groups[0];
    // Most important first; equal ranks, the newer version's change first.
    assert_eq!(
        english(&group.new),
        [
            "Headline.",
            "Early headline.",
            "Last minute.",
            "Early minor."
        ]
    );
    // Fixes only candidates had mean nothing to someone who never ran one.
    assert_eq!(english(&group.fixed), ["A fix."]);
    assert_eq!(group.date, Some((2026, 11, 20)));
    assert!(!notes.older_omitted);
}

#[test]
fn a_candidate_build_sees_each_version_with_the_fixes_candidates_had() {
    let notes = read(&series(), "0.6.0-rc.1", "0.6.0").expect("notes");
    assert_eq!(titles(&notes), ["0.6.0", "0.6.0-rc.2"]);
    assert_eq!(english(&notes.groups[0].new), ["Last minute."]);
    assert_eq!(
        english(&notes.groups[1].fixed),
        ["Candidate only.", "A fix."],
        "ranked with the other fixes"
    );
    assert_eq!(english(&notes.groups[1].new), ["Headline."]);
}

#[test]
fn a_stable_build_offered_only_candidates_sees_each_of_them() {
    let notes = read(&series(), "0.5.1", "0.6.0-rc.2").expect("notes");
    assert_eq!(titles(&notes), ["0.6.0-rc.2", "0.6.0-rc.1"]);
    assert_eq!(english(&notes.groups[0].fixed), ["A fix."]);
}

#[test]
fn each_stable_release_in_the_range_takes_the_candidates_before_it() {
    let file = notes_file(&[
        ("0.6.1", vec![change("fixed", 5, "Patch fix.")]),
        ("0.6.1-rc.1", vec![change("new", 5, "Patch candidate.")]),
        ("0.6.0", vec![change("new", 5, "Big.")]),
        ("0.6.0-rc.1", vec![change("new", 5, "Big candidate.")]),
    ]);
    let notes = read(&file, "0.5.1", "0.6.1").expect("notes");
    assert_eq!(titles(&notes), ["0.6.1", "0.6.0"]);
    assert_eq!(english(&notes.groups[0].new), ["Patch candidate."]);
    assert_eq!(english(&notes.groups[1].new), ["Big.", "Big candidate."]);
}

#[test]
fn a_version_with_nothing_to_say_is_still_listed() {
    let file = notes_file(&[
        ("0.6.0-rc.3", vec![]),
        ("0.6.0-rc.2", vec![change("new", 5, "Something.")]),
    ]);
    let notes = read(&file, "0.6.0-rc.1", "0.6.0-rc.3").expect("notes");
    assert_eq!(titles(&notes), ["0.6.0-rc.3", "0.6.0-rc.2"]);
    assert!(notes.groups[0].new.is_empty() && notes.groups[0].fixed.is_empty());
}

#[test]
fn a_change_reads_in_the_language_asked_for_and_in_english_otherwise() {
    let german = Locale::from_tag("de").expect("German");
    let file = notes_file(&[(
        "0.6.0-rc.2",
        vec![
            change("new", 5, "Both."),
            json!({"kind": "new", "rank": 4, "text": {"en": "English only."}}),
            json!({"kind": "new", "rank": 3, "text": {"en": "Odd.", "xx": "Unknown language.", "es": ""}}),
        ],
    )]);
    let notes = read(&file, "0.6.0-rc.1", "0.6.0-rc.2").expect("notes");
    let new = &notes.groups[0].new;
    assert_eq!(new[0].text(german), "de: Both.");
    assert_eq!(new[0].text(Locale::ENGLISH), "Both.");
    assert_eq!(new[1].text(german), "English only.");
    assert_eq!(
        new[2].text(german),
        "Odd.",
        "an empty translation is no translation"
    );
}

#[test]
fn what_cannot_be_read_costs_only_itself() {
    let file = json!({
        "versions": [
            {"version": "0.6.0-rc.3", "date": "soon", "changes": [
                {"kind": "new", "rank": 5, "text": {"en": "Kept."}},
                {"kind": "feature", "rank": 5, "text": {"en": "Unknown kind."}},
                {"kind": "new", "rank": 5, "text": {"de": "No English."}},
                {"kind": "new", "rank": 5},
                "not an object",
                {"kind": "new", "rank": 99, "text": {"en": "Ranked high."}},
                {"kind": "new", "rank": -3, "text": {"en": "Ranked low."}},
                {"kind": "new", "text": {"en": "No rank."}},
            ]},
            {"version": "nightly", "changes": [{"kind": "new", "text": {"en": "Not a version."}}]},
            "not an object",
            {"version": "0.6.0-rc.2"},
        ]
    })
    .to_string();
    let notes = read(file.as_bytes(), "0.6.0-rc.1", "0.6.0-rc.3").expect("notes");
    assert_eq!(titles(&notes), ["0.6.0-rc.3", "0.6.0-rc.2"]);
    assert_eq!(
        english(&notes.groups[0].new),
        ["Ranked high.", "Kept.", "Ranked low.", "No rank."]
    );
    assert_eq!(notes.groups[0].date, None);
}

#[test]
fn a_file_that_is_not_the_notes_of_the_offered_version_is_none() {
    let file = series();
    assert!(read(&file, "0.5.1", "0.7.0").is_none(), "no such version");
    assert!(read(b"", "0.5.1", "0.6.0").is_none());
    assert!(read(b"{\"versions\": 3}", "0.5.1", "0.6.0").is_none());
    assert!(read(b"<html>", "0.5.1", "0.6.0").is_none());
    let huge = vec![b' '; (MAX_NOTES_BYTES + 1) as usize];
    assert!(read(&huge, "0.5.1", "0.6.0").is_none());
}

#[test]
fn what_one_file_may_hold_is_bounded() {
    let flood: Vec<Value> = (0..MAX_CHANGES + 50)
        .map(|at| change("new", 5, &format!("Change {at}.")))
        .collect();
    let long = "x".repeat(MAX_TEXT_CHARS + 50);
    let mut versions: Vec<(String, Vec<Value>)> = (0..MAX_VERSIONS + 20)
        .map(|at| (format!("1.{at}.0"), vec![change("new", 5, "A.")]))
        .collect();
    versions.reverse();
    versions.push(("0.9.0".to_owned(), flood));
    versions.push(("0.8.0".to_owned(), vec![change("new", 5, &long)]));
    let versions: Vec<(&str, Vec<Value>)> = versions
        .iter()
        .map(|(version, changes)| (version.as_str(), changes.clone()))
        .collect();
    let file = notes_file(&versions);
    let notes = read(&file, "1.0.0", "1.519.0").expect("the first versions are read");
    assert!(notes.groups.len() <= MAX_VERSIONS);

    let one = notes_file(&[(
        "0.9.0",
        versions.iter().find(|v| v.0 == "0.9.0").unwrap().1.clone(),
    )]);
    let notes = read(&one, "0.8.0", "0.9.0").expect("notes");
    assert_eq!(notes.groups[0].new.len(), MAX_CHANGES);

    let one = notes_file(&[("0.8.0", vec![change("new", 5, &long)])]);
    let notes = read(&one, "0.7.0", "0.8.0").expect("notes");
    let text = notes.groups[0].new[0].text(Locale::ENGLISH);
    assert_eq!(text.chars().count(), MAX_TEXT_CHARS + 1);
    assert!(text.ends_with('\u{2026}'));
}

#[test]
fn a_text_is_one_line() {
    let file = notes_file(&[(
        "0.6.0-rc.2",
        vec![change("new", 5, "  Two\nlines\t here.  ")],
    )]);
    let notes = read(&file, "0.6.0-rc.1", "0.6.0-rc.2").expect("notes");
    assert_eq!(
        notes.groups[0].new[0].text(Locale::ENGLISH),
        "Two lines  here."
    );
}

#[test]
fn older_versions_left_out_of_the_file_are_reported_only_when_they_matter() {
    let file = |versions: &[(&str, Vec<Value>)]| {
        let mut value: Value = serde_json::from_slice(&notes_file(versions)).expect("JSON");
        value["older_omitted"] = json!(true);
        value.to_string().into_bytes()
    };
    let cut = file(&[("0.6.0-rc.3", vec![]), ("0.6.0-rc.2", vec![])]);
    // The reader's version is older than anything in the file: some versions are missing.
    assert!(
        read(&cut, "0.6.0-rc.0", "0.6.0-rc.3")
            .expect("notes")
            .older_omitted
    );
    // The reader's version is in the file: nothing is missing.
    assert!(
        !read(&cut, "0.6.0-rc.2", "0.6.0-rc.3")
            .expect("notes")
            .older_omitted
    );
}
