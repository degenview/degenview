//! What one edit did to a list of drawings, drawing by drawing, so undo takes back that edit and
//! nothing else.
//!
//! A list can change without an edit here: another tab or another computer saved the layout. A
//! step therefore puts a drawing back only while it is still as the step left it, and leaves one
//! that changed since. Pure.

use super::{Drawing, groups};
use std::collections::{HashMap, HashSet};

/// One drawing before and after an edit; `None` where it was not there.
#[derive(Clone, Debug, PartialEq)]
struct Change {
    id: u64,
    before: Option<Drawing>,
    after: Option<Drawing>,
}

/// The difference between a list of drawings (bottom first) before and after an edit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawingPatch {
    /// The drawings that were there before, in that order, then the new ones.
    changes: Vec<Change>,
    /// The ids of the whole list before and after, which is the stacking order.
    order_before: Vec<u64>,
    order_after: Vec<u64>,
    /// The drawings the edit moved, which the order alone cannot tell from those they passed.
    moved: HashSet<u64>,
    /// The drawings whose look the user chose with this edit. Such a look is its tool's next
    /// default, and so is the one that taking the edit back or repeating it puts on the drawing.
    restyled: HashSet<u64>,
    /// The stacking numbers of shared drawings the edit changed. Other charts stack by them, so
    /// the order here alone cannot give them back.
    renumbered: Renumbered,
}

/// The stacking numbers an edit changed: by drawing id, the one it had and the one it got.
pub type Renumbered = HashMap<u64, (i64, i64)>;

impl DrawingPatch {
    /// What turns `before` into `after`; `None` when they hold the same drawings in the same
    /// order. Neither list holds a ruler.
    pub fn between(before: &[Drawing], after: &[Drawing]) -> Option<Self> {
        let old = by_id(before);
        let new = by_id(after);
        let mut changes = Vec::new();
        for drawing in before {
            let id = drawing.stored_id();
            let now = new.get(&id).copied();
            if now.is_none_or(|now| !same(drawing, now)) {
                changes.push(Change {
                    id,
                    before: Some(drawing.clone()),
                    after: now.cloned(),
                });
            }
        }
        for drawing in after {
            let id = drawing.stored_id();
            if !old.contains_key(&id) {
                changes.push(Change {
                    id,
                    before: None,
                    after: Some(drawing.clone()),
                });
            }
        }
        let patch = Self {
            changes,
            order_before: ids(before),
            order_after: ids(after),
            moved: HashSet::new(),
            restyled: HashSet::new(),
            renumbered: Renumbered::new(),
        };
        (!patch.changes.is_empty() || patch.reordered()).then_some(patch)
    }

    /// The step with the drawings its edit moved.
    pub fn moving(mut self, moved: HashSet<u64>) -> Self {
        self.moved = moved;
        self
    }

    /// The step with the drawings its edit gave a chosen look.
    pub fn restyling(mut self, restyled: HashSet<u64>) -> Self {
        self.restyled = restyled;
        self
    }

    /// The drawings the edit gave a chosen look, as it left them.
    pub fn restyled(&self) -> impl Iterator<Item = &Drawing> {
        self.changes
            .iter()
            .filter(|change| self.restyled.contains(&change.id))
            .filter_map(|change| change.after.as_ref())
    }

    /// The step with the stacking numbers its edit changed.
    pub fn renumbering(mut self, renumbered: Renumbered) -> Self {
        self.renumbered = renumbered;
        self
    }

    /// The stacking numbers the edit changed.
    pub fn renumbered(&self) -> &Renumbered {
        &self.renumbered
    }

    /// The drawings the edit moved.
    pub fn moved(&self) -> &HashSet<u64> {
        &self.moved
    }

    /// Takes the edit back on `drawings`, and returns the patch that takes that back in turn.
    /// `None` when nothing of it is left to take back, and `drawings` is as it was. Rulers stay.
    ///
    /// Going back is an edit like any other: what it makes of the groups is the newest, so a
    /// computer that has the undone claim does not redo it.
    pub fn revert(&self, drawings: &mut Vec<Drawing>) -> Option<Self> {
        let (rulers, kept): (Vec<_>, Vec<_>) = std::mem::take(drawings)
            .into_iter()
            .partition(Drawing::is_ruler);
        *drawings = kept;
        let start = drawings.clone();
        let claims = groups::claims(drawings);
        // Whether the drawings the step left are still stacked as it left them.
        let stacked_as_left =
            common(&ids(drawings), &self.order_after) == common(&self.order_after, &ids(drawings));
        for change in &self.changes {
            let at = drawings.iter().position(|d| d.stored_id() == change.id);
            let as_left = match (at.map(|at| &drawings[at]), &change.after) {
                (Some(now), Some(after)) => same(now, after),
                (None, None) => true,
                _ => false,
            };
            if !as_left {
                continue;
            }
            match (at, &change.before) {
                (Some(at), Some(before)) => drawings[at] = before.clone(),
                (Some(at), None) => {
                    drawings.remove(at);
                }
                (None, Some(before)) => {
                    let at = self.place_of(change.id, drawings);
                    drawings.insert(at, before.clone());
                }
                (None, None) => {}
            }
        }
        if self.reordered() && stacked_as_left {
            self.restack(drawings);
        }
        groups::normalize(drawings);
        groups::supersede(&claims, drawings);
        let inverse = Self::between(&start, drawings).map(|step| {
            step.moving(self.moved.clone())
                .restyling(self.restyled.clone())
        });
        if inverse.is_none() {
            *drawings = start;
        }
        drawings.extend(rulers);
        inverse
    }

    /// A later restyle that counts as part of this step: each drawing ends where `later` leaves
    /// it, and one this step had not changed yet joins it. A restyle moves nothing, so the order
    /// stays this step's.
    pub fn then(&mut self, later: Self) {
        self.restyled.extend(later.restyled);
        for change in later.changes {
            match self.changes.iter_mut().find(|own| own.id == change.id) {
                Some(own) => own.after = change.after,
                None => self.changes.push(change),
            }
        }
    }

    /// Whether the edit moved drawings past each other.
    fn reordered(&self) -> bool {
        common(&self.order_before, &self.order_after)
            != common(&self.order_after, &self.order_before)
    }

    /// Where a drawing that comes back goes: above the nearest one that was below it, or else
    /// below the nearest one that was above it.
    fn place_of(&self, id: u64, drawings: &[Drawing]) -> usize {
        let at = |id: &u64| drawings.iter().position(|d| d.stored_id() == *id);
        let Some(was) = self.order_before.iter().position(|other| *other == id) else {
            return drawings.len();
        };
        let below = self.order_before[..was].iter().rev().find_map(at);
        below
            .map(|below| below + 1)
            .or_else(|| self.order_before[was + 1..].iter().find_map(at))
            .unwrap_or(drawings.len())
    }

    /// Puts the drawings the step knew back in their old order. Others keep their places.
    fn restack(&self, drawings: &mut [Drawing]) {
        let rank: HashMap<u64, usize> = self
            .order_before
            .iter()
            .enumerate()
            .map(|(rank, id)| (*id, rank))
            .collect();
        let slots: Vec<usize> = (0..drawings.len())
            .filter(|at| rank.contains_key(&drawings[*at].stored_id()))
            .collect();
        let mut ordered: Vec<Drawing> = slots.iter().map(|at| drawings[*at].clone()).collect();
        ordered.sort_by_key(|drawing| rank[&drawing.stored_id()]);
        for (at, drawing) in slots.into_iter().zip(ordered) {
            drawings[at] = drawing;
        }
    }
}

fn ids(drawings: &[Drawing]) -> Vec<u64> {
    drawings.iter().map(Drawing::stored_id).collect()
}

fn by_id(drawings: &[Drawing]) -> HashMap<u64, &Drawing> {
    drawings.iter().map(|d| (d.stored_id(), d)).collect()
}

/// The ids of `list` that `other` holds too, in `list`'s order.
fn common(list: &[u64], other: &[u64]) -> Vec<u64> {
    let other: HashSet<u64> = other.iter().copied().collect();
    list.iter()
        .copied()
        .filter(|id| other.contains(id))
        .collect()
}

/// Whether two states of a drawing are one to the user. A group's revision only counts edits, and
/// an undo raises it; the stacking number follows the order, which a step keeps on its own.
fn same(a: &Drawing, b: &Drawing) -> bool {
    fn unversioned(drawing: &Drawing) -> Drawing {
        let mut drawing = drawing.clone();
        if let Some(filing) = drawing.filing_mut() {
            filing.z = None;
            for group in &mut filing.groups {
                group.rev = 0;
            }
        }
        drawing
    }
    a == b || unversioned(a) == unversioned(b)
}

#[cfg(test)]
mod tests {
    use super::super::{DrawingCommand, apply_commands};
    use super::*;
    use crate::model::{Anchor, Tool};

    fn rectangle(id: u64, left: i64) -> Drawing {
        let corners =
            [(left, 1.0), (left + 10, 2.0)].map(|(time_ms, price)| Anchor { time_ms, price });
        Drawing::build(
            Tool::Rectangle,
            id,
            &corners,
            Tool::Rectangle.default_style(),
        )
        .expect("rectangle")
    }

    fn list(ids: &[u64]) -> Vec<Drawing> {
        ids.iter()
            .map(|id| rectangle(*id, *id as i64 * 100))
            .collect()
    }

    /// Applies `commands` and returns the step that takes them back.
    fn edit(drawings: &mut Vec<Drawing>, commands: Vec<DrawingCommand>) -> DrawingPatch {
        let before = drawings.clone();
        assert!(apply_commands(drawings, commands));
        DrawingPatch::between(&before, drawings).expect("an edit")
    }

    fn moved(id: u64, time: i64) -> DrawingCommand {
        DrawingCommand::Replace {
            id,
            drawing: rectangle(id, time),
        }
    }

    #[test]
    fn a_step_and_its_inverse_go_back_and_forth() {
        for commands in [
            vec![DrawingCommand::Add(rectangle(4, 400))],
            vec![DrawingCommand::Remove(2)],
            vec![DrawingCommand::Remove(1), DrawingCommand::Remove(3)],
            vec![moved(2, 999)],
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: 2,
            }],
            // Behind the candles: 1 where it already was in the list, 3 past the others.
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: -1,
            }],
            vec![DrawingCommand::Reorder {
                ids: vec![3],
                step: -9,
            }],
        ] {
            let start = list(&[1, 2, 3]);
            let mut drawings = start.clone();
            let step = edit(&mut drawings, commands);
            let edited = drawings.clone();
            let redo = step.revert(&mut drawings).expect("undone");
            assert_eq!(drawings, start);
            let undo = redo.revert(&mut drawings).expect("redone");
            assert_eq!(drawings, edited);
            undo.revert(&mut drawings).expect("undone again");
            assert_eq!(drawings, start);
        }
    }

    #[test]
    fn a_drawing_changed_since_is_left_as_it_is() {
        let mut drawings = list(&[1, 2]);
        let step = edit(&mut drawings, vec![moved(1, 500), moved(2, 600)]);
        drawings[0] = rectangle(1, 700);
        step.revert(&mut drawings).expect("the other is taken back");
        assert_eq!(drawings, [rectangle(1, 700), rectangle(2, 200)]);
    }

    #[test]
    fn what_arrived_from_elsewhere_survives_an_undo() {
        let mut drawings = list(&[1, 2]);
        let step = edit(&mut drawings, vec![DrawingCommand::Remove(2)]);
        drawings.push(rectangle(9, 900));
        step.revert(&mut drawings).expect("undone");
        assert_eq!(drawings, list(&[1, 2, 9]));
    }

    #[test]
    fn a_step_with_nothing_left_to_take_back_changes_nothing() {
        let mut drawings = list(&[1]);
        let step = edit(&mut drawings, vec![DrawingCommand::Add(rectangle(2, 200))]);
        drawings.pop();
        assert_eq!(step.revert(&mut drawings), None);
        assert_eq!(drawings, list(&[1]));
    }

    #[test]
    fn an_order_changed_since_is_kept() {
        let mut drawings = list(&[1, 2, 3]);
        let step = edit(
            &mut drawings,
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: 2,
            }],
        );
        drawings.swap(0, 1);
        let now = drawings.clone();
        assert_eq!(step.revert(&mut drawings), None);
        assert_eq!(drawings, now);
    }

    #[test]
    fn an_older_step_still_applies_after_an_undo_of_a_grouped_drawing() {
        use crate::model::drawings::groups::{Item, rename};
        let mut drawings = list(&[1, 2]);
        assert!(apply_commands(
            &mut drawings,
            vec![DrawingCommand::Group {
                items: vec![Item::Drawing(1), Item::Drawing(2)],
                id: 7,
                name: "A".into(),
            }],
        ));
        let first = edit(&mut drawings, vec![moved(1, 500)]);
        let before = drawings.clone();
        drawings = rename(&drawings, 7, "B");
        groups::supersede(&groups::claims(&before), &mut drawings);
        let second = DrawingPatch::between(&before, &drawings).expect("renamed");
        second.revert(&mut drawings).expect("name back");
        first.revert(&mut drawings).expect("place back");
        assert_eq!(drawings[0].anchors()[0].time_ms, 100);
    }

    #[test]
    fn a_ruler_stays_through_an_undo() {
        let mut drawings = list(&[1]);
        let step = edit(&mut drawings, vec![moved(1, 500)]);
        let ruler = Drawing::Ruler {
            id: 5,
            a: Anchor {
                time_ms: 0,
                price: 1.0,
            },
            b: Anchor {
                time_ms: 1,
                price: 2.0,
            },
            pane: None,
        };
        drawings.push(ruler.clone());
        step.revert(&mut drawings).expect("undone");
        assert_eq!(drawings, [rectangle(1, 100), ruler]);
    }
}
