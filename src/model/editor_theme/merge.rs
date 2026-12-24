//! What a list of themes held in memory and the stored one come to, when both have changed since
//! they were last the same.

use super::ThemeId;
use std::collections::HashMap;

/// `stored` with the changes that led from `before` to `mine` laid over it: what was made or changed
/// here is as it is here, what was deleted here is gone, and everything else is as stored. A theme
/// changed in both places is this side's. An edit beats a delete, as it does in iCloud Sync: a theme
/// deleted here but changed there stays, and one deleted there but changed here stays too.
pub fn lay_over<T: Clone + PartialEq>(
    before: &[T],
    mine: &[T],
    stored: &[T],
    id: impl Fn(&T) -> ThemeId,
) -> Vec<T> {
    let find = |themes: &[T], wanted: ThemeId| themes.iter().position(|theme| id(theme) == wanted);
    let mut merged: Vec<T> = stored
        .iter()
        .filter(|theme| {
            let id = id(theme);
            find(before, id).is_none_or(|at| before[at] != **theme) || find(mine, id).is_some()
        })
        .cloned()
        .collect();
    for theme in mine {
        let wanted = id(theme);
        if find(before, wanted).is_some_and(|at| before[at] == *theme) {
            continue;
        }
        match find(&merged, wanted) {
            Some(at) => merged[at] = theme.clone(),
            None => merged.push(theme.clone()),
        }
    }
    merged
}

/// Counts, per theme, the times a merge gave one this side held as something else, so an editor open
/// on it knows that its "Reset Changes" would now undo somebody else's work.
pub fn note_arrivals<T: PartialEq>(
    mine: &[T],
    merged: &[T],
    id: impl Fn(&T) -> ThemeId,
    arrivals: &mut HashMap<ThemeId, u64>,
) {
    for theme in merged {
        let wanted = id(theme);
        if mine.iter().any(|held| id(held) == wanted && held != theme) {
            *arrivals.entry(wanted).or_default() += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Theme = (ThemeId, &'static str);

    fn merged(before: &[Theme], mine: &[Theme], stored: &[Theme]) -> Vec<Theme> {
        lay_over(before, mine, stored, |theme| theme.0)
    }

    #[test]
    fn both_sides_changes_are_kept() {
        let before = [(1, "a"), (2, "b"), (3, "c"), (4, "d")];
        // Here 1 was changed, 2 deleted and 5 made; there 3 was changed, 4 deleted and 6 made.
        let mine = [(1, "A"), (3, "c"), (4, "d"), (5, "e")];
        let stored = [(1, "a"), (2, "b"), (3, "C"), (6, "f")];
        assert_eq!(
            merged(&before, &mine, &stored),
            [(1, "A"), (3, "C"), (6, "f"), (5, "e")]
        );
    }

    #[test]
    fn an_edit_beats_a_delete_from_either_side() {
        let before = [(1, "a"), (2, "b")];
        assert_eq!(
            merged(&before, &[(2, "b")], &[(1, "A"), (2, "b")]),
            [(1, "A"), (2, "b")]
        );
        assert_eq!(
            merged(&before, &[(1, "A"), (2, "b")], &[(2, "b")]),
            [(2, "b"), (1, "A")]
        );
    }

    #[test]
    fn a_theme_changed_here_wins_over_what_happened_to_it_there() {
        let before = [(1, "a"), (2, "b")];
        let mine = [(1, "mine"), (2, "mine")];
        // One was changed there as well, the other deleted.
        assert_eq!(merged(&before, &mine, &[(1, "theirs")]), mine);
    }
}
