use std::cell::Cell;
use std::rc::Rc;

use super::{Log, Table};
use crate::builtins::ta;
use crate::runtime::arrays::Array;
use crate::runtime::state::{RuntimeState, SecuritySite, SiteId};
use crate::runtime::value::RuntimeValue;

/// A value that counts how often it is copied.
struct Counted(u32, Rc<Cell<usize>>);

impl Clone for Counted {
    fn clone(&self) -> Self {
        self.1.set(self.1.get() + 1);
        Self(self.0, self.1.clone())
    }
}

fn read(log: &Log<i32>) -> Vec<i32> {
    log.to_vec()
}

#[test]
fn a_log_goes_back_after_appending_removing_and_replacing() {
    let mut log: Log<i32> = vec![1, 2, 3].into();
    log.checkpoint();
    log.push(4);
    assert_eq!(log.pop(), Some(4));
    assert_eq!(log.pop(), Some(3));
    log.replace_last(20);
    log.push(30);
    assert_eq!(read(&log), [1, 20, 30]);
    assert!(log.rewind());
    assert_eq!(read(&log), [1, 2, 3]);
    log.checkpoint();
    log.clear();
    log.push(9);
    assert!(log.rewind());
    assert_eq!(read(&log), [1, 2, 3]);
    assert!(!log.rewind(), "no checkpoint left");
    log.checkpoint();
    log.push(4);
    log.replace(2, 30);
    log.replace(0, 10);
    log.push(5);
    assert_eq!(read(&log), [10, 2, 30, 4, 5]);
    assert!(log.rewind());
    assert_eq!(read(&log), [1, 2, 3]);
}

#[test]
fn log_checkpoints_nest() {
    let mut log: Log<i32> = vec![1, 2].into();
    log.checkpoint();
    log.push(3);
    log.checkpoint();
    log.truncate(1);
    log.push(7);
    assert!(log.rewind());
    assert_eq!(read(&log), [1, 2, 3]);
    log.replace_last(8);
    log.truncate(0);
    assert!(log.rewind());
    assert_eq!(read(&log), [1, 2]);
}

#[test]
fn a_checkpoint_of_a_long_log_copies_only_what_is_removed_or_replaced() {
    let copies = Rc::new(Cell::new(0));
    let mut log: Log<Counted> = (0..10_000)
        .map(|index| Counted(index, copies.clone()))
        .collect();
    log.checkpoint();
    log.push(Counted(10_000, copies.clone()));
    log.pop();
    assert_eq!(copies.get(), 0);
    log.replace_last(Counted(1, copies.clone()));
    assert!(log.rewind());
    assert_eq!(copies.get(), 1);
    assert_eq!(log.len(), 10_000);
    assert_eq!(log[9_999].0, 9_999);
}

#[test]
fn a_table_goes_back_entry_by_entry_and_copies_only_the_changed_ones() {
    let copies = Rc::new(Cell::new(0));
    let mut table = Table::<Counted>::default();
    for key in 0..1_000 {
        table.insert(key, Counted(key as u32, copies.clone()));
    }
    table.checkpoint();
    table.get_mut(&1).expect("entry").0 = 100;
    table.get_mut(&1).expect("entry").0 = 101;
    table.remove(&2);
    table.insert(1_000, Counted(5, copies.clone()));
    table.checkpoint();
    table.get_mut(&1).expect("entry").0 = 102;
    table.remove(&1_000);
    assert!(table.rewind());
    assert_eq!(table[&1].0, 101);
    assert_eq!(table[&1_000].0, 5);
    assert!(table.rewind());
    assert_eq!(table[&1].0, 1);
    assert_eq!(table[&2].0, 2);
    assert!(!table.contains_key(&1_000));
    assert_eq!(table.len(), 1_000);
    assert!(copies.get() < 20, "{} copies", copies.get());
}

#[test]
fn what_retain_drops_under_a_checkpoint_comes_back() {
    let mut table = Table::default();
    table.insert(1, 10);
    table.insert(2, 20);
    table.checkpoint();
    table.checkpoint();
    table.retain(|key, _| *key == 1);
    assert_eq!(table.len(), 1);
    assert!(table.rewind());
    assert_eq!(table.get(&2), Some(&20));
    table.retain(|_, _| false);
    assert!(table.rewind());
    assert_eq!((table.get(&1), table.get(&2)), (Some(&10), Some(&20)));
}

#[test]
fn releasing_keeps_the_changes_and_leaves_older_checkpoints_working() {
    let mut log: Log<i32> = vec![1, 2].into();
    let mut table = Table::<i32>::default();
    table.insert(1, 10);
    log.checkpoint();
    table.checkpoint();
    log.checkpoint();
    table.checkpoint();
    log.truncate(1);
    log.push(5);
    *table.get_mut(&1).expect("entry") = 11;
    log.release();
    table.release();
    assert_eq!((read(&log), table[&1]), (vec![1, 5], 11));
    assert!(log.rewind() && table.rewind());
    assert_eq!((read(&log), table[&1]), (vec![1, 2], 10));
}

#[test]
fn a_lent_entry_is_copied_once_and_only_if_it_is_written() {
    let copies = Rc::new(Cell::new(0));
    let mut table = Table::<Counted>::default();
    table.insert(1, Counted(7, copies.clone()));
    table.checkpoint();
    let lent = table.lend(&1).expect("entry");
    assert_eq!(lent.0, 7);
    table.give_back(1, lent);
    assert_eq!(copies.get(), 0, "reading copies nothing");
    for value in [8, 9] {
        let mut lent = table.lend(&1).expect("entry");
        lent.0 = value;
        lent.0 += 1;
        table.give_back(1, lent);
    }
    assert_eq!(copies.get(), 1, "one copy to go back to");
    assert!(table.rewind());
    assert_eq!(table[&1].0, 7);
}

fn number(value: f64) -> RuntimeValue {
    RuntimeValue::Float(value)
}

/// A state with a history, a `ta.*` site, an array and a request site with a history of its own.
fn populated() -> RuntimeState {
    let mut request = SecuritySite::default();
    request
        .state
        .histories
        .insert("close".to_owned(), vec![number(1.0)].into());
    let mut state = RuntimeState {
        bar_index: 4,
        next_reference: 1,
        ..RuntimeState::default()
    };
    state.variables.insert("x".to_owned(), number(1.0));
    state
        .histories
        .insert("close".to_owned(), vec![number(1.0), number(2.0)].into());
    let mut site = ta::State::default();
    site.inputs.push(number(1.0));
    site.highs.push(1.0);
    state.ta_states.insert(7, site);
    state.arrays.insert(1, Array::from(vec![number(3.0)]));
    state.securities.insert(site_id(9), request);
    state
}

#[test]
fn a_state_goes_back_with_its_sites_arrays_and_requests() {
    let mut state = populated();
    state.checkpoint();

    state.bar_index = 5;
    state.next_reference = 2;
    state.variables.insert("x".to_owned(), number(2.0));
    let history = state.histories.get_mut("close").expect("history");
    history.push(number(3.0));
    state
        .histories
        .insert("new".to_owned(), vec![number(1.0)].into());
    let site = state.ta_states.get_mut(&7).expect("site");
    site.inputs.push(number(2.0));
    site.highs.pop();
    site.sar = Some([1.0; 4]);
    site.dmi = Some(Default::default());
    state.ta_states.insert(8, ta::State::default());
    state.arrays.insert_at(1, 1, [number(4.0)]).expect("array");
    state.arrays.insert(2, Array::from(Vec::new()));
    let request = state.securities.get_mut(&site_id(9)).expect("request site");
    request.completed_through = Some(3);
    let history = request.state.histories.get_mut("close").expect("history");
    history.push(number(2.0));
    state
        .securities
        .insert(site_id(10), SecuritySite::default());

    assert!(state.rewind());
    assert_eq!(state.bar_index, 4);
    assert_eq!(state.next_reference, 1);
    assert_eq!(state.variables["x"], number(1.0));
    assert_eq!(state.histories.len(), 1);
    assert_eq!(state.histories["close"].len(), 2);
    assert_eq!(state.ta_states.len(), 1);
    let site = &state.ta_states[&7];
    assert_eq!((site.inputs.len(), site.highs.len()), (1, 1));
    assert!(site.sar.is_none() && site.dmi.is_none());
    assert_eq!(state.arrays.len(), 1);
    assert_eq!(state.arrays[&1].own(), [number(3.0)]);
    assert_eq!(state.securities.len(), 1);
    let request = &state.securities[&site_id(9)];
    assert_eq!(request.completed_through, None);
    assert_eq!(request.state.histories["close"].len(), 1);
    assert!(!state.rewind());
}

fn site_id(site: usize) -> SiteId {
    SiteId { site, context: 0 }
}
