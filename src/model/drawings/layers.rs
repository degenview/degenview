//! The one stacking order of a chart's own drawings and the shared ones.
//!
//! A chart's own drawings keep the order of their list. A shared drawing has a number saying where
//! it is stacked, and an own drawing may carry one too ([`super::filing::Filing::z`]); one without
//! takes that of the own drawing below it, and the bottom one 0. At the same number the own drawing
//! is below, and of two shared ones (two tabs or computers can number theirs alike) the one with the
//! lower id. So the drawings of a chart that shares nothing carry no number, and are written as
//! before. Pure.

use std::collections::{HashMap, HashSet};

use super::{Drawing, groups};

/// How far apart numbers are handed out, leaving room to put drawings between two.
pub const GAP: i64 = 1 << 20;

/// What the order needs to know of one drawing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layer {
    /// The number it carries; `None` for an own drawing without one and a shared drawing that is
    /// new.
    pub z: Option<i64>,
    /// The id of a shared drawing; `None` for an own one.
    pub shared: Option<u64>,
    /// The edit being numbered put it where it is: it is new there, or was moved. Its number
    /// says where it used to be, so it is the one that changes.
    pub placed: bool,
    /// The outermost group of a shared drawing. A group is where its lowest drawing is, so the
    /// numbers of the others say only their order within it.
    pub group: Option<u64>,
}

/// The drawings of a chart, bottom first: its own in their order, with the shared ones where their
/// numbers put them. `shared` is in any order.
pub fn merge(own: Vec<Drawing>, mut shared: Vec<(i64, Drawing)>) -> Vec<Drawing> {
    shared.sort_by_key(|(z, drawing)| (*z, drawing.stored_id()));
    let mut shared = shared.into_iter().peekable();
    let mut all = Vec::with_capacity(own.len() + shared.len());
    let mut level = 0;
    for drawing in own {
        level = drawing
            .filing()
            .and_then(|filing| filing.z)
            .unwrap_or(level);
        while let Some((_, under)) = shared.next_if(|(z, _)| *z < level) {
            all.push(under);
        }
        all.push(drawing);
    }
    all.extend(shared.map(|(_, drawing)| drawing));
    groups::normalize(&mut all);
    all
}

/// The numbers `layers` (bottom first) need for [`merge`] to give this order again. A shared
/// drawing's number is read by every chart showing it, so one the edit did not place keeps its
/// own while the order allows; after that as few change as can. One that was moved keeps its
/// number too if that already puts it in its new place. The answer says, for each, the number it carries now: `None` only for an own
/// drawing that needs none.
pub fn number(layers: &[Layer]) -> Vec<Option<i64>> {
    // What a group holds above its lowest drawing does not take part in the stack around it.
    let mut seen = HashSet::new();
    let follows: Vec<bool> = layers
        .iter()
        .map(|layer| layer.group.is_some_and(|group| !seen.insert(group)))
        .collect();
    let spine: Vec<Layer> = layers
        .iter()
        .zip(&follows)
        .filter_map(|(layer, follows)| (!follows).then_some(*layer))
        .collect();
    let mut stack = number_stack(&spine).into_iter();
    // Where the last drawing of each group stands.
    let mut tops: HashMap<u64, Key> = HashMap::new();
    layers
        .iter()
        .zip(follows)
        .map(|(layer, follows)| {
            let number = if follows {
                let top = tops[&layer.group.expect("only a group has followers")];
                let above = layer.z.filter(|z| (*z, layer.shared) > top);
                above.or_else(|| {
                    let level = top.0;
                    Some(if (level, layer.shared) > top {
                        level
                    } else {
                        level.saturating_add(1)
                    })
                })
            } else {
                stack.next().expect("a number for each of the stack")
            };
            if let (Some(group), Some(level)) = (layer.group, number) {
                tops.insert(group, (level, layer.shared));
            }
            number
        })
        .collect()
}

/// [`number`] for drawings that each stand where their own number says.
fn number_stack(layers: &[Layer]) -> Vec<Option<i64>> {
    let mut numbers: Vec<Option<i64>> = layers.iter().map(|layer| layer.z).collect();
    if layers
        .iter()
        .all(|layer| layer.shared.is_none() && layer.z.is_none())
    {
        return numbers;
    }
    let held = levels(layers);
    let stays = longest_run(layers, &held);
    // The next drawing that stays, above each place.
    let mut above: Vec<Option<Key>> = vec![None; layers.len()];
    let mut next = None;
    for at in (0..layers.len()).rev() {
        above[at] = next;
        if stays[at] {
            next = held[at].map(|level| (level, layers[at].shared));
        }
    }

    let mut below: Option<Key> = None;
    let mut own_level = 0;
    for (at, layer) in layers.iter().enumerate() {
        let fits = |level: i64| below.is_none_or(|under| (level, layer.shared) >= under);
        let level = match (stays[at], layer.z) {
            (_, None)
                if layer.shared.is_none()
                    && fits(own_level)
                    && (stays[at] || above[at].is_none_or(|(hi, _)| own_level <= hi)) =>
            {
                own_level
            }
            (true, Some(z)) if fits(z) => z,
            (false, Some(z))
                if layer.placed
                    && fits(z)
                    && above[at].is_none_or(|hi| (z, layer.shared) <= hi) =>
            {
                z
            }
            _ => {
                let level = match (below.map(|(under, _)| under), above[at].map(|(hi, _)| hi)) {
                    (None, None) => GAP,
                    (Some(low), None) => low.saturating_add(GAP),
                    (None, Some(high)) => high.saturating_sub(GAP),
                    // The one above has to move up as well.
                    (Some(low), Some(high)) if high <= low => low.saturating_add(GAP),
                    (Some(low), Some(high)) if high - low > 1 => low + (high - low) / 2,
                    // No room left between the two.
                    _ => return spread(layers.len()),
                };
                numbers[at] = Some(level);
                level
            }
        };
        if layer.shared.is_none() {
            own_level = level;
        }
        below = Some((level, layer.shared));
    }
    numbers
}

/// Where a drawing at a level stands in the order: an own one before the shared ones of the same
/// level, and those by id. Two own drawings may hold the same key.
type Key = (i64, Option<u64>);

/// Every drawing numbered afresh.
fn spread(count: usize) -> Vec<Option<i64>> {
    (1..=count as i64).map(|at| Some(at * GAP)).collect()
}

/// The level each drawing is at now; `None` for a new shared one.
fn levels(layers: &[Layer]) -> Vec<Option<i64>> {
    let mut own_level = 0;
    layers
        .iter()
        .map(|layer| {
            if layer.shared.is_some() {
                layer.z
            } else {
                own_level = layer.z.unwrap_or(own_level);
                Some(own_level)
            }
        })
        .collect()
}

/// The drawings that keep their level: a run of them, not necessarily side by side, whose levels
/// already agree with the order, holding as many shared ones as it can and then as many own ones.
/// One the edit placed is never in it.
fn longest_run(layers: &[Layer], levels: &[Option<i64>]) -> Vec<bool> {
    let key = |at: usize| levels[at].map(|level| (level, layers[at].shared));
    // A shared drawing counts for more than all the own ones together.
    let heavy = layers.len() + 1;
    // The best run ending at or below each key: keys rise, and so do the weights.
    let mut ends: Vec<(Key, usize, usize)> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; layers.len()];
    for (at, below) in before.iter_mut().enumerate() {
        let Some(level) = key(at).filter(|_| !layers[at].placed) else {
            continue;
        };
        let under = ends.partition_point(|(end, ..)| *end <= level);
        let (weight, last) = under
            .checked_sub(1)
            .map_or((0, None), |lower| (ends[lower].1, Some(ends[lower].2)));
        *below = last;
        let weight = weight + if level.1.is_some() { heavy } else { 1 };
        // Nothing to keep if a run as good already ends here or lower.
        if under
            .checked_sub(1)
            .is_some_and(|lower| ends[lower].1 >= weight)
        {
            continue;
        }
        let from = ends.partition_point(|(end, ..)| *end < level);
        let beaten = ends[from..]
            .iter()
            .take_while(|(_, best, _)| *best <= weight)
            .count();
        ends.splice(from..from + beaten, [(level, weight, at)]);
    }
    let mut stays = vec![false; layers.len()];
    let mut at = ends.last().map(|end| end.2);
    while let Some(here) = at {
        stays[here] = true;
        at = before[here];
    }
    stays
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(z: Option<i64>) -> Layer {
        Layer {
            z,
            shared: None,
            placed: false,
            group: None,
        }
    }

    fn shared(z: i64) -> Layer {
        Layer {
            z: Some(z),
            shared: Some(UNSET),
            placed: false,
            group: None,
        }
    }

    /// The same, put where it is by the edit.
    fn moved(layer: Layer) -> Layer {
        Layer {
            placed: true,
            ..layer
        }
    }

    const NEW: Layer = Layer {
        z: None,
        shared: Some(UNSET),
        placed: true,
        group: None,
    };

    /// A shared drawing's id before [`with_ids`] gives it one.
    const UNSET: u64 = u64::MAX;

    /// `layers` with an id for every shared one, rising with its place.
    fn with_ids(layers: &[Layer]) -> Vec<Layer> {
        layers
            .iter()
            .enumerate()
            .map(|(at, layer)| Layer {
                shared: layer
                    .shared
                    .map(|id| if id == UNSET { at as u64 } else { id }),
                ..*layer
            })
            .collect()
    }

    /// The order [`merge`] would give `layers` numbered so, as places in `layers`.
    fn merged(layers: &[Layer], numbers: &[Option<i64>]) -> Vec<usize> {
        let mut level = 0;
        let own: Vec<(i64, usize)> = (0..layers.len())
            .filter(|at| layers[*at].shared.is_none())
            .map(|at| {
                level = numbers[at].unwrap_or(level);
                (level, at)
            })
            .collect();
        let mut rest: Vec<(i64, u64, usize)> = (0..layers.len())
            .filter_map(|at| {
                let id = layers[at].shared?;
                Some((numbers[at].expect("a shared drawing has a number"), id, at))
            })
            .collect();
        rest.sort_unstable();
        let mut rest = rest.into_iter().peekable();
        let mut order = Vec::new();
        for (level, at) in own {
            while let Some((_, _, under)) = rest.next_if(|(z, ..)| *z < level) {
                order.push(under);
            }
            order.push(at);
        }
        order.extend(rest.map(|(.., at)| at));
        gathered(layers, order)
    }

    /// `order` with each group brought to where its lowest drawing is.
    fn gathered(layers: &[Layer], order: Vec<usize>) -> Vec<usize> {
        let mut seen = HashSet::new();
        let mut gathered = Vec::new();
        for at in &order {
            match layers[*at].group {
                None => gathered.push(*at),
                Some(group) if seen.insert(group) => {
                    gathered.extend(order.iter().filter(|of| layers[**of].group == Some(group)))
                }
                Some(_) => {}
            }
        }
        gathered
    }

    fn changed(layers: &[Layer], numbers: &[Option<i64>]) -> usize {
        layers
            .iter()
            .zip(numbers)
            .filter(|(layer, number)| layer.z != **number)
            .count()
    }

    fn keeps_order(layers: &[Layer]) -> usize {
        let layers = &with_ids(layers);
        let numbers = number(layers);
        let expected: Vec<usize> = (0..layers.len()).collect();
        assert_eq!(merged(layers, &numbers), expected, "{layers:?} {numbers:?}");
        changed(layers, &numbers)
    }

    #[test]
    fn a_chart_that_shares_nothing_is_left_without_numbers() {
        assert_eq!(keeps_order(&[own(None), own(None), own(None)]), 0);
    }

    #[test]
    fn a_new_shared_drawing_goes_on_top_and_nothing_else_changes() {
        assert_eq!(keeps_order(&[own(None), own(None), NEW]), 1);
        assert_eq!(keeps_order(&[own(None), shared(GAP), NEW]), 1);
        assert_eq!(keeps_order(&[NEW]), 1);
    }

    #[test]
    fn an_own_drawing_made_above_a_shared_one_is_numbered() {
        assert_eq!(keeps_order(&[own(None), shared(GAP), own(None)]), 1);
    }

    #[test]
    fn bringing_one_to_the_front_or_back_renumbers_only_it() {
        let [a, b, c] = [shared(GAP), shared(2 * GAP), shared(3 * GAP)];
        assert_eq!(keeps_order(&[b, c, moved(a)]), 1);
        assert_eq!(keeps_order(&[moved(c), a, b]), 1);
        assert_eq!(keeps_order(&[b, moved(a), c]), 1);
        assert_eq!(keeps_order(&[moved(shared(GAP)), own(None), own(None)]), 1);
        assert_eq!(keeps_order(&[own(None), own(None), moved(shared(-GAP))]), 1);
    }

    #[test]
    fn a_moved_drawing_already_numbered_for_its_place_keeps_its_number() {
        let layers = [shared(GAP), moved(shared(2 * GAP)), shared(3 * GAP)];
        assert_eq!(keeps_order(&layers), 0);
    }

    #[test]
    fn a_new_own_drawing_leaves_the_shared_ones_their_numbers() {
        let layers = with_ids(&[shared(GAP), moved(own(None)), moved(own(None))]);
        assert_eq!(number(&layers)[0], Some(GAP));
        keeps_order(&layers);
        let layers = with_ids(&[shared(GAP), shared(2 * GAP), moved(own(None))]);
        assert_eq!(number(&layers)[..2], [Some(GAP), Some(2 * GAP)]);
        keeps_order(&layers);
    }

    #[test]
    fn a_shared_number_outlives_the_own_ones_it_disagrees_with() {
        // The own drawing that gave the upper one its level is gone.
        let layers = with_ids(&[shared(GAP), own(None), own(None)]);
        assert_eq!(number(&layers)[0], Some(GAP));
        keeps_order(&layers);
    }

    #[test]
    fn a_shared_drawing_between_two_own_ones_numbers_the_upper_one() {
        keeps_order(&[own(None), NEW, own(None)]);
        keeps_order(&[
            own(None),
            shared(GAP),
            own(None),
            shared(GAP / 2),
            own(None),
        ]);
    }

    #[test]
    fn with_no_room_left_everything_is_spread_out_again() {
        keeps_order(&[shared(5), NEW, shared(6)]);
        let tied = |id| Layer {
            shared: Some(id),
            ..shared(7)
        };
        assert_eq!(keeps_order(&[tied(3), tied(9)]), 0, "ids tell them apart");
        assert!(keeps_order(&[tied(9), tied(3)]) > 0);
    }

    fn grouped(layer: Layer) -> Layer {
        Layer {
            group: Some(1),
            ..layer
        }
    }

    #[test]
    fn the_numbers_above_a_groups_lowest_drawing_leave_the_others_theirs() {
        // Its upper drawing was numbered on a chart without the two between.
        let layers = [
            grouped(shared(GAP)),
            grouped(shared(6 * GAP)),
            shared(2 * GAP),
            shared(3 * GAP),
        ];
        assert_eq!(keeps_order(&layers), 0);
        // A drawing below the lowest one would take the group with it, so it moves up.
        let layers = [
            grouped(shared(2 * GAP)),
            grouped(moved(shared(GAP))),
            shared(3 * GAP),
        ];
        assert_eq!(keeps_order(&layers), 1);
    }

    #[test]
    fn any_shuffle_of_a_stack_comes_back_in_that_order() {
        let stack = [
            own(None),
            shared(GAP),
            own(Some(2 * GAP)),
            own(None),
            shared(3 * GAP),
            NEW,
        ];
        let mut seed = 7_u64;
        for _ in 0..500 {
            let mut layers = stack.to_vec();
            for at in (1..layers.len()).rev() {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                layers.swap(at, (seed >> 33) as usize % (at + 1));
            }
            keeps_order(&layers);
        }
    }
}
