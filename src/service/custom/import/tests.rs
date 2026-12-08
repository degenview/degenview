use super::*;
use crate::service::custom::tests::{Scratch, flow_source};
use degenview_data_core::{MemoryStore, ObservationStore, Range, SymbolDefinition};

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

    let Connector::File { path, .. } = &mut source.connector else {
        unreachable!("a file source");
    };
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

#[test]
fn what_a_series_no_longer_keeps_is_neither_written_nor_left() {
    let day = 86_400_000;
    let today = crate::clock::now_ms() / day * day;
    let line = |days_ago: i64| {
        let time = crate::model::portfolio::csv::format_iso8601(today - days_ago * day);
        format!("{time},{days_ago}\n")
    };
    let file = Scratch::new(&format!("t,p\n{}{}{}", line(40), line(20), line(1)));
    let (source, mut series) = flow_source("IMPORT_KEEP", file.path(), false);
    let store = MemoryStore::new();
    let read = |series: &SymbolDefinition| {
        let all = std::slice::from_ref(series);
        super::file(&source, all, &store, Tail::Row, &Gate::default()).unwrap()
    };
    series.retention_days = Some(30);
    assert_eq!(read(&series).inserted, 2);
    // A shorter limit removes what was kept under the longer one.
    series.retention_days = Some(7);
    assert_eq!(read(&series).inserted, 0);
    assert_eq!(store.read(&series.code, Range::default()).unwrap().len(), 1);
    let revision = store.revision(&series.code).unwrap();
    read(&series);
    assert_eq!(store.revision(&series.code).unwrap(), revision);
}

/// Two prices a day apart.
fn parquet_file() -> Vec<u8> {
    use parquet::data_type::{DoubleType, Int64Type};
    use parquet::file::writer::SerializedFileWriter;
    use parquet::schema::parser::parse_message_type;

    let schema =
        "message prices { required int64 t (TIMESTAMP(MILLIS, true)); required double p; }";
    let schema = std::sync::Arc::new(parse_message_type(schema).unwrap());
    let mut bytes = Vec::new();
    let mut writer = SerializedFileWriter::new(&mut bytes, schema, Default::default()).unwrap();
    let mut group = writer.next_row_group().unwrap();
    let mut times = group.next_column().unwrap().unwrap();
    times
        .typed::<Int64Type>()
        .write_batch(&[1_709_596_800_000, 1_709_683_200_000], None, None)
        .unwrap();
    times.close().unwrap();
    let mut prices = group.next_column().unwrap().unwrap();
    prices
        .typed::<DoubleType>()
        .write_batch(&[1.5, 2.5], None, None)
        .unwrap();
    prices.close().unwrap();
    group.close().unwrap();
    writer.close().unwrap();
    bytes
}

#[test]
fn a_parquet_file_is_read_from_disk() {
    let file = Scratch::new("");
    std::fs::write(file.path(), parquet_file()).unwrap();
    let (mut source, series) = flow_source("IMPORT_PARQUET", file.path(), false);
    let Connector::File { format, .. } = &mut source.connector else {
        unreachable!("a file source");
    };
    *format = Format::Parquet;
    let store = MemoryStore::new();
    let list = std::slice::from_ref(&series);
    // A file being written is read the same way: it is whole or it is refused.
    let read = super::file(&source, list, &store, Tail::Unfinished, &Gate::default()).unwrap();
    assert_eq!((read.report.accepted, read.inserted), (2, 2));
    std::fs::write(file.path(), &parquet_file()[..20]).unwrap();
    let half = super::file(&source, list, &store, Tail::Row, &Gate::default());
    assert!(matches!(half, Err(ImportError::Ingest(_))), "{half:?}");
    assert_eq!(store.read(&series.code, Range::default()).unwrap().len(), 2);
}
