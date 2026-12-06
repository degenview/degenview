//! `tools/changelog.sh`, run for real: what it accepts, what a release writes, and what the release
//! page says to people and to the apps that read it. The script is the only validator of the
//! fragment format, so these tests run it rather than restating its rules.

use super::body::parse;
use super::tests::{assert_changelog_readable, repo};
use crate::i18n::Locale;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The languages the app has besides English.
fn translated() -> Vec<Locale> {
    Locale::all()
        .filter(|locale| locale.is_natural() && *locale != Locale::ENGLISH)
        .collect()
}

/// A change written in every language: the English as given, the others tagged with theirs.
fn change(kind: &str, rank: u8, english: &str) -> Value {
    let mut text = serde_json::Map::new();
    text.insert("en".to_owned(), json!(english));
    for locale in translated() {
        text.insert(
            locale.tag().to_owned(),
            json!(format!("[{}] {english}", locale.tag())),
        );
    }
    json!({ "kind": kind, "rank": rank, "text": text })
}

fn fragment(changes: &[Value]) -> String {
    serde_json::to_string_pretty(changes).expect("JSON")
}

/// The names of the languages' entries in a change.
fn english_of(changes: &Value) -> Vec<&str> {
    changes
        .as_array()
        .expect("a list")
        .iter()
        .map(|change| change["text"]["en"].as_str().expect("English"))
        .collect()
}

#[derive(Debug)]
struct Run {
    success: bool,
    stdout: String,
    stderr: String,
}

fn run_script(script: &Path, args: &[&str]) -> Run {
    let output = std::process::Command::new("sh")
        .arg(script)
        .args(args)
        .env_remove("GITHUB_REPOSITORY")
        .output()
        .expect("sh runs");
    Run {
        success: output.status.success(),
        stdout: String::from_utf8(output.stdout).expect("text"),
        stderr: String::from_utf8(output.stderr).expect("text"),
    }
}

/// A scratch tree holding a copy of `tools/changelog.sh`, the catalogs it takes the languages from,
/// an empty archive and the given files, so the script, which works on the tree around it, never
/// touches the repository's own.
struct Tree {
    root: PathBuf,
}

impl Tree {
    fn new(files: &[(&str, &str)]) -> Self {
        // Tests run in parallel, so each tree is its own.
        static TREES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "degenview-changelog-{}-{}",
            std::process::id(),
            TREES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let tree = Self { root };
        for path in ["tools", "assets/locales", "changes"] {
            std::fs::create_dir_all(tree.root.join(path)).expect("scratch tree");
        }
        let copy = |path: &str| {
            std::fs::copy(repo(path), tree.root.join(path)).expect("file copied");
        };
        copy("tools/changelog.sh");
        for locale in translated() {
            copy(&format!("assets/locales/{}.po", locale.tag()));
        }
        tree.write("release-notes.json", "{\"versions\": []}\n");
        tree.write("CHANGELOG.md", "# Changelog\n\nIntro.\n");
        for (path, text) in files {
            tree.write(path, text);
        }
        tree
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().expect("a file in the tree")).expect("dir");
        std::fs::write(path, text).expect("file written");
    }

    fn run(&self, args: &[&str]) -> Run {
        run_script(&self.root.join("tools/changelog.sh"), args)
    }

    /// Runs the script and panics, with everything it said, unless it succeeded.
    fn output_of(&self, args: &[&str]) -> String {
        let run = self.run(args);
        assert!(run.success, "{run:?}");
        run.stdout
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).expect("file exists")
    }

    fn json(&self, path: &str) -> Value {
        serde_json::from_str(&self.read(path)).expect("JSON")
    }

    /// Releases `changes` as `version`, as `tools/release.sh` does.
    fn release(&self, version: &str, changes: &[Value]) {
        let fragment_path = self.root.join("changes/release.json");
        if !changes.is_empty() {
            self.write("changes/release.json", &fragment(changes));
        }
        self.output_of(&["insert", version, "2026-11-20"]);
        let _ = std::fs::remove_file(fragment_path);
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// What the script says to a tree with these fragments, as (success, stderr).
fn checked(files: &[(&str, &str)]) -> (bool, String) {
    let run = Tree::new(files).run(&["check"]);
    assert!(run.stdout.is_empty(), "`check` prints nothing: {run:?}");
    (run.success, run.stderr)
}

#[test]
fn every_pending_fragment_passes_the_script() {
    // `check` only reads, so this runs on the repository itself.
    let run = run_script(&repo("tools/changelog.sh"), &["check"]);
    assert!(run.success, "{}", run.stderr);
    assert!(run.stdout.is_empty(), "{run:?}");
}

#[test]
fn a_well_formed_fragment_passes() {
    let one = fragment(&[change("new", 10, "A."), change("fixed", 0, "B.")]);
    let two = fragment(&[change("fixed-rc", 5, "C.")]);
    let (success, stderr) = checked(&[
        ("changes/one.json", &one),
        ("changes/two.json", &two),
        ("changes/README.md", "Not a fragment.\n"),
    ]);
    assert!(success, "{stderr}");
}

#[test]
fn every_fault_in_a_change_is_named_with_its_place() {
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut one = change("new", 5, "A.");
        edit(&mut one);
        fragment(&[one])
    };
    let long = "x".repeat(401);
    let cases = [
        (with(&|c| c["kind"] = json!("feature")), "`kind` must be"),
        (with(&|c| c["rank"] = json!(11)), "`rank` must be"),
        (with(&|c| c["rank"] = json!(-1)), "`rank` must be"),
        (with(&|c| c["rank"] = json!(2.5)), "`rank` must be"),
        (with(&|c| c["rank"] = json!("5")), "`rank` must be"),
        (with(&|c| c["note"] = json!("x")), "unknown key `note`"),
        (with(&|c| c["text"] = json!("A.")), "`text` must be"),
        (
            with(&|c| {
                c["text"].as_object_mut().unwrap().remove("de");
            }),
            "`text.de` is missing",
        ),
        (
            with(&|c| c["text"]["fr"] = json!("A.")),
            "`text.fr` is not a language",
        ),
        (with(&|c| c["text"]["ru"] = json!("")), "`text.ru` is empty"),
        (
            with(&|c| c["text"]["en"] = json!("A. ")),
            "`text.en` starts or ends with a space",
        ),
        (
            with(&|c| c["text"]["zh"] = json!("A\nB")),
            "`text.zh` must be one line",
        ),
        (
            with(&|c| c["text"]["es"] = json!("A --> B")),
            "`text.es` cannot contain",
        ),
        (
            with(&|c| c["text"]["en"] = json!("A <details> B")),
            "`text.en` cannot contain",
        ),
        (with(&|c| c["text"]["en"] = json!(long)), "longer than 400"),
    ];
    for (text, problem) in cases {
        let (success, stderr) = checked(&[("changes/one.json", &text)]);
        assert!(!success, "{problem}");
        assert!(
            stderr.starts_with("error: changes/one.json: change 1: ") && stderr.contains(problem),
            "{problem}: {stderr}"
        );
    }
}

#[test]
fn a_file_that_is_not_a_list_of_changes_is_refused() {
    for text in ["", "{}", "[]", "[] []", "[{\"kind\": ", "new: A.\n"] {
        let (success, stderr) = checked(&[("changes/one.json", text)]);
        assert!(!success, "{text:?}");
        assert!(
            stderr.starts_with("error: changes/one.json: "),
            "{text:?}: {stderr}"
        );
    }
}

#[test]
fn a_leftover_markdown_fragment_and_a_bad_name_are_refused() {
    let (success, stderr) = checked(&[("changes/one.md", "new: A.\n")]);
    assert!(!success);
    assert!(
        stderr.contains("a fragment is a .json file now"),
        "{stderr}"
    );

    let text = fragment(&[change("new", 1, "A.")]);
    for name in ["Bad_Name.json", "-leading.json", "two words.json"] {
        let path = format!("changes/{name}");
        let (success, stderr) = checked(&[(path.as_str(), &text)]);
        assert!(!success, "{name}");
        assert!(
            stderr.starts_with(&format!("error: {path}: a fragment is named like its slug")),
            "{name}: {stderr}"
        );
    }
}

#[test]
fn the_same_change_twice_is_refused_naming_both() {
    let one = fragment(&[change("new", 5, "Same words."), change("fixed", 5, "B.")]);
    let two = fragment(&[change("fixed", 1, "Same words.")]);
    let (success, stderr) = checked(&[("changes/one.json", &one), ("changes/two.json", &two)]);
    assert!(!success);
    assert_eq!(
        stderr,
        "error: changes/two.json: change 1: the same change as changes/one.json: change 1\n"
    );
}

/// Most important first, in the section, the archive and what the older apps read; equal ranks keep
/// the order of the fragments.
#[test]
fn a_release_writes_both_files_by_rank() {
    let one = fragment(&[
        change("fixed", 2, "Small fix."),
        change("new", 3, "Minor."),
        change("new", 7, "First of its rank."),
    ]);
    let two = fragment(&[
        change("new", 9, "Major."),
        change("new", 7, "Second of its rank."),
        change("fixed-rc", 4, "Candidate fix."),
        change("fixed", 8, "Big fix."),
    ]);
    let tree = Tree::new(&[("changes/one.json", &one), ("changes/two.json", &two)]);
    let new = [
        "Major.",
        "First of its rank.",
        "Second of its rank.",
        "Minor.",
    ];
    let fixed = ["Big fix.", "Small fix."];

    let rendered = tree.output_of(&["render", "v0.7.0-rc.1", "2026-11-20"]);
    let sections = parse(&rendered);
    assert_eq!(sections.len(), 1, "{rendered}");
    assert_eq!(sections[0].version, "0.7.0-rc.1");
    assert_eq!(sections[0].new, new);
    assert_eq!(sections[0].fixed, fixed);
    assert_eq!(sections[0].fixed_rc, ["Candidate fix."]);

    tree.output_of(&["insert", "0.7.0-rc.1", "2026-11-20"]);
    assert_changelog_readable(&tree.read("CHANGELOG.md"));
    let archive = tree.json("release-notes.json");
    assert_eq!(archive["versions"][0]["version"], "0.7.0-rc.1");
    assert_eq!(archive["versions"][0]["date"], "2026-11-20");
    assert_eq!(
        english_of(&archive["versions"][0]["changes"]),
        [
            "Major.",
            "Big fix.",
            "First of its rank.",
            "Second of its rank.",
            "Candidate fix.",
            "Minor.",
            "Small fix."
        ]
    );

    // A second release with nothing to say goes on top, and neither file takes a version twice.
    std::fs::remove_file(tree.root.join("changes/one.json")).unwrap();
    std::fs::remove_file(tree.root.join("changes/two.json")).unwrap();
    tree.output_of(&["insert", "0.7.0-rc.2", "2026-11-21"]);
    let archive = tree.json("release-notes.json");
    assert_eq!(archive["versions"][0]["version"], "0.7.0-rc.2");
    assert_eq!(archive["versions"][0]["changes"], json!([]));
    assert_eq!(archive["versions"][1]["version"], "0.7.0-rc.1");

    let before = (tree.read("CHANGELOG.md"), tree.read("release-notes.json"));
    let again = tree.run(&["insert", "0.7.0-rc.1", "2026-11-22"]);
    assert!(!again.success, "{again:?}");
    assert_eq!(
        (tree.read("CHANGELOG.md"), tree.read("release-notes.json")),
        before
    );
}

/// The block of one language in a release body, between its summary and the end of the block.
fn block(body: &str, locale: Locale) -> &str {
    let opening = format!("<details>\n<summary>{}</summary>\n", locale.native_name());
    let from = body
        .find(&opening)
        .unwrap_or_else(|| panic!("{opening}{body}"))
        + opening.len();
    let len = body[from..].find("\n</details>").expect("the block closes");
    &body[from..from + len]
}

#[test]
fn a_candidates_page_has_its_section_and_a_folded_block_per_language() {
    let tree = Tree::new(&[]);
    tree.release("0.6.0-rc.1", &[change("new", 5, "Old.")]);
    tree.release(
        "0.6.0-rc.2",
        &[
            change("new", 5, "A feature."),
            change("fixed", 1, "A fix."),
            change("fixed-rc", 9, "A candidate fix."),
        ],
    );
    let body = tree.output_of(&["notes", "v0.6.0-rc.2", "v0.6.0-rc.1"]);

    // Apps up to rc.41 read the English section and skip what is folded.
    let read = parse(&body);
    assert_eq!(read.len(), 1, "{body}");
    assert_eq!(read[0].new, ["A feature."]);
    assert_eq!(read[0].fixed, ["A fix."]);
    assert_eq!(read[0].fixed_rc, ["A candidate fix."]);

    for locale in translated() {
        let tag = locale.tag();
        let block = block(&body, locale);
        assert!(block.contains(&format!("- [{tag}] A feature.")), "{block}");
        // Candidate fixes are fixes here, by rank.
        let candidate = block.find(&format!("[{tag}] A candidate fix."));
        let fix = block.find(&format!("[{tag}] A fix."));
        assert!(candidate.is_some() && candidate < fix, "{block}");
        assert!(!block.contains("Old."), "{block}");
    }
    let german = block(&body, Locale::from_tag("de").expect("German"));
    assert!(
        german.contains("### Neu") && german.contains("### Behoben"),
        "{german}"
    );
    assert!(!body.contains("<details open"), "folded: {body}");
}

#[test]
fn a_stable_page_lists_everything_since_the_previous_stable_by_rank() {
    let tree = Tree::new(&[]);
    tree.release("0.5.0", &[change("new", 10, "Before.")]);
    tree.release(
        "0.6.0-rc.1",
        &[
            change("new", 3, "Early minor."),
            change("fixed-rc", 10, "Candidate only."),
        ],
    );
    tree.release(
        "0.6.0-rc.2",
        &[change("new", 9, "Headline."), change("fixed", 4, "A fix.")],
    );
    tree.release("0.6.0", &[change("new", 6, "Last minute.")]);
    let body = tree.output_of(&["notes", "v0.6.0", "v0.5.0"]);

    // An app up to rc.41 reads only this release's own section: it merges the candidates' own
    // pages with it, so anything more would be listed twice.
    let read = parse(&body);
    assert_eq!(read.len(), 1, "{body}");
    assert_eq!(read[0].version, "0.6.0");
    assert_eq!(read[0].new, ["Last minute."]);
    assert!(body.starts_with("<!--"), "{body}");

    let shown = &body[body.find("-->").expect("the comment closes")..];
    assert!(shown.contains("# Changes since 0.5.0\n"), "{shown}");
    let english = &shown[..shown.find("<details>").expect("translations")];
    let at = |text: &str| {
        english
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {body}"))
    };
    assert!(at("- Headline.") < at("- Last minute."));
    assert!(at("- Last minute.") < at("- Early minor."));
    assert!(at("- Early minor.") < at("### Fixed"));
    assert!(!english.contains("Before.") && !english.contains("Candidate only."));

    for locale in translated() {
        let block = block(&body, locale);
        assert!(
            block.contains("Headline.") && block.contains("Early minor."),
            "{block}"
        );
        assert!(!block.contains("Candidate only."), "{block}");
    }
}

/// 0.6.0's candidates up to rc.41 are only in CHANGELOG.md: English, without ranks.
#[test]
fn a_stable_page_ends_with_the_changes_made_before_the_archive() {
    let tree = Tree::new(&[(
        "CHANGELOG.md",
        "# Changelog\n\n## 0.6.0-rc.1 (2026-11-01)\n\n### New\n\n- Unranked.\n\n\
         ### Fixed\n\n- Unranked fix.\n\n### Fixed in release candidates\n\n- Unranked rc.\n\n\
         ## 0.5.0 (2026-10-01)\n\n### New\n\n- Before.\n",
    )]);
    tree.release("0.6.0-rc.2", &[change("new", 0, "Ranked.")]);
    tree.release("0.6.0", &[]);
    let body = tree.output_of(&["notes", "v0.6.0", "v0.5.0"]);
    let shown = &body[body.find("# Changes").expect("the list")..];
    let english = &shown[..shown.find("<details>").expect("translations")];
    assert!(
        english.find("- Ranked.") < english.find("- Unranked."),
        "{english}"
    );
    assert!(english.contains("- Unranked fix."), "{english}");
    assert!(!english.contains("Unranked rc.") && !english.contains("Before."));
    // They have no translation.
    for locale in translated() {
        assert!(!block(&body, locale).contains("Unranked"));
    }
}

#[test]
fn a_page_stays_within_githubs_limit_by_dropping_the_least_important() {
    let tree = Tree::new(&[]);
    let padding = "word ".repeat(60);
    let changes: Vec<Value> = (0..600)
        .map(|at| {
            change(
                "new",
                (at % 11) as u8,
                &format!("Change {at} {padding}end."),
            )
        })
        .collect();
    tree.release("0.6.0-rc.1", &changes);
    tree.release("0.6.0", &[]);
    let body = tree.output_of(&["notes", "v0.6.0", "v0.5.0"]);
    assert!(body.chars().count() < 120_000, "{}", body.chars().count());
    assert!(body.contains("more changes in [CHANGELOG.md](https://github.com/degenview/degenview/blob/v0.6.0/CHANGELOG.md)."));
    assert!(body.contains("DegenView-v0.6.0-notes.json) (+"));
    // The most important survive: rank 10 is all there, rank 0 is not.
    assert!(body.contains("- Change 10 word"));
    assert!(!body.contains("- Change 0 word"));
}

#[test]
fn the_asset_holds_every_version_up_to_its_own() {
    let tree = Tree::new(&[]);
    tree.release("0.6.0-rc.1", &[change("new", 5, "One.")]);
    tree.release("0.6.0-rc.2", &[change("new", 5, "Two.")]);
    tree.release("0.6.0-rc.3", &[change("new", 5, "Three.")]);
    let asset: Value =
        serde_json::from_str(&tree.output_of(&["asset", "v0.6.0-rc.2"])).expect("JSON");
    let versions: Vec<_> = asset["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|version| version["version"].as_str().unwrap())
        .collect();
    assert_eq!(versions, ["0.6.0-rc.2", "0.6.0-rc.1"]);
    assert!(asset.get("older_omitted").is_none());
    assert!(!tree.run(&["asset", "v0.7.0"]).success, "no such entry");
}

#[test]
fn the_asset_leaves_out_the_oldest_versions_past_its_limit() {
    let long = "x".repeat(4_000);
    let versions: Vec<Value> = (0..400)
        .rev()
        .map(|at| {
            json!({"version": format!("0.6.{at}"), "date": "2026-11-20",
                   "changes": [change("new", 1, &long)]})
        })
        .collect();
    let archive = json!({ "versions": versions }).to_string();
    let tree = Tree::new(&[("release-notes.json", &archive)]);
    let text = tree.output_of(&["asset", "v0.6.399"]);
    assert!(text.len() <= 1_048_576 + 1, "{}", text.len());
    let asset: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(asset["older_omitted"], true);
    assert_eq!(asset["versions"][0]["version"], "0.6.399");
    assert!(asset["versions"].as_array().unwrap().len() < 400);
}

/// The script names each language over its block of the release page and takes the languages from
/// the catalogs; both must follow the app's list.
#[test]
fn the_script_knows_every_language_of_the_app() {
    let tree = Tree::new(&[]);
    tree.release("0.6.0-rc.1", &[change("new", 5, "A.")]);
    let body = tree.output_of(&["notes", "v0.6.0-rc.1"]);
    assert_eq!(body.matches("<details>").count(), translated().len());
    for locale in translated() {
        block(&body, locale);
    }
    let catalogs = std::fs::read_dir(repo("assets/locales"))
        .expect("catalogs")
        .filter(|entry| {
            let path = entry.as_ref().expect("entry").path();
            path.extension().is_some_and(|extension| extension == "po")
        })
        .count();
    assert_eq!(catalogs, translated().len());
}
