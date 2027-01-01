//! The short messages at the foot of a tab, one at a time: what a command came to, what came of an
//! order, and the news of live orders. What the user has to read is never replaced by the next one:
//! it waits, or comes back. News of a position that the exchange took away comes before everything.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::model::broker::ticket::NoticeText;
use crate::ui::kit::on_screen::TimeOnScreen;

/// How long a message stays up.
pub(super) const LIFETIME: Duration = Duration::from_secs(4);
/// While others wait, one about an order stays for this long, so that a burst does not trail far
/// behind. A problem always keeps its whole time.
const IN_A_ROW: Duration = Duration::from_millis(1_500);
/// How much waits at most. Of more the oldest news goes: the panel and the system's notifications
/// have it all.
const MAX_WAITING: usize = 12;
/// News that waited for longer than this (the tab was in the background, say) is not told any more,
/// nor is an answer that was on the screen before.
const STALE_AFTER: Duration = Duration::from_secs(60);
/// Less than this is not enough to read a message again.
const WORTH_SHOWING: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Eq, PartialEq)]
enum Kind {
    /// What a command came to: the user waits for it.
    Answer,
    /// What came of an order the user sent, changed or cancelled here. Nothing else may say it, so
    /// it is told however late.
    OrderAnswer,
    /// News of a live order, under its id: a later part of the same news takes its place.
    News(String),
    /// The same of a position that the exchange took away. It is told however late, and nothing
    /// covers it.
    Urgent(String),
}

pub(in crate::workspace) struct Notice {
    pub(in crate::workspace) text: String,
    pub(in crate::workspace) error: bool,
    kind: Kind,
    /// When it happened.
    born: Instant,
    on_screen: TimeOnScreen,
}

impl Notice {
    fn new(text: String, error: bool, kind: Kind, now: Instant) -> Self {
        Self {
            text,
            error,
            kind,
            born: now,
            on_screen: TimeOnScreen::default(),
        }
    }

    /// Whether the user has to read it. "Link copied" makes way for the next answer; a problem, and
    /// anything about an order, does not.
    fn is_kept(&self) -> bool {
        self.error || self.kind != Kind::Answer
    }

    /// Something is shown over it, and it comes back for the time it still has. `None` when it need
    /// not, or when that time is too short to read anything.
    fn covered(mut self) -> Option<Self> {
        self.on_screen.cover();
        let is_unread = self.on_screen.total() + WORTH_SHOWING <= LIFETIME;
        (self.is_kept() && is_unread).then_some(self)
    }

    /// Whether it has waited for so long that it would be taken for something new. What a command
    /// came to on a tab that nobody looks at waits until somebody does.
    fn is_stale(&self, now: Instant) -> bool {
        let can_be = match self.kind {
            Kind::News(_) => true,
            Kind::Answer => self.on_screen.has_begun(),
            Kind::OrderAnswer | Kind::Urgent(_) => false,
        };
        can_be && now.duration_since(self.born) > STALE_AFTER
    }

    fn is_urgent(&self) -> bool {
        matches!(self.kind, Kind::Urgent(_))
    }

    /// Whether it is too old by now and was not on the screen meanwhile.
    fn went_stale_unseen(&self, now: Instant) -> bool {
        let is_away = |drawn: Instant| now.duration_since(drawn) > STALE_AFTER;
        self.is_stale(now) && self.on_screen.drawn().is_none_or(is_away)
    }

    /// Whether it has been shown for long enough, `is_followed` by another that waits.
    fn is_over(&self, is_followed: bool) -> bool {
        let lifetime = if is_followed && self.kind != Kind::Answer && !self.error {
            IN_A_ROW
        } else {
            LIFETIME
        };
        self.on_screen.total() > lifetime
    }
}

/// The message on the screen and those that wait for their turn.
#[derive(Default)]
pub(in crate::workspace) struct Notices {
    shown: Option<Notice>,
    waiting: VecDeque<Notice>,
}

impl Notices {
    pub(in crate::workspace) fn shown(&self) -> Option<&Notice> {
        self.shown.as_ref()
    }

    /// Shows what a command came to, at once. What it covers and the user has to read is told again
    /// after it. Only urgent news is not covered: the answer follows it.
    pub(super) fn answer(&mut self, text: String, error: bool, now: Instant) {
        let notice = Notice::new(text, error, Kind::Answer, now);
        // Said once more it is still one message.
        let is_another = |other: &Notice| other.kind != Kind::Answer || other.text != notice.text;
        self.waiting.retain(|w| w.is_kept() && is_another(w));
        self.shown.take_if(|shown| !is_another(shown));
        self.end_shown();
        self.show_after(notice, Notice::is_urgent);
    }

    /// Shows what came of an order: at once, or after another order's that is on the screen.
    pub(super) fn order_answer(&mut self, text: String, error: bool, now: Instant) {
        let notice = Notice::new(text, error, Kind::OrderAnswer, now);
        self.end_shown();
        self.show_after(notice, |other| {
            other.is_urgent() || other.kind == Kind::OrderAnswer
        });
    }

    /// Tells news of a live order after what is told now. The same news again, a larger part of it
    /// say, takes the place of the first. Urgent news is told at once.
    pub(super) fn news(&mut self, text: &NoticeText, now: Instant) {
        let said = format!("{}: {}", text.title, text.body);
        let id = text.identifier.clone();
        let kind = if text.urgent {
            Kind::Urgent(id)
        } else {
            Kind::News(id)
        };
        let notice = Notice::new(said, text.error, kind, now);
        self.waiting.retain(|waiting| !waiting.is_stale(now));
        self.end_shown();
        let mut told = self.shown.iter_mut().chain(&mut self.waiting);
        if let Some(earlier) = told.find(|earlier| earlier.kind == notice.kind) {
            *earlier = notice;
        } else if notice.is_urgent() {
            self.show_after(notice, Notice::is_urgent);
        } else if self.shown.is_none() && self.waiting.is_empty() {
            self.shown = Some(notice);
        } else {
            self.waiting.push_back(notice);
        }
        while self.waiting.len() > MAX_WAITING {
            let is_news = |notice: &Notice| matches!(notice.kind, Kind::News(_));
            let Some(oldest) = self.waiting.iter().position(is_news) else {
                break;
            };
            self.waiting.remove(oldest);
        }
    }

    /// Takes the answer of an earlier command off the screen, as a new one starts. What the user has
    /// to read stays.
    pub(super) fn make_way(&mut self) {
        self.shown.take_if(|shown| !shown.is_kept());
    }

    /// The message to draw now, if any. Called for each frame that is drawn.
    pub(super) fn draw(&mut self, now: Instant) -> Option<&Notice> {
        self.shown.take_if(|shown| shown.went_stale_unseen(now));
        self.waiting.retain(|waiting| !waiting.is_stale(now));
        if let Some(shown) = &mut self.shown {
            shown.on_screen.draw(now);
        }
        let is_followed = !self.waiting.is_empty();
        let is_over = |shown: &Notice| shown.is_over(is_followed);
        if self.shown.as_ref().is_none_or(is_over) {
            self.shown = self.waiting.pop_front();
            if let Some(next) = &mut self.shown {
                next.on_screen.draw(now);
            }
        }
        self.shown.as_ref()
    }

    /// Shows `notice` over what is on the screen, or right after it and those that wait where that
    /// `comes_first`.
    fn show_after(&mut self, notice: Notice, comes_first: impl Fn(&Notice) -> bool) {
        if self.shown.as_ref().is_some_and(&comes_first) {
            let ahead = self.waiting.iter().take_while(|w| comes_first(w)).count();
            self.waiting.insert(ahead, notice);
        } else if let Some(covered) = self.shown.replace(notice).and_then(Notice::covered) {
            self.waiting.push_front(covered);
        }
    }

    fn end_shown(&mut self) {
        self.shown.take_if(|shown| shown.is_over(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOURS: Duration = Duration::from_secs(3 * 3_600);

    fn seconds(count: f64) -> Duration {
        Duration::from_secs_f64(count)
    }

    /// The foot of a tab and its clock, which only the test moves on.
    struct Foot {
        notices: Notices,
        now: Instant,
    }

    impl Foot {
        fn new() -> Self {
            Self {
                notices: Notices::default(),
                now: Instant::now(),
            }
        }

        fn news(&mut self, title: &str, error: bool) {
            self.part_of_news(title, "Sell 1", error);
        }

        fn part_of_news(&mut self, title: &str, body: &str, error: bool) {
            let text = NoticeText {
                title: title.to_owned(),
                body: body.to_owned(),
                error,
                urgent: title.starts_with("Position"),
                identifier: title.to_owned(),
            };
            self.notices.news(&text, self.now);
        }

        fn answer(&mut self, text: &str, error: bool) {
            self.notices.answer(text.to_owned(), error, self.now);
        }

        fn order_answer(&mut self, text: &str, error: bool) {
            self.notices.order_answer(text.to_owned(), error, self.now);
        }

        fn draw(&mut self) -> Option<String> {
            let shown = self.notices.draw(self.now);
            shown.map(|notice| notice.text.clone())
        }

        /// Draws the tab for `time`, ten times a second.
        fn watch(&mut self, time: Duration) {
            let end = self.now + time;
            while self.now < end {
                self.draw();
                self.now += Duration::from_millis(100);
            }
        }

        /// Nothing is drawn for `time`.
        fn away(&mut self, time: Duration) {
            self.now += time;
        }

        /// What is told from now on, each message once for as long as it stays.
        fn told(&mut self) -> Vec<String> {
            let mut told: Vec<String> = Vec::new();
            let end = self.now + Duration::from_secs(120);
            while let Some(text) = self.draw() {
                if told.last() != Some(&text) {
                    told.push(text);
                }
                self.now += Duration::from_millis(100);
                assert!(self.now < end, "it never ends: {told:?}");
            }
            told
        }
    }

    #[test]
    fn news_of_live_orders_is_told_one_after_the_other_and_none_is_lost() {
        let mut foot = Foot::new();
        foot.news("Order rejected", true);
        foot.news("Order filled", false);
        foot.news("Order cancelled", false);
        assert_eq!(
            foot.told(),
            [
                "Order rejected: Sell 1",
                "Order filled: Sell 1",
                "Order cancelled: Sell 1"
            ]
        );
    }

    #[test]
    fn an_answer_to_a_command_shows_at_once_and_news_it_covers_is_told_again() {
        let mut foot = Foot::new();
        foot.answer("Link copied", false);
        foot.news("Order filled", false);
        foot.answer("Image copied", false);
        assert_eq!(foot.told(), ["Image copied", "Order filled: Sell 1"]);
        foot.news("Order filled", false);
        foot.answer("Image copied", false);
        foot.notices.make_way();
        assert_eq!(foot.told(), ["Order filled: Sell 1"]);
    }

    /// An order is refused after the chart was changed, and the user copies a price: nothing else
    /// says that the order was not placed.
    #[test]
    fn what_came_of_an_order_is_not_lost_to_the_next_answer() {
        for error in [true, false] {
            let mut foot = Foot::new();
            foot.order_answer("BTC: it was refused", error);
            foot.watch(seconds(0.5));
            foot.answer("Copied 90,000", false);
            assert_eq!(foot.draw().as_deref(), Some("Copied 90,000"), "at once");
            foot.notices.make_way();
            assert_eq!(foot.told(), ["BTC: it was refused"]);
        }
        // Two orders are told in turn, before any news.
        let mut foot = Foot::new();
        foot.news("Order filled", false);
        for market in ["BTC", "ETH", "SOL"] {
            foot.order_answer(&format!("{market}: Order placed."), false);
        }
        assert_eq!(
            foot.told(),
            [
                "BTC: Order placed.",
                "ETH: Order placed.",
                "SOL: Order placed.",
                "Order filled: Sell 1"
            ]
        );
        // It came while nothing was drawn, and hours went by.
        foot.order_answer("BTC: it was refused", true);
        foot.away(HOURS);
        assert_eq!(foot.told(), ["BTC: it was refused"]);
    }

    #[test]
    fn a_problem_is_not_lost_to_the_next_answer_and_is_said_once() {
        let mut foot = Foot::new();
        foot.answer("There is no price here", true);
        foot.watch(seconds(0.5));
        foot.answer("Link copied", false);
        foot.answer("Image copied", false);
        assert_eq!(
            foot.told(),
            ["Image copied", "There is no price here"],
            "an answer that says all is well makes way for the next"
        );
        for _ in 0..5 {
            foot.answer("There is no price here", true);
            foot.answer("Link copied", false);
        }
        assert_eq!(foot.told(), ["Link copied", "There is no price here"]);
    }

    /// An order that an exchange trades in two parts is one piece of news: the second tells the whole.
    #[test]
    fn the_same_news_again_takes_the_place_of_the_first() {
        let mut foot = Foot::new();
        foot.part_of_news("Order filled", "Sell 1", false);
        foot.watch(seconds(3.0));
        foot.part_of_news("Order filled", "Sell 2", false);
        foot.part_of_news("Order cancelled", "Sell 1", false);
        foot.part_of_news("Order cancelled", "Sell 2", false);
        assert_eq!(
            foot.told(),
            ["Order filled: Sell 2", "Order cancelled: Sell 2"]
        );
    }

    #[test]
    fn a_position_the_exchange_took_away_comes_first_and_nothing_covers_it() {
        let mut foot = Foot::new();
        foot.news("Order cancelled", false);
        foot.news("Order rejected", true);
        foot.news("Position liquidated", true);
        foot.news("Position reduced", true);
        foot.answer("Copied 90,000", false);
        foot.answer("The panel's answer", false);
        foot.order_answer("BTC: Order placed.", false);
        assert_eq!(
            foot.told(),
            [
                "Position liquidated: Sell 1",
                "Position reduced: Sell 1",
                "BTC: Order placed.",
                "The panel's answer",
                "Order cancelled: Sell 1",
                "Order rejected: Sell 1",
            ]
        );
    }

    /// The exchange trades it in two parts, and the second notice tells the whole.
    #[test]
    fn a_liquidation_in_two_parts_is_told_once() {
        for is_seen in [false, true] {
            let mut foot = Foot::new();
            foot.part_of_news("Position liquidated", "Sell 0.001 BTC", true);
            if is_seen {
                foot.watch(seconds(3.0));
            }
            foot.part_of_news("Position liquidated", "Sell 0.002 BTC", true);
            assert_eq!(foot.told(), ["Position liquidated: Sell 0.002 BTC"]);
        }
    }

    /// It came while the tab was not drawn, or was there for a moment only.
    #[test]
    fn a_liquidation_that_nobody_saw_is_told_however_late() {
        for drawn_before in [false, true] {
            let mut foot = Foot::new();
            foot.news("Position liquidated", true);
            foot.news("Order filled", false);
            if drawn_before {
                foot.draw();
            }
            foot.away(HOURS);
            assert_eq!(foot.told(), ["Position liquidated: Sell 1"]);
        }
    }

    #[test]
    fn a_flood_of_news_drops_the_oldest_but_never_an_answer_about_an_order() {
        let mut foot = Foot::new();
        foot.order_answer("BTC: it was refused", true);
        foot.order_answer("ETH: it was refused", true);
        for number in 0..40 {
            foot.news(&format!("Filled {number}"), false);
        }
        let told = foot.told();
        assert_eq!(told.len(), MAX_WAITING + 1);
        assert_eq!(told[..2], ["BTC: it was refused", "ETH: it was refused"]);
        assert_eq!(told.last().expect("told"), "Filled 39: Sell 1");
    }

    #[test]
    fn a_message_ends_after_its_seconds_on_the_screen() {
        let mut foot = Foot::new();
        foot.answer("Link copied", false);
        foot.watch(seconds(2.0));
        // Most of a minute in the background is not time on the screen.
        foot.away(seconds(50.0));
        foot.watch(seconds(0.5));
        assert!(foot.notices.shown().is_some());
        foot.watch(seconds(2.0));
        assert!(foot.notices.shown().is_none());
    }

    /// A tab in the background tells nothing. When it is back, hours later, an order that filled then
    /// is no news.
    #[test]
    fn news_that_waited_too_long_is_not_told_as_new() {
        for drawn_before in [false, true] {
            let mut foot = Foot::new();
            foot.news("Order filled", false);
            foot.news("Order rejected", true);
            if drawn_before {
                foot.draw();
            }
            foot.away(HOURS);
            foot.news("Order cancelled", false);
            assert_eq!(foot.told(), ["Order cancelled: Sell 1"]);
        }
    }

    /// A linked market could not be loaded on a tab in the background: nothing else says so.
    #[test]
    fn an_answer_on_a_tab_nobody_looks_at_waits_for_them() {
        let mut foot = Foot::new();
        foot.answer("There is no NOPE here", true);
        foot.away(HOURS);
        assert_eq!(foot.told(), ["There is no NOPE here"]);
        // One that was seen, if only for a moment, is not told again hours later.
        foot.answer("There is no NOPE here", true);
        foot.draw();
        foot.away(HOURS);
        assert_eq!(foot.draw(), None);
    }

    #[test]
    fn news_that_was_covered_comes_back_for_the_time_it_has_left() {
        let mut foot = Foot::new();
        foot.news("Order filled", false);
        foot.watch(seconds(2.0));
        foot.answer("Link copied", false);
        assert!(foot.notices.waiting[0].on_screen.total() > seconds(1.5));
        assert_eq!(foot.told(), ["Link copied", "Order filled: Sell 1"]);
        // One that was as good as read is not shown a second time.
        foot.news("Order filled", false);
        foot.watch(seconds(3.5));
        foot.answer("Link copied", false);
        assert_eq!(foot.told(), ["Link copied"]);
    }
}
