//! Rows of a document table this version cannot read: a newer version wrote them, or something
//! outside the app damaged them. A collection written back as a whole is refused while it holds one
//! ([`Store::replace_documents`]), which is right where the user edits that collection. Where the
//! other rows have to go on being saved, as the open tabs do, the unread ones are left in the table
//! as they are, in their place ([`Store::replace_documents_around`]).

use super::{Document, Store, Writer, restore_kept};
use rusqlite::types::ValueRef;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeSet;
use std::fmt;

/// A row that was passed over. It stays in the table; this only names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnreadRow {
    /// SQLite's number for the row, which every row has.
    rowid: i64,
    /// The row's key; `None` when it has none, which SQLite allows, or one that is no text.
    pub key: Option<String>,
    /// Its place among the table's rows, from 0.
    pub place: usize,
    pub fault: Fault,
}

impl UnreadRow {
    /// What to call the row: its key, or its number when it has none.
    pub fn name(&self) -> String {
        self.key
            .clone()
            .unwrap_or_else(|| format!("row number {}", self.rowid))
    }
}

/// Why a row was not read. Says nothing of what the row holds, so it can be logged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    /// It is no JSON, or no text at all.
    Malformed,
    /// It is JSON, of something this version does not know.
    Unexpected,
    /// It reads, and names an id that is not its key, or is another row's: two rows would be one
    /// document.
    Misfiled,
}

impl Fault {
    fn of(error: &serde_json::Error) -> Self {
        if error.is_data() {
            Self::Unexpected
        } else {
            Self::Malformed
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Malformed => "malformed JSON",
            Self::Unexpected => "unexpected data",
            Self::Misfiled => "an id that is not its own",
        })
    }
}

/// Where `count` documents go among `unread` rows that keep their places: the documents'
/// positions in order, then the rows'. A row whose place is past the end is the last.
pub(super) fn positions(count: usize, unread: &[UnreadRow]) -> (Vec<i64>, Vec<i64>) {
    let mut order: Vec<Option<usize>> = vec![None; count];
    for (index, row) in unread.iter().enumerate() {
        order.insert(row.place.min(order.len()), Some(index));
    }
    let mut documents = Vec::with_capacity(count);
    let mut rows = vec![0; unread.len()];
    for (position, slot) in order.into_iter().enumerate() {
        match slot {
            None => documents.push(position as i64),
            Some(index) => rows[index] = position as i64,
        }
    }
    (documents, rows)
}

impl Store {
    /// The documents of `table` in order, and the rows among them that cannot be read. An error is
    /// the database's: what the table holds is not known then, and must not be written over.
    ///
    /// A document in a row without a key is read like any other, so that saving gives it its key.
    pub fn documents_and_unread<T: DeserializeOwned + Document>(
        &self,
        table: &str,
    ) -> rusqlite::Result<(Vec<T>, Vec<UnreadRow>)> {
        let kept = self.kept_of(table);
        let decode = |payload: &str| -> serde_json::Result<T> {
            let Some(kept) = &kept else {
                return serde_json::from_str(payload);
            };
            let mut row: serde_json::Value = serde_json::from_str(payload)?;
            restore_kept(kept, std::slice::from_mut(&mut row));
            serde_json::from_value(row)
        };
        // Bytes, or text that is no UTF-8, cost only their own row.
        let text = |value: ValueRef<'_>| value.as_str().ok().map(str::to_owned);
        let mut statement = self.connection.prepare(&format!(
            "SELECT rowid, id, payload FROM {table} ORDER BY position"
        ))?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get(0)?, text(row.get_ref(1)?), text(row.get_ref(2)?)))
            })?
            .collect::<rusqlite::Result<Vec<(i64, Option<String>, Option<String>)>>>()?;
        let mut taken: BTreeSet<String> =
            rows.iter().filter_map(|(_, key, _)| key.clone()).collect();
        let mut documents = Vec::with_capacity(rows.len());
        let mut unread = Vec::new();
        for (place, (rowid, key, payload)) in rows.into_iter().enumerate() {
            let read = payload.ok_or(Fault::Malformed).and_then(|payload| {
                let document = decode(&payload).map_err(|error| Fault::of(&error))?;
                let id = document.document_id();
                let own = match &key {
                    Some(key) => *key == id,
                    None => taken.insert(id),
                };
                if own {
                    Ok(document)
                } else {
                    Err(Fault::Misfiled)
                }
            });
            match read {
                Ok(document) => documents.push(document),
                Err(fault) => unread.push(UnreadRow {
                    rowid,
                    key,
                    place,
                    fault,
                }),
            }
        }
        Ok((documents, unread))
    }

    /// [`Self::replace_documents`] around the rows of `unread`, which are not touched beyond
    /// keeping their places. Any other row that cannot be read still fails the write.
    pub fn replace_documents_around<T: Serialize + DeserializeOwned + Document>(
        &self,
        table: &str,
        items: &[T],
        unread: &[UnreadRow],
    ) -> rusqlite::Result<()> {
        self.replace_written_by(table, items, unread, Writer::App)
    }

    /// Fails when `table` holds a row that cannot be read and is not one of `known`.
    pub(super) fn refuse_unread<T: DeserializeOwned + Document>(
        &self,
        table: &str,
        known: &[UnreadRow],
    ) -> rusqlite::Result<()> {
        if known.is_empty() {
            return self.documents_strict::<T>(table).map(drop);
        }
        let (_, unread) = self.documents_and_unread::<T>(table)?;
        let is_known = |row: &&UnreadRow| known.iter().any(|known| known.rowid == row.rowid);
        match unread.iter().find(|row| !is_known(row)) {
            None => Ok(()),
            Some(row) => Err(super::undecodable(serde::de::Error::custom(format!(
                "{:?} of {table} cannot be read: {}",
                row.name(),
                row.fault
            )))),
        }
    }

    /// Empties `table` but for the rows of `unread`, which move to `positions`.
    pub(super) fn clear_around(
        &self,
        table: &str,
        unread: &[UnreadRow],
        positions: &[i64],
    ) -> rusqlite::Result<()> {
        if unread.is_empty() {
            self.connection
                .execute(&format!("DELETE FROM {table}"), [])?;
            return Ok(());
        }
        let held = vec!["?"; unread.len()].join(", ");
        self.connection.execute(
            &format!("DELETE FROM {table} WHERE rowid NOT IN ({held})"),
            rusqlite::params_from_iter(unread.iter().map(|row| row.rowid)),
        )?;
        let mut statement = self.connection.prepare(&format!(
            "UPDATE {table} SET position = ?2 WHERE rowid = ?1"
        ))?;
        for (row, position) in unread.iter().zip(positions) {
            statement.execute(rusqlite::params![row.rowid, position])?;
        }
        Ok(())
    }
}

/// Whether `key` is the key of one of `unread`.
pub(super) fn is_among(unread: &[UnreadRow], key: &str) -> bool {
    unread.iter().any(|row| row.key.as_deref() == Some(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
    struct Doc {
        id: u64,
        #[serde(default)]
        name: String,
    }

    impl Document for Doc {
        fn document_id(&self) -> String {
            self.id.to_string()
        }
    }

    fn doc(id: u64) -> Doc {
        Doc {
            id,
            name: String::new(),
        }
    }

    /// Odd spacing, field order and number form, which only the same bytes keep.
    const TEXT_ID: &str = r#"{ "name":"b",  "id":"2", "zoom":1.50 }"#;
    const NO_JSON: &str = r#"{"id":4,"#;

    fn store_with(rows: &[(&str, &str)]) -> Store {
        let store = Store::open_in_memory().expect("open");
        for (position, (id, payload)) in rows.iter().enumerate() {
            store
                .connection
                .execute(
                    "INSERT INTO tab (id, position, payload) VALUES (?1, ?2, ?3)",
                    rusqlite::params![id, position as i64, payload],
                )
                .expect("seed");
        }
        store
    }

    fn rows(store: &Store) -> Vec<(String, String)> {
        let mut statement = store
            .connection
            .prepare("SELECT id, payload FROM tab ORDER BY position")
            .expect("query");
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("rows")
    }

    fn mixed() -> Store {
        store_with(&[
            ("1", r#"{"id":1}"#),
            ("2", TEXT_ID),
            ("3", r#"{"id":3}"#),
            ("4", NO_JSON),
        ])
    }

    /// Puts a row in with a key and a payload written as SQL.
    fn seed(store: &Store, key: &str, position: i64, payload: &str) {
        let values = format!("({key}, {position}, {payload})");
        store
            .connection
            .execute(
                &format!("INSERT INTO tab (id, position, payload) VALUES {values}"),
                [],
            )
            .expect("seed");
    }

    fn named(unread: &[UnreadRow]) -> Vec<(Option<&str>, usize, Fault)> {
        unread
            .iter()
            .map(|row| (row.key.as_deref(), row.place, row.fault))
            .collect()
    }

    /// Saves what `store` holds as two launches do, each with two saves.
    fn save_over(store: &Store) -> (Vec<Doc>, Vec<UnreadRow>) {
        for _ in 0..2 {
            let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
            for _ in 0..2 {
                store
                    .replace_documents_around("tab", &documents, &unread)
                    .expect("save");
            }
        }
        store.documents_and_unread("tab").expect("read")
    }

    fn ids(store: &Store) -> Vec<String> {
        rows(store).into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn unread_rows_are_named_with_their_place_and_fault() {
        let (documents, unread) = mixed().documents_and_unread::<Doc>("tab").expect("read");
        assert_eq!(documents, [doc(1), doc(3)]);
        assert_eq!(
            named(&unread),
            [
                (Some("2"), 1, Fault::Unexpected),
                (Some("4"), 3, Fault::Malformed),
            ]
        );
        assert_eq!(unread[0].name(), "2");
        let said = format!("{} {}", unread[0].fault, unread[1].fault);
        assert_eq!(said, "unexpected data malformed JSON");
    }

    #[test]
    fn unread_rows_keep_their_bytes_and_places_through_every_save() {
        let store = mixed();
        let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        for _ in 0..3 {
            store
                .replace_documents_around("tab", &documents, &unread)
                .expect("save");
            let rows = rows(&store);
            assert_eq!(ids(&store), ["1", "2", "3", "4"]);
            assert_eq!(rows[1].1, TEXT_ID);
            assert_eq!(rows[3].1, NO_JSON);
        }
        // Read again, they are where they were.
        let (_, again) = store.documents_and_unread::<Doc>("tab").expect("read");
        assert_eq!(again, unread);

        // Among more documents, and among too few to reach their places.
        let more = [doc(1), doc(3), doc(5), doc(6)];
        store
            .replace_documents_around("tab", &more, &unread)
            .expect("save");
        assert_eq!(ids(&store), ["1", "2", "3", "4", "5", "6"]);
        store
            .replace_documents_around::<Doc>("tab", &[], &unread)
            .expect("save");
        assert_eq!(ids(&store), ["2", "4"]);
    }

    #[test]
    fn a_row_repaired_in_the_table_is_not_written_over() {
        let store = mixed();
        let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        store
            .connection
            .execute(r#"UPDATE tab SET payload = '{"id":2}' WHERE id = '2'"#, [])
            .expect("repair");
        store
            .replace_documents_around("tab", &documents, &unread)
            .expect("save");
        let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        assert_eq!(documents, [doc(1), doc(2), doc(3)]);
        assert_eq!(unread.len(), 1);
    }

    #[test]
    fn a_row_nobody_has_seen_still_stops_the_write() {
        let store = mixed();
        let (documents, mut unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        unread.pop();
        let before = rows(&store);
        let error = store
            .replace_documents_around("tab", &documents, &unread)
            .expect_err("row 4 would be lost")
            .to_string();
        assert!(error.contains("\"4\""), "{error}");
        assert_eq!(rows(&store), before);
    }

    #[test]
    fn a_payload_that_is_no_text_costs_only_its_own_row() {
        let store = mixed();
        // JSON stored as bytes, bytes that are no UTF-8, and text that is none.
        seed(&store, "'7'", 4, "CAST('{\"id\":7}' AS BLOB)");
        seed(&store, "'8'", 5, "X'FF'");
        seed(&store, "'9'", 6, "CAST(X'FF' AS TEXT)");
        let bytes = || -> Vec<(String, String)> {
            let mut statement = store
                .connection
                .prepare(
                    "SELECT typeof(payload), hex(payload) FROM tab
                     WHERE id IN ('7', '8', '9') ORDER BY position",
                )
                .expect("query");
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .expect("rows")
                .collect::<rusqlite::Result<_>>()
                .expect("rows")
        };
        let before = bytes();
        let kinds: Vec<&str> = before.iter().map(|(kind, _)| kind.as_str()).collect();
        assert_eq!(kinds, ["blob", "blob", "text"]);

        let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        assert_eq!(documents, [doc(1), doc(3)]);
        assert_eq!(
            named(&unread)[2..],
            [
                (Some("7"), 4, Fault::Malformed),
                (Some("8"), 5, Fault::Malformed),
                (Some("9"), 6, Fault::Malformed),
            ]
        );
        store
            .replace_documents_around("tab", &documents, &unread)
            .expect("save");
        assert_eq!(bytes(), before);
        let (_, again) = store.documents_and_unread::<Doc>("tab").expect("read");
        assert_eq!(again, unread);
    }

    #[test]
    fn a_row_under_another_id_than_it_names_is_not_read() {
        let store = store_with(&[("1", r#"{"id":1}"#), ("2", r#"{"id":1}"#)]);
        let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        assert_eq!(documents, [doc(1)]);
        assert_eq!((unread.len(), unread[0].fault), (1, Fault::Misfiled));
        store
            .replace_documents_around("tab", &documents, &unread)
            .expect("no two rows with one key");
        assert_eq!(rows(&store)[1].1, r#"{"id":1}"#);
    }

    #[test]
    fn a_document_without_a_key_is_given_its_own() {
        let store = store_with(&[("1", r#"{"id":1}"#)]);
        seed(&store, "NULL", 1, r#"'{"id":2}'"#);
        seed(&store, "X'33'", 2, r#"'{"id":3}'"#);
        assert_eq!(save_over(&store), (vec![doc(1), doc(2), doc(3)], vec![]));
        assert_eq!(ids(&store), ["1", "2", "3"]);

        // The same beside rows that stay unread.
        let store = mixed();
        seed(&store, "NULL", 4, r#"'{"id":7}'"#);
        let (documents, unread) = save_over(&store);
        assert_eq!(documents, [doc(1), doc(3), doc(7)]);
        assert_eq!(unread.len(), 2);
        assert_eq!(ids(&store), ["1", "2", "3", "4", "7"]);
        assert_eq!(rows(&store)[1].1, TEXT_ID);
    }

    #[test]
    fn rows_without_a_key_are_neither_doubled_nor_lost() {
        let store = store_with(&[("1", r#"{"id":1}"#)]);
        seed(&store, "NULL", 1, r#"'{"id":7,"name":"first"}'"#);
        seed(&store, "NULL", 2, r#"'{"id":7,"name":"second"}'"#);
        seed(
            &store,
            "NULL",
            3,
            r#"'{"id":1,"name":"like the first tab"}'"#,
        );
        seed(&store, "NULL", 4, r#"'{"id":'"#);
        let (documents, unread) = save_over(&store);
        let first = Doc {
            id: 7,
            name: "first".into(),
        };
        assert_eq!(documents, [doc(1), first]);
        assert_eq!(
            named(&unread),
            [
                (None, 2, Fault::Misfiled),
                (None, 3, Fault::Misfiled),
                (None, 4, Fault::Malformed),
            ]
        );
        assert!(unread[0].name().starts_with("row number "));
        let payloads = |condition: &str| -> Vec<String> {
            let mut statement = store
                .connection
                .prepare(&format!(
                    "SELECT payload FROM tab WHERE id {condition} ORDER BY position"
                ))
                .expect("query");
            statement
                .query_map([], |row| row.get(0))
                .expect("rows")
                .collect::<rusqlite::Result<_>>()
                .expect("rows")
        };
        assert_eq!(payloads("IS NOT NULL").len(), 2);
        assert_eq!(
            payloads("IS NULL"),
            [
                r#"{"id":7,"name":"second"}"#,
                r#"{"id":1,"name":"like the first tab"}"#,
                r#"{"id":"#,
            ]
        );
    }

    /// The record of what an older build strips from a row stays with a row that is not written.
    #[test]
    fn what_is_recorded_beside_an_unread_row_stays() {
        use crate::store::chart::kept_timeframes::KEY;
        let store = mixed();
        let record = serde_json::json!({"tab": {"2": {"shared": "Hour", "charts": []}}});
        store.set_setting(KEY, &record).expect("record");
        let (documents, unread) = store.documents_and_unread::<Doc>("tab").expect("read");
        store
            .replace_documents_around("tab", &documents, &unread)
            .expect("save");
        assert_eq!(store.setting::<serde_json::Value>(KEY), Some(record));
    }
}
