//! The one stacking order of a chart's own drawings and the shared ones.
//!
//! A chart's own drawings keep the order of their list. A shared drawing has a number saying where
//! it is stacked, and an own drawing may carry one too ([`super::filing::Filing::z`]); one without
//! takes that of the own drawing below it, and the bottom one 0. At the same number the own drawing
//! is below. So the drawings of a chart that shares nothing carry no number, and are written as
//! before. Pure.

use super::{Drawing, groups};

/// How far apart numbers are handed out, leaving room to put drawings between two.
pub const GAP: i64 = 1 << 20;

/// What the order needs to know of one drawing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layer {
    /// The number it carries; `None` for an own drawing without one and a shared drawing that is
    /// new.
    pub z: Option<i64>,
    pub shared: bool,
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

/// The numbers `layers` (bottom first) need for [`merge`] to give this order again, changing as
/// few as it can. The answer says, for each, the number it carries now: `None` only for an own
/// drawing that needs none.
pub fn number(layers: &[Layer]) -> Vec<Option<i64>> {
    let mut numbers: Vec<Option<i64>> = layers.iter().map(|layer| layer.z).collect();
    if layers
        .iter()
        .all(|layer| !layer.shared && layer.z.is_none())
    {
        return numbers;
    }
    let held = levels(layers);
    let stays = longest_run(layers, &held);
    // The level of the next drawing that stays, above each place.
    let mut above = vec![None; layers.len()];
    let mut next = None;
    for at in (0..layers.len()).rev() {
        above[at] = next;
        if stays[at] {
            next = held[at];
        }
    }

    let mut below: Option<(i64, bool)> = None;
    let mut own_level = 0;
    for (at, layer) in layers.iter().enumerate() {
        let fits = |level: i64| {
            below.is_none_or(|(under, shared)| level > under || (level == under && !shared))
        };
        let level = match (stays[at], layer.z) {
            (_, None)
                if !layer.shared
                    && fits(own_level)
                    && (stays[at] || above[at].is_none_or(|hi| own_level <= hi)) =>
            {
                own_level
            }
            (true, Some(z)) if fits(z) => z,
            _ => {
                let level = match (below.map(|(under, _)| under), above[at]) {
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
        if !layer.shared {
            own_level = level;
        }
        below = Some((level, layer.shared));
    }
    numbers
}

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
            if layer.shared {
                layer.z
            } else {
                own_level = layer.z.unwrap_or(own_level);
                Some(own_level)
            }
        })
        .collect()
}

/// The most drawings that can keep their level: the longest run of them, not necessarily side by
/// side, whose levels already agree with the order.
fn longest_run(layers: &[Layer], levels: &[Option<i64>]) -> Vec<bool> {
    // At the same level an own drawing comes before a shared one.
    let key = |at: usize| levels[at].map(|level| (level, layers[at].shared));
    // `ends[n]` is the drawing that ends the lowest run of n + 1.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; layers.len()];
    for (at, below) in before.iter_mut().enumerate() {
        let Some(level) = key(at) else {
            continue;
        };
        let length = ends.partition_point(|end| {
            key(*end).is_some_and(|end| end < level || (end == level && !level.1))
        });
        *below = length.checked_sub(1).map(|shorter| ends[shorter]);
        if length == ends.len() {
            ends.push(at);
        } else {
            ends[length] = at;
        }
    }
    let mut stays = vec![false; layers.len()];
    let mut at = ends.last().copied();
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
        Layer { z, shared: false }
    }

    fn shared(z: i64) -> Layer {
        Layer {
            z: Some(z),
            shared: true,
        }
    }

    const NEW: Layer = Layer {
        z: None,
        shared: true,
    };

    /// The order [`merge`] would give `layers` numbered so, as places in `layers`.
    fn merged(layers: &[Layer], numbers: &[Option<i64>]) -> Vec<usize> {
        let mut level = 0;
        let own: Vec<(i64, usize)> = (0..layers.len())
            .filter(|at| !layers[*at].shared)
            .map(|at| {
                level = numbers[at].unwrap_or(level);
                (level, at)
            })
            .collect();
        let mut rest: Vec<(i64, usize)> = (0..layers.len())
            .filter(|at| layers[*at].shared)
            .map(|at| (numbers[at].expect("a shared drawing has a number"), at))
            .collect();
        rest.sort_unstable();
        let mut rest = rest.into_iter().peekable();
        let mut order = Vec::new();
        for (level, at) in own {
            while let Some((_, under)) = rest.next_if(|(z, _)| *z < level) {
                order.push(under);
            }
            order.push(at);
        }
        order.extend(rest.map(|(_, at)| at));
        order
    }

    fn changed(layers: &[Layer], numbers: &[Option<i64>]) -> usize {
        layers
            .iter()
            .zip(numbers)
            .filter(|(layer, number)| layer.z != **number)
            .count()
    }

    fn keeps_order(layers: &[Layer]) -> usize {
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
        assert_eq!(keeps_order(&[b, c, a]), 1);
        assert_eq!(keeps_order(&[c, a, b]), 1);
        assert_eq!(keeps_order(&[b, a, c]), 1);
        assert_eq!(keeps_order(&[shared(GAP), own(None), own(None)]), 1);
        assert_eq!(keeps_order(&[own(None), own(None), shared(-GAP)]), 1);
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
        keeps_order(&[shared(7), shared(7)]);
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
