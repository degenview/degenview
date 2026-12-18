use super::*;
use crate::service::custom::tests::{Scratch, flow_source, wait_for};
use degenview_data_core::{Observation, Range, Values};

fn stored(series: &SymbolDefinition) -> usize {
    crate::service::custom::library()
        .observations()
        .unwrap()
        .read(&series.code, Range::default())
        .unwrap()
        .len()
}

#[test]
fn a_source_is_read_when_asked_and_not_once_disabled_or_gone() {
    let file = Scratch::new("t,p\n2024-03-05,1\n");
    let (mut source, series) = flow_source("WATCH_ASKED", file.path(), false);
    let all = std::slice::from_ref(&series);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), all);
    assert!(supervisor.read_now(&source.id));
    wait_for(|| supervisor.standing(&source.id).last_import.is_some());
    let standing = supervisor.standing(&source.id);
    assert_eq!(standing.status.state, ConnectionState::Disconnected);
    assert!(standing.status.last_success_ms.is_some());
    assert_eq!(stored(&series), 1);

    source.enabled = false;
    supervisor.apply(std::slice::from_ref(&source), all);
    assert!(!supervisor.read_now(&source.id));
    assert_eq!(
        supervisor.standing(&source.id).status.state,
        ConnectionState::Disabled
    );
    supervisor.apply(&[], &[]);
    assert_eq!(supervisor.standing(&source.id), Standing::default());
}

#[test]
fn a_saved_file_is_read_whether_or_not_it_is_followed() {
    let file = Scratch::new("t,p\n2024-03-05,1\n");
    for (code, watch) in [("SAVED_ONCE", false), ("SAVED_WATCHED", true)] {
        let (source, series) = flow_source(code, file.path(), watch);
        let supervisor = Supervisor::default();
        supervisor.apply_saved(
            &source.id,
            std::slice::from_ref(&source),
            std::slice::from_ref(&series),
        );
        wait_for(|| stored(&series) == 1);
        supervisor.apply(&[], &[]);
    }
}

#[test]
fn a_watched_file_is_read_again_when_it_grows() {
    let file = Scratch::new("t,p\n2024-03-05,1\n");
    let (source, series) = flow_source("WATCH_GROWS", file.path(), true);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| stored(&series) == 1);
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Connected);
    file.write("t,p\n2024-03-05,1\n2024-03-06,2\n");
    wait_for(|| stored(&series) == 2);
}

#[test]
fn what_cannot_be_read_says_why() {
    let file = Scratch::new("when,p\n2024-03-05,1\n");
    let (source, series) = flow_source("WATCH_BROKEN", file.path(), false);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    supervisor.read_now(&source.id);
    // The mapping names a column the file does not have: every row is refused.
    wait_for(|| {
        supervisor.standing(&source.id).status.state == ConnectionState::ConfigurationInvalid
    });
    let standing = supervisor.standing(&source.id);
    let detail = standing.status.detail.unwrap();
    assert!(detail.starts_with("row 1:"), "{detail}");
    // The window words the row itself, in the user's language.
    assert!(matches!(standing.refusal, Some(Refusal::Rows(1, _))));

    std::fs::remove_file(file.path()).unwrap();
    supervisor.read_now(&source.id);
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Error);
    // The earlier reading's words do not stay over the new failure.
    assert_eq!(supervisor.standing(&source.id).refusal, None);
}

#[test]
fn old_data_leaves_a_source_that_is_never_read_again() {
    let file = Scratch::new("t,p\n");
    let (source, mut series) = flow_source("WATCH_TRIMMED", file.path(), false);
    series.retention_days = Some(1);
    let observations = crate::service::custom::library().observations().unwrap();
    let now = crate::clock::now_ms();
    let tick = |at| Observation::at(at, Values::Tick { price: 1.0 });
    observations
        .write(&series.code, &[tick(now - 3 * 86_400_000), tick(now)])
        .unwrap();
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| stored(&series) == 1);
}

/// A start of the app reads no file that is not watched: it was still imported.
#[test]
fn a_file_imported_before_is_not_called_unread() {
    let file = Scratch::new("t,p\n");
    let (source, series) = flow_source("IMPORTED_BEFORE", file.path(), false);
    let tick = Observation::at(1_000, Values::Tick { price: 1.0 });
    let observations = crate::service::custom::library().observations().unwrap();
    observations.write(&series.code, &[tick]).unwrap();
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| {
        supervisor
            .standing(&source.id)
            .status
            .last_success_ms
            .is_some()
    });
    assert_eq!(
        supervisor.standing(&source.id).status.state,
        ConnectionState::Disconnected
    );
}
