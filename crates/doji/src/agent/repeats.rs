//! Notices a model going round in circles.

/// The same calls, in the same order, this many times in a row is a loop the model is not leaving.
pub const MAX_REPEATS: usize = 3;
/// The longest circle looked for, in calls: "poll" is one, "look, undo, look, undo" two.
const MAX_CIRCLE: usize = 4;

/// The calls of one run, as keys of name and arguments.
///
/// Only calls in a row count: looking again after a change (edit, compile, edit, compile) is
/// work, not a loop.
#[derive(Debug, Default)]
pub struct Repeats(Vec<String>);

impl Repeats {
    /// Takes in the next call, and says whether it completes [`MAX_REPEATS`] rounds of a circle.
    pub fn add(&mut self, key: String) -> bool {
        self.0.push(key);
        (1..=MAX_CIRCLE).any(|length| {
            let span = length * MAX_REPEATS;
            self.0.len() >= span && {
                let tail = &self.0[self.0.len() - span..];
                (length..span).all(|at| tail[at] == tail[at - length])
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where in `calls` the circle closes.
    fn closes_at(calls: &[&str]) -> Option<usize> {
        let mut repeats = Repeats::default();
        calls
            .iter()
            .position(|call| repeats.add((*call).to_owned()))
    }

    #[test]
    fn the_same_call_in_a_row_is_a_circle() {
        assert_eq!(closes_at(&["a", "a", "a"]), Some(2));
        assert_eq!(closes_at(&["b", "a", "a", "a"]), Some(3));
    }

    #[test]
    fn looking_again_between_changes_is_not() {
        let work = [
            "draw", "snap", "fix1", "snap", "fix2", "snap", "fix3", "snap",
        ];
        assert_eq!(closes_at(&work), None);
    }

    #[test]
    fn going_back_and_forth_is_a_circle_too() {
        assert_eq!(closes_at(&["a", "b", "a", "b", "a"]), None);
        assert_eq!(closes_at(&["a", "b", "a", "b", "a", "b"]), Some(5));
        let three = ["a", "b", "c", "a", "b", "c", "a", "b", "c"];
        assert_eq!(closes_at(&three), Some(8));
    }
}
