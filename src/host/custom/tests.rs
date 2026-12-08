use super::*;
use crate::service::custom::tests::Scratch;

#[test]
fn a_file_is_looked_at_whole_or_in_part() {
    let file = Scratch::new("time,price\n2024-03-05,1\n");
    let (path, found) = look_at(file.path()).unwrap().unwrap();
    assert_eq!(path, file.path());
    assert_eq!(found.columns, ["time", "price"]);

    // A document longer than the sample is read whole.
    let rows: Vec<String> = (0..60_000)
        .map(|n| format!("{{\"t\":{},\"price\":1}}", 1_700_000_000 + n))
        .collect();
    file.write(&format!("[{}]", rows.join(",\n ")));
    let (_, found) = look_at(file.path()).unwrap().unwrap();
    // The keys of a JSON object come in alphabetical order.
    assert_eq!(found.columns, ["price", "t"]);

    file.write("");
    assert!(look_at(file.path()).is_err());
}

#[test]
fn a_setup_keeps_a_sources_codes_to_change_it_and_new_ones_to_copy_it() {
    let file = Scratch::new("time,price\n2024-03-05,1\n2024-03-06,2\n");
    let path = file.path().to_string_lossy().into_owned();
    let store = Store::open_in_memory().unwrap();
    let (_, found) = look_at(file.path()).unwrap().unwrap();
    let first = draft(&store, &path, found.clone(), None);
    let (source, series) = first.build("one").unwrap();
    let code = series[0].code.clone();
    let _ = catalog::save(&store, source, series).unwrap();
    let (source, series) = held(&store, "one").unwrap();

    let mut from = From {
        setup: Setup::of(&source, &series),
        reuse: Reuse::Edit,
        editing: Some(source.clone()),
    };
    let changed = draft(&store, &path, found.clone(), Some(&from));
    let (next, kept) = changed.build("one").unwrap();
    assert_eq!(kept[0].code, code);
    assert_eq!(next.mapping, source.mapping);
    assert!(!changed.rereads(&source, &from.setup));

    from.reuse = Reuse::Copy;
    from.editing = None;
    let (_, copied) = draft(&store, &path, found, Some(&from))
        .build("two")
        .unwrap();
    assert_ne!(copied[0].code, code);
}

#[test]
fn a_file_that_is_no_setup_is_refused() {
    let file = Scratch::new("{\"version\": 99}");
    assert!(read_setup(file.path()).unwrap_err().contains("newer"));
    file.write("time,price\n");
    assert!(
        read_setup(file.path())
            .unwrap_err()
            .contains("not a saved setup")
    );
}
