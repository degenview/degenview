use super::DegenViewApp;
use super::tabs::{TabContent, TabState};
use crate::store::unread::UnreadRow;
use crate::store::{SharedStore, Store};
use crate::workspace::PersistedWorkspace;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PersistedSpecialTabKind {
    Portfolio,
    Pine,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct PersistedSpecialTab {
    pub(super) id: u64,
    pub(super) kind: PersistedSpecialTabKind,
}

/// Untagged keeps every existing chart-tab row byte-compatible. Special tabs have a required
/// `kind`, so they cannot be mistaken for the older `PersistedWorkspace` shape. A row that is
/// neither stays in the table unread; see [`SavedTabs`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub(super) enum PersistedTab {
    Chart(Box<PersistedWorkspace>),
    Special(PersistedSpecialTab),
}

impl PersistedTab {
    pub(super) fn id(&self) -> u64 {
        match self {
            Self::Chart(workspace) => workspace.id,
            Self::Special(tab) => tab.id,
        }
    }
}

/// The names of the unread tabs the person has dismissed the notice about.
const SPOKEN_OF: &str = "session.skippedTabs";

/// The tabs the last session left, and the id the next new tab gets.
pub(super) struct SavedTabs {
    /// Those that can be read, in order.
    pub(super) tabs: Vec<PersistedTab>,
    /// The rows that cannot: a newer version wrote them, or something outside the app damaged
    /// them. They stay in the table as they are, for that version or a repair to find.
    unread: Vec<UnreadRow>,
    /// The names of the unread rows the person was told of, as last written.
    spoken_of: BTreeSet<String>,
    /// Why the table could not be listed. `tabs` may then lack some it holds.
    failure: Option<String>,
    pub(super) next_id: u64,
}

impl SavedTabs {
    /// Reads them, and says on stderr which rows were passed over.
    pub(super) fn load(store: &Store) -> Self {
        let (tabs, unread, failure) = match store.documents_and_unread::<PersistedTab>("tab") {
            Ok((tabs, unread)) => (tabs, unread, None),
            Err(error) => {
                eprintln!("DegenView: could not read the saved tabs: {error}");
                (store.documents("tab"), Vec::new(), Some(error.to_string()))
            }
        };
        for row in &unread {
            eprintln!(
                "DegenView: skipped the saved tab {:?}, which cannot be read: {}",
                row.name(),
                row.fault
            );
        }
        let next_id = next_tab_id(
            store.setting::<u64>("session.next_id").unwrap_or(2),
            &tabs,
            &unread,
        );
        Self {
            tabs,
            unread,
            spoken_of: store.setting(SPOKEN_OF).unwrap_or_default(),
            failure,
            next_id,
        }
    }

    /// For a session with no tab to restore: the id of the first tab, and the next one's. The
    /// first is 1 unless an unread row has it.
    pub(super) fn first_tab(&self) -> (u64, u64) {
        if self
            .unread
            .iter()
            .any(|row| row.key.as_deref() == Some("1"))
        {
            (self.next_id, self.next_id + 1)
        } else {
            (1, self.next_id)
        }
    }
}

/// The id the next new tab gets: above the saved counter and above every row there is, so a new tab
/// never shares a document id with one, also where the counter was lost.
fn next_tab_id(saved_next_id: u64, tabs: &[PersistedTab], unread: &[UnreadRow]) -> u64 {
    unread
        .iter()
        .filter_map(|row| row.key.as_ref()?.parse::<u64>().ok())
        .chain(tabs.iter().map(PersistedTab::id))
        .map(|id| id.saturating_add(1))
        .fold(saved_next_id.max(2), u64::max)
}

impl crate::store::Document for PersistedTab {
    fn document_id(&self) -> String {
        self.id().to_string()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct PersistedSession {
    pub(super) next_id: u64,
    pub(super) tabs: Vec<PersistedTab>,
}

#[derive(Default)]
struct SaveFailure {
    message: Option<String>,
    dismissed: bool,
    /// Saving is not tried again in this run.
    given_up: bool,
}

/// Why the session could not be saved last time, if it could not; the focused window shows it
/// until it is dismissed. A different failure shows again. Cheap to clone; each window callback
/// holds one.
#[derive(Clone, Default)]
pub(super) struct SessionSaveError(Arc<Mutex<SaveFailure>>);

impl SessionSaveError {
    /// The failure to show: none once dismissed.
    pub(super) fn visible_message(&self) -> Option<String> {
        let failure = self.0.lock().ok()?;
        failure.message.clone().filter(|_| !failure.dismissed)
    }

    pub(super) fn dismiss(&self) {
        if let Ok(mut failure) = self.0.lock() {
            failure.dismissed = true;
        }
    }

    /// Whether saving is off for this run, rather than tried again.
    pub(super) fn given_up(&self) -> bool {
        self.0.lock().is_ok_and(|failure| failure.given_up)
    }

    fn give_up(&self, message: String) {
        self.set(Some(message));
        if let Ok(mut failure) = self.0.lock() {
            failure.given_up = true;
        }
    }

    fn set(&self, message: Option<String>) {
        if let Ok(mut failure) = self.0.lock() {
            if message != failure.message {
                failure.dismissed = false;
            }
            failure.message = message;
        }
    }
}

/// How many saved tabs were passed over at launch, until the notice about them is dismissed. Cheap
/// to clone; each window callback holds one.
#[derive(Clone, Default)]
pub(super) struct SkippedTabs(Arc<AtomicUsize>);

impl SkippedTabs {
    fn new(count: usize) -> Self {
        Self(Arc::new(AtomicUsize::new(count)))
    }

    /// The count to show: none once dismissed, or with nothing skipped.
    pub(super) fn to_show(&self) -> Option<usize> {
        Some(self.0.load(Ordering::Relaxed)).filter(|count| *count > 0)
    }

    pub(super) fn dismiss(&self) {
        self.0.store(0, Ordering::Relaxed);
    }
}

/// The saved session: when it was last written, what was written (so an unchanged one is not
/// written again), and why the last write failed.
pub(super) struct SessionState {
    error: SessionSaveError,
    last_saved_at: Instant,
    last_saved: Option<PersistedSession>,
    /// The rows found at launch that cannot be read. Saving leaves them where they are.
    unread: Vec<UnreadRow>,
    skipped: SkippedTabs,
    /// [`SavedTabs::spoken_of`].
    spoken_of: BTreeSet<String>,
    /// Nothing is saved in this run: the table could not be listed at launch, so a save would
    /// erase the tabs in it that were not opened.
    refused: bool,
}

impl SessionState {
    pub(super) fn new(saved: &SavedTabs) -> Self {
        let error = SessionSaveError::default();
        if let Some(failure) = &saved.failure {
            error.give_up(failure.clone());
        }
        let news = saved
            .unread
            .iter()
            .any(|row| !saved.spoken_of.contains(&row.name()));
        Self {
            error,
            last_saved_at: Instant::now(),
            last_saved: None,
            skipped: SkippedTabs::new(if news { saved.unread.len() } else { 0 }),
            unread: saved.unread.clone(),
            spoken_of: saved.spoken_of.clone(),
            refused: saved.failure.is_some(),
        }
    }

    pub(super) fn skipped(&self) -> &SkippedTabs {
        &self.skipped
    }

    pub(super) fn error(&self) -> &SessionSaveError {
        &self.error
    }

    /// Ten seconds have passed since the last save.
    pub(super) fn is_due(&self) -> bool {
        self.last_saved_at.elapsed() >= Duration::from_secs(10)
    }

    /// Writes `session` unless it is the one written last, and remembers why that failed if it
    /// did. A session that could not be read from the tabs is such a failure too.
    fn save(&mut self, store: &SharedStore, session: Result<PersistedSession, String>) {
        if self.refused {
            self.last_saved_at = Instant::now();
            return;
        }
        self.remember_spoken_of(store);
        let result = session.and_then(|session| {
            if self.last_saved.as_ref() == Some(&session) {
                return Ok(session);
            }
            store
                .lock()
                .map_err(|error| error.to_string())
                .and_then(|store| {
                    store
                        .in_transaction(|| {
                            store.replace_documents_around("tab", &session.tabs, &self.unread)?;
                            store.set_setting("session.next_id", &session.next_id)
                        })
                        .map_err(|error: rusqlite::Error| error.to_string())
                })?;
            Ok(session)
        });
        self.error.set(result.as_ref().err().cloned());
        if let Ok(session) = result {
            self.last_saved = Some(session);
        }
        self.last_saved_at = Instant::now();
    }

    /// Writes down which unread tabs the person was told of, so that the next launch says nothing
    /// of them: all once the notice is dismissed, and never one that is no longer unread, which is
    /// news again should it break once more. Tried again with the next save when it fails.
    fn remember_spoken_of(&mut self, store: &SharedStore) {
        let dismissed = self.skipped.to_show().is_none();
        let spoken_of: BTreeSet<String> = self
            .unread
            .iter()
            .map(UnreadRow::name)
            .filter(|name| dismissed || self.spoken_of.contains(name))
            .collect();
        if spoken_of == self.spoken_of {
            return;
        }
        let written = store
            .lock()
            .is_ok_and(|store| store.set_setting(SPOKEN_OF, &spoken_of).is_ok());
        if written {
            self.spoken_of = spoken_of;
        }
    }
}

/// What the open tabs save as: each tab's content in window order, then strip order, so a restore
/// lays them out in the order they were in.
fn persisted_session(tabs: &TabState) -> Result<PersistedSession, String> {
    let tabs_in_order = tabs
        .in_window_order()
        .into_iter()
        .map(|tab| {
            let content = tab.content.lock().map_err(|error| error.to_string())?;
            Ok(match &*content {
                TabContent::Chart(workspace) => {
                    PersistedTab::Chart(Box::new(workspace.persisted()))
                }
                TabContent::Portfolio(portfolio) => PersistedTab::Special(PersistedSpecialTab {
                    id: portfolio.id(),
                    kind: PersistedSpecialTabKind::Portfolio,
                }),
                TabContent::Pine(pine) => PersistedTab::Special(PersistedSpecialTab {
                    id: pine.id(),
                    kind: PersistedSpecialTabKind::Pine,
                }),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(PersistedSession {
        next_id: tabs.next_id(),
        tabs: tabs_in_order,
    })
}

impl DegenViewApp {
    pub(super) fn save_session(&mut self) {
        self.session
            .save(&self.store, persisted_session(&self.tabs));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Document;
    use serde_json::{Value, json};

    fn decode(row: serde_json::Value) -> PersistedTab {
        serde_json::from_value(row).expect("a tab row")
    }

    /// A row as another version, or a program outside the app, wrote it.
    #[derive(Deserialize, Serialize)]
    #[serde(transparent)]
    struct Row(Value);

    impl Document for Row {
        fn document_id(&self) -> String {
            match &self.0["id"] {
                Value::String(id) => id.clone(),
                id => id.to_string(),
            }
        }
    }

    fn store_with(rows: &[Value]) -> SharedStore {
        let store = Store::open_in_memory().unwrap();
        let rows: Vec<Row> = rows.iter().cloned().map(Row).collect();
        store.replace_documents("tab", &rows).unwrap();
        Arc::new(Mutex::new(store))
    }

    fn rows(store: &SharedStore) -> Vec<Value> {
        store.lock().unwrap().documents_strict("tab").unwrap()
    }

    fn load(store: &SharedStore) -> SavedTabs {
        SavedTabs::load(&store.lock().unwrap())
    }

    fn portfolio(id: u64) -> PersistedTab {
        PersistedTab::Special(PersistedSpecialTab {
            id,
            kind: PersistedSpecialTabKind::Portfolio,
        })
    }

    #[test]
    fn a_row_is_a_chart_tab_or_a_special_one() {
        let chart = decode(json!({
            "id": 2, "timeframe": "Hour", "watchlist_visible": true,
            "charts": [], "columns": [], "focused": null
        }));
        assert!(matches!(chart, PersistedTab::Chart(_)));
        assert_eq!(
            decode(json!({ "id": 9, "kind": "portfolio" })),
            portfolio(9)
        );
        assert_eq!(
            decode(json!({ "id": 3, "kind": "pine" })),
            PersistedTab::Special(PersistedSpecialTab {
                id: 3,
                kind: PersistedSpecialTabKind::Pine,
            })
        );
    }

    /// A newer version's kind of tab, a chart tab whose id became text, and one that lost its
    /// charts.
    fn unreadable() -> [Value; 3] {
        [
            json!({ "id": 4, "kind": "journal", "filters": { "tags": ["a"] } }),
            json!({
                "id": "42", "timeframe": "Hour", "watchlist_visible": true,
                "charts": [], "columns": [], "focused": null
            }),
            json!({ "id": 7, "timeframe": "Hour" }),
        ]
    }

    #[test]
    fn tabs_that_cannot_be_read_stay_in_place_while_the_others_open_and_save() {
        let [journal, text_id, no_charts] = unreadable();
        let stored = [
            journal,
            json!({ "id": 2, "kind": "portfolio" }),
            text_id,
            no_charts,
            json!({ "id": 3, "kind": "pine" }),
        ];
        let store = store_with(&stored);
        let saved = load(&store);
        let open: Vec<u64> = saved.tabs.iter().map(PersistedTab::id).collect();
        assert_eq!(open, [2, 3]);
        assert_eq!(saved.next_id, 43, "above the highest key there is");

        let mut state = SessionState::new(&saved);
        assert_eq!(state.skipped().to_show(), Some(3));
        let mut session = PersistedSession {
            next_id: saved.next_id,
            tabs: saved.tabs,
        };
        state.save(&store, Ok(session.clone()));
        assert_eq!(state.error().visible_message(), None);
        assert_eq!(rows(&store), stored);

        // A tab opened since is saved too, and the next launch finds all of it.
        session.tabs.push(portfolio(43));
        session.next_id = 44;
        state.save(&store, Ok(session));
        assert_eq!(state.error().visible_message(), None);
        assert_eq!(rows(&store)[..5], stored);
        let saved = load(&store);
        assert_eq!((saved.tabs.len(), saved.unread.len()), (3, 3));
        assert_eq!(saved.next_id, 44);
    }

    #[test]
    fn a_repaired_tab_opens_in_its_place() {
        let tab = |id: Value| {
            json!({
                "id": id, "timeframe": "Hour", "watchlist_visible": true,
                "charts": [], "columns": [], "focused": null
            })
        };
        let store = store_with(&[tab(json!(1)), tab(json!("5")), tab(json!(3))]);
        let saved = load(&store);
        assert_eq!(saved.unread.len(), 1);
        let mut state = SessionState::new(&saved);
        let session = PersistedSession {
            next_id: saved.next_id,
            tabs: saved.tabs,
        };
        state.save(&store, Ok(session));

        let mut repaired = rows(&store);
        repaired[1]["id"] = json!(5);
        let saved = load(&store_with(&repaired));
        let open: Vec<u64> = saved.tabs.iter().map(PersistedTab::id).collect();
        assert_eq!(open, [1, 5, 3]);
        assert!(saved.unread.is_empty());
    }

    #[test]
    fn a_session_with_no_readable_tab_starts_clear_of_the_unread_ones() {
        let empty = load(&store_with(&[]));
        assert_eq!(empty.first_tab(), (1, 2));
        assert_eq!(SessionState::new(&empty).skipped().to_show(), None);

        let store = store_with(&[json!({ "id": "1" }), json!({ "id": "draft" })]);
        store
            .lock()
            .unwrap()
            .set_setting("session.next_id", &5_u64)
            .unwrap();
        let saved = load(&store);
        assert!(saved.tabs.is_empty());
        assert_eq!(saved.first_tab(), (5, 6));
        let mut state = SessionState::new(&saved);
        let session = PersistedSession {
            next_id: 6,
            tabs: vec![portfolio(5)],
        };
        state.save(&store, Ok(session));
        assert_eq!(state.error().visible_message(), None);
        assert_eq!(rows(&store).len(), 3);
    }

    #[test]
    fn the_notice_about_skipped_tabs_comes_once_for_each() {
        let broken = |id: &str| json!({ "id": id });
        let mut stored = vec![json!({ "id": 2, "kind": "portfolio" }), broken("3")];
        let store = store_with(&stored);
        let save = |state: &mut SessionState| {
            let session = PersistedSession {
                next_id: 9,
                tabs: vec![portfolio(2)],
            };
            state.save(&store, Ok(session));
        };
        // Not dismissed: the next launch says it again.
        save(&mut SessionState::new(&load(&store)));
        let mut state = SessionState::new(&load(&store));
        let in_another_window = state.skipped().clone();
        assert_eq!(in_another_window.to_show(), Some(1));
        in_another_window.dismiss();
        assert_eq!(state.skipped().to_show(), None);
        save(&mut state);
        assert_eq!(
            SessionState::new(&load(&store)).skipped().to_show(),
            None,
            "said already"
        );

        // Another one is news, and the notice counts them all.
        stored.push(broken("4"));
        let rows: Vec<Row> = stored.into_iter().map(Row).collect();
        store
            .lock()
            .unwrap()
            .replace_documents("tab", &rows)
            .unwrap();
        let state = SessionState::new(&load(&store));
        assert_eq!(state.skipped().to_show(), Some(2));
    }

    #[test]
    fn a_tab_that_breaks_again_after_a_repair_is_news() {
        let store = store_with(&[json!({ "id": "3" })]);
        let launch = |tab: Value| {
            store
                .lock()
                .unwrap()
                .replace_documents("tab", &[Row(tab)])
                .unwrap();
            let saved = load(&store);
            let mut state = SessionState::new(&saved);
            let shown = state.skipped().to_show();
            state.skipped().dismiss();
            let session = PersistedSession {
                next_id: saved.next_id,
                tabs: saved.tabs,
            };
            state.save(&store, Ok(session));
            shown
        };
        let broken = json!({ "id": "3" });
        assert_eq!(launch(broken.clone()), Some(1));
        assert_eq!(launch(broken.clone()), None);
        assert_eq!(launch(json!({ "id": 3, "kind": "portfolio" })), None);
        assert_eq!(launch(broken), Some(1));
    }

    #[test]
    fn a_tab_stored_without_a_key_opens_and_saves_once() {
        let store = store_with(&[json!({ "id": 2, "kind": "pine" })]);
        store
            .lock()
            .unwrap()
            .raw_connection()
            .execute_batch(
                r#"INSERT INTO tab (position, payload) VALUES (1, '{"id":3,"kind":"portfolio"}')"#,
            )
            .unwrap();
        for _ in 0..2 {
            let saved = load(&store);
            assert!(saved.failure.is_none() && saved.unread.is_empty());
            let mut state = SessionState::new(&saved);
            let session = PersistedSession {
                next_id: saved.next_id,
                tabs: saved.tabs,
            };
            state.save(&store, Ok(session));
            assert_eq!(state.error().visible_message(), None);
            assert_eq!(
                rows(&store),
                [
                    json!({ "id": 2, "kind": "pine" }),
                    json!({ "id": 3, "kind": "portfolio" }),
                ]
            );
        }
    }

    /// The error may have passed by the time of the first save, which then must not take the tabs
    /// that were not seen for closed ones.
    #[test]
    fn tabs_that_could_not_be_listed_at_launch_are_never_written_over() {
        let stored = [portfolio(2), portfolio(3)].map(|tab| serde_json::to_value(tab).unwrap());
        let store = store_with(&stored);
        let run = |sql: &str| {
            let store = store.lock().unwrap();
            store.raw_connection().execute_batch(sql).unwrap();
        };
        run("ALTER TABLE tab RENAME TO away");
        let saved = load(&store);
        run("ALTER TABLE away RENAME TO tab");
        assert!(saved.tabs.is_empty());

        let mut state = SessionState::new(&saved);
        assert!(state.error().visible_message().is_some(), "said at once");
        assert!(state.error().given_up());
        let session = PersistedSession {
            next_id: 2,
            tabs: vec![portfolio(1)],
        };
        state.save(&store, Ok(session));
        assert!(state.error().visible_message().is_some());
        assert_eq!(rows(&store), stored);
        assert_eq!(load(&store).tabs.len(), 2, "the next launch has them");
    }

    #[test]
    fn a_new_tab_never_takes_a_saved_ones_id() {
        let store = store_with(&[
            json!({ "id": 12, "kind": "portfolio" }),
            json!({ "id": 7, "kind": "journal" }),
        ]);
        assert_eq!(load(&store).next_id, 13, "the counter was never written");
        let count = |next: u64| {
            let store = store.lock().unwrap();
            store.set_setting("session.next_id", &next).unwrap();
        };
        count(5);
        assert_eq!(load(&store).next_id, 13);
        count(20);
        assert_eq!(load(&store).next_id, 20);
    }

    #[test]
    fn tabs_and_their_counter_are_written_together() {
        let stored = [json!({ "id": 2, "kind": "portfolio" })];
        let store = store_with(&stored);
        let mut state = SessionState::new(&load(&store));
        store
            .lock()
            .unwrap()
            .raw_connection()
            .execute_batch(
                "CREATE TRIGGER no_counter BEFORE INSERT ON setting
                 WHEN NEW.key = 'session.next_id' BEGIN SELECT RAISE(ABORT, 'full'); END;",
            )
            .unwrap();
        let session = PersistedSession {
            next_id: 4,
            tabs: vec![portfolio(2), portfolio(3)],
        };
        state.save(&store, Ok(session));
        assert!(state.error().visible_message().is_some());
        assert_eq!(rows(&store), stored);
    }

    #[test]
    fn a_save_error_shows_until_dismissed_and_again_when_it_changes() {
        let error = SessionSaveError::default();
        assert_eq!(error.visible_message(), None);

        error.set(Some("disk full".into()));
        assert_eq!(error.visible_message().as_deref(), Some("disk full"));

        error.dismiss();
        assert_eq!(error.visible_message(), None);
        // The retry fails the same way: still dismissed.
        error.set(Some("disk full".into()));
        assert_eq!(error.visible_message(), None);

        error.set(Some("locked".into()));
        assert_eq!(error.visible_message().as_deref(), Some("locked"));

        error.dismiss();
        error.set(None);
        assert_eq!(error.visible_message(), None);
        // Cleared means a later failure shows even if it matches the dismissed one.
        error.set(Some("locked".into()));
        assert_eq!(error.visible_message().as_deref(), Some("locked"));
    }
}
