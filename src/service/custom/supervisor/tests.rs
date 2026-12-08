use super::*;
use crate::service::custom::tests::{Scratch, flow_source, wait_for};
use degenview_data_core::Range;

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
    let detail = supervisor.standing(&source.id).status.detail.unwrap();
    assert!(detail.starts_with("row 1:"), "{detail}");

    std::fs::remove_file(file.path()).unwrap();
    supervisor.read_now(&source.id);
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Error);
}
