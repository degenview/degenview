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

/// A scan that finds `found`, already finished.
fn finished(found: Option<Vec<LocalScript>>, at: Instant) -> Pending<Scan> {
    let (done, wait) = std::sync::mpsc::channel();
    let scan = QUEUE.start(None, move || {
        let _ = done.send(());
        Scan {
            at,
            ..Scan::of(found)
        }
    });
    wait.recv().expect("the scan runs");
    scan
}

/// Refreshes until the running scan is taken in, starting none.
fn take_in(catalog: &mut Catalog) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while catalog.scan.is_some() {
        assert!(Instant::now() < deadline, "the scan is taken in");
        catalog.refresh(|| unreachable!("one scan at a time"));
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

fn stale() -> Instant {
    Instant::now() - REFRESH
}

fn read_long_ago(found: Vec<LocalScript>) -> Scan {
    Scan {
        at: stale(),
        ..Scan::of(Some(found))
    }
}

#[test]
fn the_last_list_stays_while_the_folder_is_read_and_when_it_cannot_be() {
    let mut catalog = Catalog::default();
    catalog.take(read_long_ago(vec![sample(
        "1",
        "Alpha",
        ScriptType::Indicator,
    )]));
    let (release, held) = std::sync::mpsc::channel::<()>();
    catalog.refresh(|| {
        QUEUE.start(None, move || {
            let _ = held.recv();
            Scan::of(Some(vec![sample("2", "Beta", ScriptType::Indicator)]))
        })
    });
    assert_eq!(shown(&catalog), ["Alpha"], "nothing blinks while it reads");
    catalog.refresh(|| unreachable!("a second scan beside the first"));
    release.send(()).unwrap();
    take_in(&mut catalog);
    assert_eq!(shown(&catalog), ["Beta"]);
    catalog.refresh(|| unreachable!("the list is fresh"));

    catalog.read_at = Some(stale());
    catalog.refresh(|| finished(None, Instant::now()));
    take_in(&mut catalog);
    assert_eq!(shown(&catalog), ["Beta"]);
    catalog.refresh(|| unreachable!("a failed read is not repeated at once"));
}

#[test]
fn a_scan_nobody_waited_for_is_shown_and_read_again() {
    let mut catalog = Catalog::default();
    let found = vec![sample("1", "Alpha", ScriptType::Indicator)];
    catalog.scan = Some(finished(Some(found), stale()));
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut again = false;
    while !again {
        assert!(Instant::now() < deadline, "the folder is read again");
        catalog.refresh(|| {
            again = true;
            finished(None, Instant::now())
        });
        std::thread::yield_now();
    }
    assert_eq!(shown(&catalog), ["Alpha"]);
}

#[test]
fn a_star_is_not_undone_by_a_scan_that_began_before_it() {
    let mut catalog = Catalog::default();
    let before = sample("1", "Alpha", ScriptType::Indicator);
    catalog.take(read_long_ago(vec![before.clone()]));
    catalog.refresh(|| finished(Some(vec![before]), Instant::now()));
    catalog.star("1", true);
    catalog.refresh(|| unreachable!("the list is fresh"));
    assert!(catalog.scripts[0].is_favorite);
}

#[test]
fn an_empty_list_is_loading_only_until_the_folder_was_read() {
    let mut catalog = Catalog::default();
    assert!(!catalog.is_loading(), "nothing is being read");
    catalog.refresh(|| finished(None, Instant::now()));
    assert!(catalog.is_loading());
    take_in(&mut catalog);
    assert!(!catalog.is_loading(), "an unreadable folder lists nothing");
    catalog.take(read_long_ago(vec![sample(
        "1",
        "Alpha",
        ScriptType::Indicator,
    )]));
    catalog.refresh(|| finished(None, Instant::now()));
    assert!(!catalog.is_loading(), "the last list is up");
}
