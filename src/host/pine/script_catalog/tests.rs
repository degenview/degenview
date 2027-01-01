use super::*;

fn names<'a>(found: &[&'a Arc<LocalScript>]) -> Vec<&'a str> {
    found.iter().map(|script| script.name.as_str()).collect()
}

#[test]
fn libraries_are_left_out_and_names_sort_ignoring_case() {
    let ctx = egui::Context::default();
    publish(
        &ctx,
        vec![
            sample("1", "zigzag", ScriptType::Indicator),
            sample("2", "Alpha", ScriptType::Strategy),
            sample("3", "helpers", ScriptType::Library),
            sample("4", "beta", ScriptType::Indicator),
        ],
    );
    let list = scripts(&ctx);
    assert_eq!(
        names(&list.iter().collect::<Vec<_>>()),
        ["Alpha", "beta", "zigzag"]
    );
}

#[test]
fn a_match_is_a_case_blind_substring_with_prefixes_first() {
    let ctx = egui::Context::default();
    publish(
        &ctx,
        vec![
            sample("1", "Bollinger Squeeze", ScriptType::Indicator),
            sample("2", "Squeeze Momentum", ScriptType::Indicator),
            sample("3", "RSI", ScriptType::Indicator),
        ],
    );
    let list = scripts(&ctx);
    assert_eq!(
        names(&matching(list.iter(), "  squeeze ")),
        ["Squeeze Momentum", "Bollinger Squeeze"]
    );
    assert_eq!(names(&matching(list.iter(), "")).len(), 3);
    assert!(matching(list.iter(), "macd").is_empty());
}

static QUEUE: work_queue::WorkQueue = work_queue::WorkQueue::new(1);

/// A scan that ended at `at`, already finished.
fn ended(at: Instant) -> Pending<Instant> {
    QUEUE.start(None, move || at)
}

/// Refreshes until the running scan is taken in, starting none.
fn take_in(catalog: &mut Catalog, library: &ScriptStore) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while catalog.scan.is_some() {
        assert!(Instant::now() < deadline, "the scan is taken in");
        catalog.refresh(library, || unreachable!("one scan at a time"));
        std::thread::yield_now();
    }
}

fn shown(catalog: &Catalog) -> Vec<&str> {
    catalog
        .scripts
        .iter()
        .map(|script| script.name.as_str())
        .collect()
}

/// A library of its own in a temporary folder, and a second store over it.
fn library(tag: &str) -> (ScriptStore, ScriptStore, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "degenview-catalog-{tag}-{}",
        ScriptStore::fresh_id()
    ));
    let open = || ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    (open(), open(), root.clone())
}

const SOURCE: &str = "//@version=6\nindicator(\"x\")\nplot(close)\n";

fn create(store: &mut ScriptStore, name: &str) -> LocalScript {
    store
        .create(name, ScriptType::Indicator, Some(SOURCE), false)
        .expect("created")
}

#[test]
fn what_the_app_changes_is_listed_without_reading_the_folder() {
    let (mut studio, view, root) = library("changes");
    let mut catalog = Catalog::default();
    let alpha = create(&mut studio, "Alpha");
    // Long enough for no second scan to be due while the test runs.
    catalog.read_at = Some(Instant::now() + Duration::from_secs(600));
    let refreshed = |catalog: &mut Catalog| {
        catalog.refresh(&view, || unreachable!("the folder was just read"));
    };
    refreshed(&mut catalog);
    assert_eq!(shown(&catalog), ["Alpha"]);
    let before = catalog.scripts.clone();
    refreshed(&mut catalog);
    assert!(Arc::ptr_eq(&before, &catalog.scripts), "nothing changed");

    let edited = SOURCE.replace("close", "open");
    studio.save(&alpha.id, &edited).expect("saved");
    refreshed(&mut catalog);
    assert_eq!(catalog.scripts[0].source, edited);

    view.star(&alpha.id, true).expect("starred");
    refreshed(&mut catalog);
    assert!(catalog.scripts[0].is_favorite);

    studio.rename(&alpha.id, "Beta").expect("renamed");
    create(&mut studio, "Gamma");
    refreshed(&mut catalog);
    assert_eq!(shown(&catalog), ["Beta", "Gamma"]);
    assert!(catalog.scripts[0].is_favorite, "the star stays");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_last_list_stays_while_the_folder_is_read() {
    let (mut studio, mut other, root) = library("scan");
    let mut catalog = Catalog::default();
    create(&mut studio, "Alpha");
    let (release, held) = std::sync::mpsc::channel::<()>();
    catalog.refresh(&other, || {
        QUEUE.start(None, move || {
            let _ = held.recv();
            Instant::now()
        })
    });
    assert_eq!(shown(&catalog), ["Alpha"]);
    assert!(!catalog.is_loading());
    catalog.refresh(&other, || unreachable!("a second scan beside the first"));

    std::fs::write(root.join("Scripts/Beta.pine"), SOURCE).expect("written outside the app");
    other.all_scripts().expect("scanned");
    release.send(()).expect("the scan waits");
    take_in(&mut catalog, &other);
    assert_eq!(shown(&catalog), ["Alpha", "Beta"]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_scan_is_as_old_as_its_end_when_it_is_taken_in() {
    let (_, view, _) = library("old");
    let mut catalog = Catalog {
        scan: Some(ended(Instant::now() - REFRESH)),
        ..Catalog::default()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut again = false;
    while !again {
        assert!(Instant::now() < deadline, "the folder is read again");
        catalog.refresh(&view, || {
            again = true;
            ended(Instant::now())
        });
        std::thread::yield_now();
    }
}

#[test]
fn a_list_is_loading_only_until_the_folder_was_first_read() {
    // Nothing reads this folder, as when it cannot be read.
    let (_, view, _) = library("unread");
    let mut catalog = Catalog::default();
    assert!(!catalog.is_loading(), "nothing is being read");
    catalog.refresh(&view, || ended(Instant::now()));
    assert!(catalog.is_loading());
    take_in(&mut catalog, &view);
    assert!(!catalog.is_loading());
    catalog.read_at = Some(Instant::now() - REFRESH);
    catalog.refresh(&view, || ended(Instant::now()));
    assert!(!catalog.is_loading(), "an empty list does not blink");
}
