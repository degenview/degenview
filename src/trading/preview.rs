//! When to ask a venue what an order would do, and whether its answer may still be acted on.
//!
//! The sheet asks once what is typed is complete and has stopped changing for a moment. It asks
//! again when the answer is too old, and a few times when it was a refusal, whose reason may pass.
//! An order is never reviewed on an answer that is missing, failed, refused it, or is stale. (A
//! venue's order endpoint may not require a preview; this is this application's rule, so a real
//! order is never sent on a guess.)

use std::time::{Duration, Instant};

use super::draft::PreviewResult;
use super::task::Task;
use degenview_brokers::model::preview::{PREVIEW_FRESH, PreviewAnswer, PreviewGate, preview_gate};

type Answer = Result<PreviewResult, String>;

/// What the venue said, and when. The sheet reads an answer when it is next drawn, which can be long
/// after it came.
struct Answered {
    answer: Answer,
    /// When the venue was asked: what it says is about the market of that moment, or little later.
    asked: Instant,
    /// When the answer was read, which a pause before the next question counts from: a venue that
    /// takes long is not asked again at once.
    read: Instant,
}

#[derive(Default)]
pub struct PreviewSlot {
    key: String,
    due: Option<Instant>,
    /// The question that is out, and when it was asked.
    task: Option<(Task<Answer>, Instant)>,
    answer: Option<Answered>,
    /// How many refusals of this very order came one after the other.
    refused: usize,
}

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
    /// When the answer has stood long enough and the venue is asked again by itself. `None` where
    /// only the user asks again: there is no answer, the venue could not be asked, or it kept
    /// refusing.
    fn stands_until(&self) -> Option<Instant> {
        let answered = self.answer.as_ref()?;
        match &answered.answer {
            Ok(preview) if preview.accepted => Some(answered.asked + PREVIEW_FRESH),
            Ok(_) => {
                let pause = REFUSAL_STANDS
                    .get(self.refused.saturating_sub(1))
                    .copied()?;
                Some(answered.read + pause)
            }
            Err(_) => None,
        }
    }

    /// Whether the venue refused the order so often that it is no longer asked by itself.
    pub fn gave_up(&self) -> bool {
        self.result().is_some_and(|preview| !preview.accepted) && self.stands_until().is_none()
    }

    /// Called every frame. `complete` is whether the draft can be asked about; `key` identifies
    /// exactly what would be asked (the venue, the market and what is typed). `may_repeat` is whether
    /// an order that was answered may be asked about again now (not while it is being sent, or while
    /// nobody can see the answer). `ask` starts the question. Returns whether something is waiting on
    /// the venue, so the caller keeps repainting.
    pub fn sync(
        &mut self,
        key: &str,
        complete: bool,
        may_repeat: bool,
        now: Instant,
        debounce: Duration,
        ask: impl FnOnce() -> Task<Answer>,
    ) -> bool {
        if !complete {
            *self = Self::default();
            return false;
        }
        if key != self.key {
            *self = Self {
                key: key.to_owned(),
                due: Some(now + debounce),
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
                read: now,
            });
            self.task = None;
        }
        // An answer that has aged is asked for again, and stands until the next one is there.
        if may_repeat
            && self.stands_until().is_some_and(|until| now > until)
            && self.task.is_none()
            && self.due.is_none()
        {
            self.due = Some(now);
        }
        if self.task.is_none() && self.due.is_some_and(|due| now >= due) {
            self.task = Some((ask(), now));
            self.due = None;
        }
        self.task.is_some() || self.due.is_some()
    }

    /// Asks again at once ("Try again").
    pub fn retry(&mut self, now: Instant) {
        self.task = None;
        self.answer = None;
        self.refused = 0;
        self.due = Some(now);
    }

    /// Makes the answer older than it is, for a test that draws the sheet and cannot wait. False
    /// while another answer is on its way, which would take its place.
    #[cfg(test)]
    pub fn age(&mut self, by: Duration) -> bool {
        let (None, Some(answered)) = (&self.task, &mut self.answer) else {
            return false;
        };
        for at in [&mut answered.asked, &mut answered.read] {
            *at = at.checked_sub(by).expect("the clock goes back that far");
        }
        true
    }

    pub fn result(&self) -> Option<&PreviewResult> {
        self.answer.as_ref()?.answer.as_ref().ok()
    }

    pub fn gate(&self, now: Instant) -> PreviewGate {
        let Some(answered) = &self.answer else {
            return PreviewGate::Waiting;
        };
        match &answered.answer {
            Err(text) => preview_gate(PreviewAnswer::Failed(text.clone()), None),
            Ok(preview) if preview.accepted => preview_gate(
                PreviewAnswer::Accepted,
                Some(now.duration_since(answered.asked)),
            ),
            Ok(_) => preview_gate(PreviewAnswer::Problems, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted() -> Answer {
        Ok(PreviewResult {
            accepted: true,
            ..PreviewResult::default()
        })
    }

    const DEBOUNCE: Duration = Duration::from_millis(400);

    #[test]
    fn nothing_is_asked_until_the_order_is_complete_and_has_settled() {
        let t0 = Instant::now();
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
        t0: Instant,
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
        let t0 = Instant::now();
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
        let t0 = Instant::now();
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
            let t0 = Instant::now();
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
        let t0 = Instant::now();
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
    fn an_answer_about_the_order_before_a_change_is_never_taken_for_the_new_one() {
        let t0 = Instant::now();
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
        let asked = asked_at(&mut slot, Instant::now(), 0..600, true, failed);
        assert_eq!(asked, [0]);
        assert!(!slot.gave_up(), "it offers to try again by itself");
    }

    #[test]
    fn changing_what_is_typed_makes_the_old_answer_about_another_order() {
        let t0 = Instant::now();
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
        let t0 = Instant::now();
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
        let t0 = Instant::now();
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
