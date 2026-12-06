//! One drawing changed on two Macs: what each did to its shape, its name and its group.

use super::apply::{layout, outbox_len, pair, put_layouts, rows, settle};
use super::core::{Mac, Raw};
use crate::model::drawings::filing::GroupTag;
use crate::model::drawings::{FILED_FORMAT, MARKET_FORMAT};
use crate::model::{Anchor, Drawing, Tool};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What a test tells one drawing by.
#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    price: f64,
    name: &'static str,
    group: Option<u64>,
}

const NEW: State = State {
    price: 1.0,
    name: "",
    group: None,
};

const NAMES: [&str; 3] = ["", "High", "Low"];
const GROUPS: [Option<u64>; 3] = [None, Some(10), Some(20)];

fn stored(id: u64, state: State) -> Value {
    let at = |time_ms| Anchor {
        time_ms,
        price: state.price,
    };
    let style = Tool::TrendLine.default_style();
    let mut line = Drawing::build(Tool::TrendLine, id, &[at(1), at(2)], style).unwrap();
    let filing = line.filing_mut().unwrap();
    filing.name = state.name.to_owned();
    filing.groups = state
        .group
        .map(|group| GroupTag {
            id: group,
            name: format!("Group {group}"),
            ..GroupTag::default()
        })
        .into_iter()
        .collect();
    let since = if filing.is_empty() {
        MARKET_FORMAT
    } else {
        FILED_FORMAT
    };
    let mut value = serde_json::to_value(&line).unwrap();
    value["Shape"]["since"] = json!(since);
    value["Shape"]["market"] = json!("BINANCE:BTC");
    value
}

fn write(mac: &Mac, drawings: &[(u64, State)]) {
    let mut value = layout(10, "Main", &[(1, "BTC", &[])]).0;
    value["charts"][0]["drawings"] = drawings
        .iter()
        .map(|(id, state)| stored(*id, *state))
        .collect();
    put_layouts(mac, &[Raw(value)]);
}

fn read(mac: &Mac) -> BTreeMap<u64, State> {
    let row = &rows(mac, "saved_view")[0];
    row["charts"][0]["drawings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| {
            let body = &value["Shape"];
            let name = body["filing"]["name"].as_str().unwrap_or("");
            let state = State {
                price: body["geometry"]["trend_line"]["a"]["price"]
                    .as_f64()
                    .unwrap(),
                name: NAMES.into_iter().find(|known| *known == name).unwrap(),
                group: body["filing"]["groups"][0]["id"].as_u64(),
            };
            let since = body["since"].as_u64().unwrap();
            let filed = !state.name.is_empty() || state.group.is_some();
            let format = if filed { FILED_FORMAT } else { MARKET_FORMAT };
            assert_eq!(since, u64::from(format), "{value}");
            (body["id"].as_u64().unwrap(), state)
        })
        .collect()
}

/// Both Macs running, each holding the drawings.
fn synced(drawings: &[(u64, State)]) -> (Mac, Mac) {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    write(&a, drawings);
    settle(&mut a, &mut b);
    (a, b)
}

/// How the two Macs' edits meet.
#[derive(Clone, Copy, Debug)]
enum Meeting {
    /// The second Mac fetches the first's edit before it uploads.
    Fetched,
    /// Both upload before either fetches, the first one first: the cloud refuses the other.
    FirstFirst,
    SecondFirst,
}

const MEETINGS: [Meeting; 3] = [Meeting::Fetched, Meeting::FirstFirst, Meeting::SecondFirst];

fn meet(a: &mut Mac, b: &mut Mac, meeting: Meeting) {
    match meeting {
        Meeting::Fetched => {}
        Meeting::FirstFirst => {
            a.run();
            b.run();
        }
        Meeting::SecondFirst => {
            b.run();
            a.run();
        }
    }
    settle(a, b);
}

/// A small repeatable generator, so a failure names its round.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % sides
    }

    fn edit(&mut self, state: State) -> State {
        let mut edited = state;
        if self.roll(2) == 0 {
            edited.price = (self.roll(8) + 1) as f64;
        }
        if self.roll(2) == 0 {
            edited.name = NAMES[self.roll(NAMES.len())];
        }
        if self.roll(2) == 0 {
            edited.group = GROUPS[self.roll(GROUPS.len())];
        }
        edited
    }
}

/// A part changed on one Mac only is that Mac's; changed on both, one of theirs.
fn assert_merged<T: PartialEq + std::fmt::Debug>(was: T, a: T, b: T, got: T, about: &str) {
    if a == was {
        assert_eq!(got, b, "{about}");
    } else if b == was {
        assert_eq!(got, a, "{about}");
    } else {
        assert!(got == a || got == b, "{about}: {got:?} is neither");
    }
}

#[test]
fn random_edits_on_two_macs_keep_every_part_only_one_of_them_changed() {
    for seed in 0..60 {
        let mut dice = Dice(seed);
        let (mut a, mut b) = synced(&[(1, NEW)]);
        let mut was = NEW;
        // Several times on the same pair: what each merge starts from must keep up.
        for turn in 0..5 {
            let (ours, theirs) = (dice.edit(was), dice.edit(was));
            let meeting = MEETINGS[dice.roll(MEETINGS.len())];
            write(&a, &[(1, ours)]);
            write(&b, &[(1, theirs)]);
            meet(&mut a, &mut b, meeting);
            let about = format!("seed {seed} turn {turn} {meeting:?} {was:?} {ours:?} {theirs:?}");
            let got = read(&a);
            assert_eq!(got, read(&b), "{about}");
            assert_eq!(got.len(), 1, "{about}");
            assert_eq!(outbox_len(&a) + outbox_len(&b), 0, "{about}");
            let got = got[&1];
            assert_merged(was.price, ours.price, theirs.price, got.price, &about);
            assert_merged(was.name, ours.name, theirs.name, got.name, &about);
            assert_merged(was.group, ours.group, theirs.group, got.group, &about);
            was = got;
        }
    }
}

/// The cloud refuses the second Mac's upload of the very edit the first made: that counts as
/// agreed, and the next merge has to start from it.
#[test]
fn an_edit_made_alike_on_both_macs_is_where_the_next_merge_starts() {
    let (mut a, mut b) = synced(&[(1, NEW)]);
    let alike = State { price: 3.0, ..NEW };
    write(&a, &[(1, alike)]);
    write(&b, &[(1, alike)]);
    meet(&mut a, &mut b, Meeting::FirstFirst);

    // Only the first Mac moves it now; the second only names it, later.
    write(
        &a,
        &[(
            1,
            State {
                price: 4.0,
                ..alike
            },
        )],
    );
    write(
        &b,
        &[(
            1,
            State {
                name: "Low",
                ..alike
            },
        )],
    );
    meet(&mut a, &mut b, Meeting::Fetched);
    let both = State {
        price: 4.0,
        name: "Low",
        group: None,
    };
    assert_eq!(read(&a), BTreeMap::from([(1, both)]));
    assert_eq!(read(&b), read(&a));
}

/// One Mac uploads several times while the other has not looked.
#[test]
fn several_uploads_before_the_other_mac_looks_merge_with_its_edit() {
    let (mut a, mut b) = synced(&[(1, NEW)]);
    for price in [2.0, 3.0, 4.0] {
        write(&a, &[(1, State { price, ..NEW })]);
        a.run();
    }
    write(&b, &[(1, State { name: "Low", ..NEW })]);
    meet(&mut a, &mut b, Meeting::Fetched);
    let both = State {
        price: 4.0,
        name: "Low",
        group: None,
    };
    assert_eq!(read(&a), BTreeMap::from([(1, both)]));
    assert_eq!(read(&b), read(&a));
}

/// An edit beats a delete that reaches the cloud before it: the drawing comes back, filed.
#[test]
fn a_drawing_filed_after_it_was_deleted_elsewhere_comes_back_filed() {
    let filed = State {
        name: "High",
        group: Some(10),
        ..NEW
    };
    let (mut a, mut b) = synced(&[(1, NEW), (2, NEW)]);
    write(&a, &[(2, NEW)]);
    a.run();
    write(&b, &[(1, filed), (2, NEW)]);
    settle(&mut a, &mut b);
    assert_eq!(read(&a).get(&1), Some(&filed));
    assert_eq!(read(&b), read(&a));
}
