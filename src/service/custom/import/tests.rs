use super::*;
use crate::service::custom::tests::{Scratch, flow_source};
use degenview_data_core::{MemoryStore, Range};

#[test]
fn a_file_is_read_in_and_read_again_without_repeating() {
    let file = Scratch::new("t,p\n2024-03-05,1\n2024-03-06,2\n2024-03-07,3");
    let (source, series) = flow_source("IMPORT_FLOW", file.path(), false);
    let store = MemoryStore::new();
    let read = |tail| {
        super::file(
            &source,
            std::slice::from_ref(&series),
            &store,
            tail,
            &Gate::default(),
        )
        .unwrap()
    };
    // Half a line is left for later when the file is still being written.
    let first = read(Tail::Unfinished);
    assert_eq!((first.report.accepted, first.inserted), (2, 2));
    let whole = read(Tail::Row);
    assert_eq!((whole.report.accepted, whole.inserted), (3, 1));
    file.write("t,p\n2024-03-05,9\n");
    let corrected = read(Tail::Row);
    assert_eq!((corrected.inserted, corrected.replaced), (0, 1));
    // Reading adds and corrects; it removes nothing.
    assert_eq!(store.read(&series.code, Range::default()).unwrap().len(), 3);
}

#[test]
fn a_stopped_reading_writes_nothing_and_only_files_are_read() {
    let file = Scratch::new("t,p\n2024-03-05,1\n");
    let (mut source, series) = flow_source("IMPORT_STOPPED", file.path(), false);
    let store = MemoryStore::new();
    let gate = Gate::default();
    gate.close();
    let series_list = std::slice::from_ref(&series);
    let stopped = super::file(&source, series_list, &store, Tail::Row, &gate);
    assert!(matches!(stopped, Err(ImportError::Stopped)));
    assert!(
        store
            .read(&series.code, Range::default())
            .unwrap()
            .is_empty()
    );

    let Connector::File { path, .. } = &mut source.connector;
    *path = std::env::temp_dir().to_string_lossy().into_owned();
    let folder = super::file(&source, series_list, &store, Tail::Row, &Gate::default());
    assert!(matches!(folder, Err(ImportError::NotAFile)));
}

#[test]
fn a_sample_says_whether_it_is_all_of_the_file() {
    let file = Scratch::new("12345");
    assert_eq!(sample(file.path(), 5).unwrap(), (b"12345".to_vec(), true));
    assert_eq!(sample(file.path(), 4).unwrap(), (b"1234".to_vec(), false));
}
