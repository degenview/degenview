//! When to ask a venue what an order would do, and whether its answer may still be acted on.
//!
//! The sheet asks once what is typed is complete and has stopped changing for a moment. It asks
//! again when the answer is too old, and a few times when it was a refusal, whose reason may pass.
//! An order is never reviewed on an answer that is missing, failed, refused it, or is stale. (A
//! venue's order endpoint may not require a preview; this is this application's rule, so a real
//! order is never sent on a guess.)

use std::time::{Duration, Instant, SystemTime};

use super::draft::PreviewResult;
use super::task::Task;
use degenview_brokers::model::preview::{PREVIEW_FRESH, PreviewAnswer, PreviewGate, preview_gate};

type Answer = Result<PreviewResult, String>;

/// A moment on two clocks. The steady one stops while the computer sleeps, and the wall clock can be
/// set to anything, so neither alone says how old an answer is.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    steady: Instant,
    wall: SystemTime,
}

impl Moment {
    pub fn now() -> Self {
        Self {
            steady: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// How long ago `earlier` was, by the clock that says longer. `None` when the wall clock was set
    /// back since: then nobody knows.
    fn since(self, earlier: Self) -> Option<Duration> {
        let wall = self.wall.duration_since(earlier.wall).ok()?;
        Some(wall.max(self.steady.duration_since(earlier.steady)))
    }
}

/// What the venue said, and when. The sheet reads an answer when it is next drawn, which can be long
/// after it came.
struct Answered {
    answer: Answer,
    /// When the venue was asked: what it says is about the market of that moment, or little later.
    asked: Moment,
    /// When the answer was read, which a pause before the next question counts from: a venue that
    /// takes long is not asked again at once.
    read: Instant,
}

#[derive(Default)]
pub struct PreviewSlot {
    key: String,
    due: Option<Instant>,
    /// The question that is out, and when it was asked.
    task: Option<(Task<Answer>, Moment)>,
    answer: Option<Answered>,
    /// How many refusals of this very order came one after the other.
    refused: usize,
    /// When this very order was last asked about, whatever became of the answer.
    last_asked: Option<Instant>,
}

/// The least time between two questions about the same order that nobody asked for. An order at the
/// edge of what the account can pay is complete and incomplete by turns as the price moves.
const ASK_GAP: Duration = Duration::from_secs(5);

/// How long each refusal in a row stands before the venue is asked again: what passes in a moment is
/// seen soon, and the requests a venue allows are not spent on what does not. After the last one only
/// the user asks again, since most refusals (not enough money, too small an order) do not pass by
/// themselves.
const REFUSAL_STANDS: [Duration; 9] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
];

impl PreviewSlot {
    /// Whether the venue refused the order so often that it is no longer asked by itself.
    pub fn gave_up(&self) -> bool {
        self.result().is_some_and(|preview| !preview.accepted) && self.pause().is_none()
    }

    /// How long the latest refusal stands. `None` after the last one.
    fn pause(&self) -> Option<Duration> {
        REFUSAL_STANDS.get(self.refused.saturating_sub(1)).copied()
    }

    /// Whether the answer has stood long enough for the venue to be asked again by itself. Never
    /// where only the user asks again: the venue could not be asked, or it kept refusing.
    fn has_stood(&self, answered: &Answered, now: Moment) -> bool {
        match &answered.answer {
            Ok(preview) if preview.accepted => now
                .since(answered.asked)
                .is_none_or(|age| age > PREVIEW_FRESH),
            Ok(_) => self
                .pause()
                .is_some_and(|pause| now.steady.duration_since(answered.read) > pause),
            Err(_) => false,
        }
    }

    /// Called every frame. `complete` is whether the draft can be asked about; `key` identifies
    /// exactly what would be asked (the venue, the market and what is typed). `may_repeat` is whether
    /// an order that was asked about before may be asked about again now (not while it is being sent,
    /// or while nobody can see the answer). `ask` starts the question. Returns whether something is
    /// waiting on the venue, so the caller keeps repainting.
    pub fn sync(
        &mut self,
        key: &str,
        complete: bool,
        may_repeat: bool,
        now: Moment,
        debounce: Duration,
        ask: impl FnOnce() -> Task<Answer>,
    ) -> bool {
        if key != self.key {
            *self = Self {
                key: key.to_owned(),
                ..Self::default()
            };
        }
        if let Some((task, asked)) = &mut self.task
            && let Some(answer) = task.poll()
        {
            let is_refused = matches!(answer, Ok(preview) if !preview.accepted);
            self.refused = if is_refused { self.refused + 1 } else { 0 };
            self.answer = Some(Answered {
                answer: answer.clone(),
                asked: *asked,
                read: now.steady,
            });
            self.task = None;
        }
        if !complete {
            // Nothing is asked, and nothing that would allow the order is kept. A refusal or a
            // failure stays, so that an order that is complete again a moment later is not a new one.
            self.due = None;
            if self.result().is_some_and(|preview| preview.accepted) {
                self.answer = None;
            }
            return false;
        }
        if self.task.is_none() && self.due.is_none() {
            self.due = match (&self.answer, self.last_asked) {
                (None, None) => Some(now.steady + debounce),
                (None, Some(last)) if may_repeat => {
                    // Without a debounce the venue is this app, which a question costs nothing.
                    let gap = if debounce.is_zero() {
                        debounce
                    } else {
                        ASK_GAP
                    };
                    Some((now.steady + debounce).max(last + gap))
                }
                // An answer that has aged is asked for again, and stands until the next one is there.
                (Some(answered), _) if may_repeat && self.has_stood(answered, now) => {
                    Some(now.steady)
                }
                _ => None,
            };
        }
        if self.task.is_none() && self.due.is_some_and(|due| now.steady >= due) {
            self.task = Some((ask(), now));
            self.last_asked = Some(now.steady);
            self.due = None;
        }
        self.task.is_some() || self.due.is_some()
    }

    /// Drops what the venue said and any question that is out, because the venue is not ready: the
    /// order is asked about anew once it is. How often it was refused is kept, so a connection that
    /// comes and goes does not start the count over.
    pub fn forget_answer(&mut self) {
        self.due = None;
        self.task = None;
        self.answer = None;
    }

    /// Asks again at once ("Try again").
    pub fn retry(&mut self, now: Moment) {
        self.forget_answer();
        self.refused = 0;
        self.due = Some(now.steady);
    }

    /// Makes the answer older than it is, for a test that draws the sheet and cannot wait. False
    /// while another answer is on its way, which would take its place.
    #[cfg(test)]
    pub fn age(&mut self, by: Duration) -> bool {
        let (None, Some(answered)) = (&self.task, &mut self.answer) else {
            return false;
        };
        for at in [&mut answered.asked.steady, &mut answered.read] {
            *at = at.checked_sub(by).expect("the clock goes back that far");
        }
        answered.asked.wall -= by;
        true
    }

    pub fn result(&self) -> Option<&PreviewResult> {
        self.answer.as_ref()?.answer.as_ref().ok()
    }

    pub fn gate(&self, now: Moment) -> PreviewGate {
        let Some(answered) = &self.answer else {
            return PreviewGate::Waiting;
        };
        match &answered.answer {
            Err(text) => preview_gate(PreviewAnswer::Failed(text.clone()), None),
            Ok(preview) if preview.accepted => {
                preview_gate(PreviewAnswer::Accepted, now.since(answered.asked))
            }
            Ok(_) => preview_gate(PreviewAnswer::Problems, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both clocks go on together.
    impl std::ops::Add<Duration> for Moment {
        type Output = Self;

        fn add(self, by: Duration) -> Self {
            Self {
                steady: self.steady + by,
                wall: self.wall + by,
            }
        }
    }

    fn accepted() -> Answer {
        Ok(PreviewResult {
            accepted: true,
            ..PreviewResult::default()
        })
    }

    const DEBOUNCE: Duration = Duration::from_millis(400);

    #[test]
    fn nothing_is_asked_until_the_order_is_complete_and_has_settled() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        let mut asked = 0;
        // Incomplete: never asked, and a gate that waits.
        assert!(!slot.sync("a", false, true, t0, DEBOUNCE, || unreachable!()));
        assert_eq!(slot.gate(t0), PreviewGate::Waiting);
        // Complete, but still within the debounce.
        assert!(slot.sync("a", true, true, t0, DEBOUNCE, || {
            asked += 1;
            Task::ready(accepted())
        }));
        assert_eq!(asked, 0);
        // After it: asked once, answered at once, and not asked again.
        slot.sync("a", true, true, t0 + DEBOUNCE, DEBOUNCE, || {
            asked += 1;
            Task::ready(accepted())
        });
        slot.sync("a", true, true, t0 + DEBOUNCE * 2, DEBOUNCE, || {
            asked += 1;
            Task::ready(accepted())
        });
        assert_eq!(asked, 1);
        assert_eq!(slot.gate(t0 + DEBOUNCE * 2), PreviewGate::Ready);
    }

    fn refused() -> Answer {
        Ok(PreviewResult {
            problems: vec!["Nobody offers any".to_owned()],
            ..PreviewResult::default()
        })
    }

    /// The seconds at which "a" is asked about, one frame a second over `seconds`, when the venue
    /// gives `answer` each time.
    fn asked_at(
        slot: &mut PreviewSlot,
        t0: Moment,
        seconds: std::ops::Range<u64>,
        may_repeat: bool,
        answer: impl Fn() -> Answer,
    ) -> Vec<u64> {
        let mut asked = Vec::new();
        for second in seconds {
            let now = t0 + Duration::from_secs(second);
            slot.sync("a", true, may_repeat, now, Duration::ZERO, || {
                asked.push(second);
                Task::ready(answer())
            });
        }
        asked
    }

    /// What a venue refuses now it may take in a moment (nobody offered anything just then).
    #[test]
    fn a_refusal_is_asked_about_again_and_stands_until_the_next_answer() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        asked_at(&mut slot, t0, 0..2, true, refused);
        assert_eq!(slot.gate(t0), PreviewGate::Blocked);
        // Asked again, and not answered yet: the reason stays, and nothing can be reviewed.
        let again = t0 + Duration::from_secs(7);
        let (answer, arrives) = std::sync::mpsc::channel();
        assert!(slot.sync("a", true, true, again, DEBOUNCE, || {
            Task::new(move || arrives.try_recv().ok())
        }));
        assert_eq!(slot.gate(again), PreviewGate::Blocked);
        assert_eq!(slot.result().unwrap().problems, ["Nobody offers any"]);
        // Taken now: an answer like any other, which lasts as long as one.
        answer.send(accepted()).unwrap();
        assert!(!slot.sync("a", true, true, again, DEBOUNCE, || unreachable!()));
        assert_eq!(slot.gate(again), PreviewGate::Ready);
        let fresh = again + PREVIEW_FRESH;
        assert!(!slot.sync("a", true, true, fresh, DEBOUNCE, || unreachable!()));
    }

    #[test]
    fn an_order_that_keeps_being_refused_is_asked_about_less_often_and_then_only_by_the_user() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        // Asked in one frame and answered in the next, so each wait shows as two seconds more.
        let asked = asked_at(&mut slot, t0, 0..3600, true, refused);
        assert_eq!(asked, [0, 7, 19, 41, 73, 105, 137, 169, 201, 233]);
        assert!(slot.gave_up());
        let end = t0 + Duration::from_secs(3600);
        assert_eq!(slot.gate(end), PreviewGate::Blocked, "and it says why");
        // "Try again" starts over.
        slot.retry(end);
        assert!(!slot.gave_up());
        assert_eq!(
            asked_at(&mut slot, end, 0..10, true, refused),
            [0, 7],
            "by itself again"
        );
        // So does another order.
        slot.sync("b", true, true, end, DEBOUNCE, || unreachable!());
        assert!(!slot.gave_up());
    }

    #[test]
    fn an_order_nobody_sees_or_that_is_being_sent_is_not_asked_about_again() {
        for answer in [refused, accepted] {
            let t0 = Moment::now();
            let mut slot = PreviewSlot::default();
            let asked = asked_at(&mut slot, t0, 0..600, false, answer);
            assert_eq!(asked, [0], "once, and not again");
            assert!(!slot.gate(t0 + Duration::from_secs(600)).allows_review());
            assert_eq!(asked_at(&mut slot, t0, 600..601, true, answer), [600]);
        }
    }

    /// The sheet is not drawn while its window is covered or another tab is in front, and an answer
    /// waits unread until it is.
    #[test]
    fn an_answer_that_was_read_late_is_as_old_as_its_question() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(accepted())
        });
        let back = t0 + Duration::from_secs(600);
        let mut asked = 0;
        assert!(slot.sync("a", true, true, back, Duration::ZERO, || {
            asked += 1;
            Task::ready(accepted())
        }));
        assert_eq!(slot.gate(back), PreviewGate::Stale);
        assert_eq!(asked, 1, "and asked again at once");
        slot.sync("a", true, true, back, Duration::ZERO, || unreachable!());
        assert_eq!(slot.gate(back), PreviewGate::Ready);

        // A refusal that was read late still stands for its pause.
        let mut slot = PreviewSlot::default();
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(refused())
        });
        assert!(!slot.sync("a", true, true, back, Duration::ZERO, || unreachable!()));
        assert_eq!(slot.gate(back), PreviewGate::Blocked);
    }

    #[test]
    fn an_answer_is_stale_when_either_clock_says_so() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(accepted())
        });
        let soon = Duration::from_secs(1);
        slot.sync(
            "a",
            true,
            true,
            t0 + soon,
            Duration::ZERO,
            || unreachable!(),
        );
        assert_eq!(slot.gate(t0 + soon), PreviewGate::Ready);
        let slept = Moment {
            steady: t0.steady + soon,
            wall: t0.wall + Duration::from_secs(8 * 3600),
        };
        let set_back = Moment {
            steady: t0.steady + soon,
            wall: t0.wall - soon,
        };
        let wall_stood_still = Moment {
            steady: t0.steady + PREVIEW_FRESH + soon,
            wall: t0.wall,
        };
        for now in [slept, set_back, wall_stood_still] {
            assert_eq!(slot.gate(now), PreviewGate::Stale, "{now:?}");
        }
        // And it is asked for again at once.
        let mut asked = 0;
        slot.sync("a", true, true, slept, DEBOUNCE, || {
            asked += 1;
            Task::ready(accepted())
        });
        assert_eq!(asked, 1);
        assert_eq!(slot.gate(slept), PreviewGate::Stale);
        slot.sync("a", true, true, slept, DEBOUNCE, || unreachable!());
        assert_eq!(slot.gate(slept), PreviewGate::Ready);
    }

    /// How often "a" is asked about over an hour, one frame a second, when every fourth frame
    /// finds it incomplete, as a market order at the edge of the balance is.
    fn asked_while_flickering(answer: impl Fn() -> Answer) -> usize {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        let mut asked = 0;
        for second in 0..3600 {
            let now = t0 + Duration::from_secs(second);
            let complete = second % 4 != 3;
            slot.sync("a", complete, true, now, DEBOUNCE, || {
                asked += 1;
                Task::ready(answer())
            });
            if !complete {
                assert_ne!(slot.gate(now), PreviewGate::Ready);
            }
        }
        asked
    }

    #[test]
    fn an_order_that_is_complete_only_by_turns_is_not_asked_about_without_end() {
        assert_eq!(asked_while_flickering(refused), 10);
        assert_eq!(asked_while_flickering(|| Err("offline".to_owned())), 1);
        let accepted = asked_while_flickering(accepted);
        assert!((1..=720).contains(&accepted), "{accepted}");
    }

    #[test]
    fn a_connection_that_comes_and_goes_takes_the_answer_but_not_the_count() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        asked_at(&mut slot, t0, 0..600, true, refused);
        assert!(slot.gave_up());
        slot.forget_answer();
        assert_eq!(slot.gate(t0), PreviewGate::Waiting);
        assert_eq!(asked_at(&mut slot, t0, 600..1200, true, refused), [600]);
        assert!(slot.gave_up());

        slot.retry(t0 + Duration::from_secs(1200));
        asked_at(&mut slot, t0, 1200..1202, true, accepted);
        let now = t0 + Duration::from_secs(1202);
        assert_eq!(slot.gate(now), PreviewGate::Ready);
        slot.forget_answer();
        assert_eq!(slot.gate(now), PreviewGate::Waiting);
    }

    #[test]
    fn an_answer_about_the_order_before_a_change_is_never_taken_for_the_new_one() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        asked_at(&mut slot, t0, 0..2, true, refused);
        let (answer, arrives) = std::sync::mpsc::channel();
        let again = t0 + Duration::from_secs(7);
        let repeat = || Task::new(move || arrives.try_recv().ok());
        assert!(slot.sync("a", true, true, again, DEBOUNCE, repeat));
        assert_eq!(slot.refused, 1);
        // The order changes while the repeat is out, and then "a" is taken.
        slot.sync("b", true, true, again, DEBOUNCE, || unreachable!());
        let _ = answer.send(accepted());
        slot.sync("b", true, true, again, DEBOUNCE, || unreachable!());
        assert_eq!(slot.gate(again), PreviewGate::Waiting);
        assert!(slot.result().is_none());
        assert_eq!(slot.refused, 0, "b was never refused");
    }

    #[test]
    fn a_failure_is_asked_about_again_only_by_the_user() {
        let mut slot = PreviewSlot::default();
        let failed = || Err("The key was rejected".to_owned());
        let asked = asked_at(&mut slot, Moment::now(), 0..600, true, failed);
        assert_eq!(asked, [0]);
        assert!(!slot.gave_up(), "it offers to try again by itself");
    }

    #[test]
    fn changing_what_is_typed_makes_the_old_answer_about_another_order() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(accepted())
        });
        slot.sync("a", true, true, t0, Duration::ZERO, || unreachable!());
        assert_eq!(slot.gate(t0), PreviewGate::Ready);
        slot.sync("b", true, true, t0, DEBOUNCE, || unreachable!());
        assert_eq!(
            slot.gate(t0),
            PreviewGate::Waiting,
            "never reviewed on the answer for a"
        );
        assert!(slot.result().is_none());
    }

    #[test]
    fn an_answer_goes_stale_and_is_asked_for_again() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(accepted())
        });
        slot.sync("a", true, true, t0, Duration::ZERO, || unreachable!());
        let late = t0 + PREVIEW_FRESH + Duration::from_secs(1);
        let mut asked = 0;
        slot.sync("a", true, true, late, DEBOUNCE, || {
            asked += 1;
            Task::new(|| None)
        });
        assert_eq!(asked, 1, "asked again");
        assert_eq!(
            slot.gate(late),
            PreviewGate::Stale,
            "and not reviewable meanwhile"
        );
    }

    #[test]
    fn a_refusal_and_a_failure_block_review_and_a_retry_asks_again() {
        let t0 = Moment::now();
        let mut slot = PreviewSlot::default();
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(Ok(PreviewResult {
                accepted: false,
                problems: vec!["Insufficient funds".to_owned()],
                ..PreviewResult::default()
            }))
        });
        slot.sync("a", true, true, t0, Duration::ZERO, || unreachable!());
        assert_eq!(slot.gate(t0), PreviewGate::Blocked);
        assert_eq!(slot.result().unwrap().problems, vec!["Insufficient funds"]);
        slot.retry(t0);
        slot.sync("a", true, true, t0, Duration::ZERO, || {
            Task::ready(Err("The connection dropped".to_owned()))
        });
        slot.sync("a", true, true, t0, Duration::ZERO, || unreachable!());
        assert_eq!(
            slot.gate(t0),
            PreviewGate::Failed("The connection dropped".to_owned())
        );
        assert!(!slot.gate(t0).allows_review());
    }
}
