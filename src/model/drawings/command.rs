//! The edits a chart's drawings take, and applying a batch of them.

use super::{Drawing, filing, groups, synced};
use std::collections::HashSet;

/// A mutation the renderer requests. The workspace applies it against the undo
/// stack; the renderer never mutates the model directly.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawingCommand {
    Add(Drawing),
    Replace {
        id: u64,
        drawing: Drawing,
    },
    /// Stores a move: each drawing goes from what the move started from to where it ended, and
    /// only if every one is still what it started from. An undo, another Mac or an MCP client
    /// may have changed one since.
    ReplaceUnchanged(Vec<(Drawing, Drawing)>),
    /// A restyle: like `Replace`, but consecutive restyles of one drawing in quick succession
    /// (dragging a colour picker) merge into one undo step.
    Style {
        id: u64,
        drawing: Drawing,
        /// The tool's next drawing starts with this look. Not for a restyle of several at once,
        /// however many of them the control reached.
        remember: bool,
    },
    Remove(u64),
    /// Moves a drawing in the stacking order: positive steps bring it forward (later, drawn
    /// over more), negative send it back. A group beside it is one step.
    Reorder {
        ids: Vec<u64>,
        step: i32,
    },
    /// Puts `items` into a new group `id` ([`groups::create`]).
    Group {
        items: Vec<groups::Item>,
        id: u64,
        name: String,
    },
    /// Moves drawings and groups in the Object Tree ([`groups::move_to`]).
    Move {
        items: Vec<groups::Item>,
        place: groups::Place,
    },
    RenameGroup {
        id: u64,
        name: String,
    },
    /// Shares the drawing `id` as far as `reach`, or makes it the chart's own again. It takes
    /// `new_id` when that moves it between the chart's own and the shared ones, which are
    /// numbered apart; else `new_id` is `id`.
    Share {
        id: u64,
        new_id: u64,
        reach: Option<synced::Reach>,
    },
    /// The user's own name for a drawing, by the id it is stored with; empty takes it away.
    RenameDrawing {
        id: u64,
        name: String,
    },
}

/// Applies a batch of commands to a chart's drawings. Returns whether anything other than the
/// transient ruler changed, which is what makes the batch one undo step: a batch that only
/// adds a ruler, replaces a drawing with itself or names one that is gone is no edit at all.
pub fn apply_commands(drawings: &mut Vec<Drawing>, commands: Vec<DrawingCommand>) -> bool {
    let mut changed = false;
    // What the groups were, so what this edit makes of them counts as newer.
    let was = groups::claims(drawings);
    for command in commands {
        match command {
            DrawingCommand::Add(drawing) => {
                changed |= !drawing.is_ruler();
                // A copy of a grouped drawing joins its group at the top, not the stack's.
                let group = drawing
                    .filing()
                    .and_then(|filing| filing.groups.last())
                    .map(|group| group.id);
                let top_of_group = group.and_then(|group| {
                    drawings
                        .iter()
                        .rposition(|d| d.filing().is_some_and(|filing| filing.is_in(group)))
                });
                match top_of_group {
                    Some(index) => drawings.insert(index + 1, drawing),
                    None => drawings.push(drawing),
                }
            }
            DrawingCommand::ReplaceUnchanged(moved) => {
                if !moved.iter().all(|(from, _)| drawings.contains(from)) {
                    continue;
                }
                for (from, to) in moved {
                    if let Some(slot) = drawings.iter_mut().find(|d| **d == from) {
                        changed |= *slot != to && !slot.is_ruler();
                        *slot = to;
                    }
                }
            }
            DrawingCommand::Replace { id, mut drawing }
            | DrawingCommand::Style {
                id, mut drawing, ..
            } => {
                let Some(slot) = drawings.iter_mut().find(|d| d.id() == id) else {
                    continue;
                };
                // Filing is the tree's to change: an edit made from an older copy (an open
                // dialog, an agent's plan) must not move the drawing back.
                if let (Some(kept), Some(filing)) = (slot.filing(), drawing.filing_mut()) {
                    filing.clone_from(kept);
                }
                if *slot != drawing {
                    changed |= !slot.is_ruler();
                    *slot = drawing;
                }
            }
            DrawingCommand::Remove(id) => {
                let before = drawings.len();
                let ruler = drawings.iter().any(|d| d.id() == id && d.is_ruler());
                // By the id a row was saved with, so one this version cannot read can be deleted.
                drawings.retain(|d| d.stored_id() != id);
                changed |= drawings.len() != before && !ruler;
            }
            DrawingCommand::Share { id, new_id, reach } => {
                let Some(slot) = drawings
                    .iter_mut()
                    .find(|d| d.id() == id && d.filing().is_some())
                else {
                    continue;
                };
                let mut shared = slot.clone().with_id(new_id);
                if let Some(filing) = shared.filing_mut() {
                    filing.reach = reach;
                }
                changed |= *slot != shared;
                *slot = shared;
            }
            DrawingCommand::Reorder { ids, step } => {
                let ids: Vec<u64> = ids
                    .into_iter()
                    .filter(|id| drawings.iter().any(|d| d.id() == *id && !d.is_ruler()))
                    .collect();
                changed |= groups::restack(drawings, &ids, step);
            }
            DrawingCommand::Group { items, id, name } => {
                let grouped = groups::create(drawings, &items, id, &name);
                changed |= replace_list(drawings, grouped);
            }
            DrawingCommand::Move { items, place } => {
                let moved = groups::move_to(drawings, &items, place);
                changed |= replace_list(drawings, moved);
            }
            DrawingCommand::RenameGroup { id, name } => {
                let renamed = groups::rename(drawings, id, &name);
                changed |= replace_list(drawings, Some(renamed));
            }
            DrawingCommand::RenameDrawing { id, name } => {
                let filing = drawings
                    .iter_mut()
                    .find(|d| d.stored_id() == id)
                    .and_then(Drawing::filing_mut);
                let name = filing::clean_name(&name);
                if let Some(filing) = filing.filter(|filing| filing.name != name) {
                    filing.name = name;
                    changed = true;
                }
            }
        }
    }
    if changed {
        groups::normalize(drawings);
        groups::supersede(&was, drawings);
    }
    changed
}

/// The drawings `commands` move among `drawings`, as opposed to those they only pass.
pub fn moved_by(commands: &[DrawingCommand], drawings: &[Drawing]) -> HashSet<u64> {
    let mut moved = HashSet::new();
    let mut take = |items: &[groups::Item]| {
        for item in items {
            match item {
                groups::Item::Drawing(id) => {
                    moved.insert(*id);
                }
                groups::Item::Group(group) => moved.extend(
                    drawings
                        .iter()
                        .filter(|d| {
                            d.filing()
                                .is_some_and(|f| f.groups.iter().any(|claim| claim.id == *group))
                        })
                        .map(Drawing::stored_id),
                ),
            }
        }
    };
    for command in commands {
        match command {
            DrawingCommand::Reorder { ids, .. } => {
                take(
                    &ids.iter()
                        .copied()
                        .map(groups::Item::Drawing)
                        .collect::<Vec<_>>(),
                );
            }
            DrawingCommand::Group { items, .. } | DrawingCommand::Move { items, .. } => take(items),
            _ => {}
        }
    }
    moved
}

/// Takes the list a group operation made; `None` is a refusal. Returns whether it differs.
fn replace_list(drawings: &mut Vec<Drawing>, next: Option<Vec<Drawing>>) -> bool {
    match next {
        Some(next) if next != *drawings => {
            *drawings = next;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::Anchor;
    use crate::model::drawings::style::DrawingStyle;
    use crate::model::drawings::tool::Tool;

    fn anchor(time_ms: i64, price: f64) -> Anchor {
        Anchor { time_ms, price }
    }

    fn rect(id: u64) -> Drawing {
        Drawing::build(
            Tool::Rectangle,
            id,
            &[anchor(0, 1.0), anchor(10, 2.0)],
            DrawingStyle::default(),
        )
        .unwrap()
    }

    #[test]
    fn commands_apply_in_order_and_report_real_edits_only() {
        let mut drawings = vec![rect(1), rect(2), rect(3)];
        // A no-op batch changes nothing and is no edit.
        assert!(!apply_commands(
            &mut drawings,
            vec![
                DrawingCommand::Replace {
                    id: 2,
                    drawing: rect(2)
                },
                DrawingCommand::Replace {
                    id: 99,
                    drawing: rect(99)
                },
                DrawingCommand::Remove(99),
                DrawingCommand::Reorder {
                    ids: vec![99],
                    step: 1,
                },
            ]
        ));
        assert_eq!(drawings.len(), 3);
        // A real batch reports one change, however many commands it holds.
        let mut moved = rect(2);
        moved.set_locked(true);
        assert!(apply_commands(
            &mut drawings,
            vec![
                DrawingCommand::Replace {
                    id: 2,
                    drawing: moved
                },
                DrawingCommand::Add(rect(4)),
                DrawingCommand::Remove(1),
            ]
        ));
        let ids: Vec<u64> = drawings.iter().map(Drawing::id).collect();
        assert_eq!(ids, vec![2, 3, 4]);
        assert!(drawings[0].locked());
    }

    #[test]
    fn reordering_moves_a_drawing_through_the_stack_and_stops_at_the_ends() {
        let mut drawings = vec![rect(1), rect(2), rect(3)];
        assert!(apply_commands(
            &mut drawings,
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: 1
            }]
        ));
        assert_eq!(
            drawings.iter().map(Drawing::id).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        assert!(apply_commands(
            &mut drawings,
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: 99
            }]
        ));
        assert_eq!(
            drawings.iter().map(Drawing::id).collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert!(!apply_commands(
            &mut drawings,
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: 1
            }]
        ));
        assert!(apply_commands(
            &mut drawings,
            vec![DrawingCommand::Reorder {
                ids: vec![1],
                step: -9
            }]
        ));
        assert_eq!(
            drawings.iter().map(Drawing::id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn a_ruler_is_never_an_edit() {
        let ruler = Drawing::Ruler {
            id: 9,
            a: anchor(0, 1.0),
            b: anchor(5, 2.0),
            pane: None,
        };
        let mut drawings = vec![rect(1)];
        assert!(!apply_commands(
            &mut drawings,
            vec![DrawingCommand::Add(ruler.clone())]
        ));
        assert_eq!(drawings.len(), 2);
        let mut longer = ruler;
        longer.anchors_mut()[1].price = 7.0;
        assert!(!apply_commands(
            &mut drawings,
            vec![DrawingCommand::Replace {
                id: 9,
                drawing: longer
            }]
        ));
        assert!(!apply_commands(
            &mut drawings,
            vec![DrawingCommand::Remove(9)]
        ));
        assert_eq!(drawings.len(), 1);
    }
}
