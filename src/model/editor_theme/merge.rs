//! What a list of themes held in memory and the stored one come to, when both have changed since
//! they were last the same.

use super::ThemeId;

/// `stored` with the changes that led from `before` to `mine` laid over it: what was deleted here
/// is gone, what was made or changed here is as it is here, and everything else is as stored. A
/// theme changed in both places is this side's.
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
            find(before, id).is_none() || find(mine, id).is_some()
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
    fn a_theme_changed_here_wins_over_what_happened_to_it_there() {
        let before = [(1, "a"), (2, "b")];
        let mine = [(1, "mine"), (2, "mine")];
        // One was changed there as well, the other deleted.
        assert_eq!(merged(&before, &mine, &[(1, "theirs")]), mine);
    }
}
