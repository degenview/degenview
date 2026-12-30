//! What the sheet holds between frames: the typed order, the stage it is in, the message under the
//! button, and how a send, a review or a cancel moves it on.

use std::time::{Duration, Instant};

use degenview_brokers::{Decimal, MarketRef, Side};
use eframe::egui;

use crate::i18n::tr;
use crate::model::broker::venue::TradingVenue;
use crate::trading::backend::TradingBackend;
use crate::trading::draft::{CancelResult, SubmitResult, TradeDraft};
use crate::trading::model::{Binding, OrderClass};
use crate::trading::preview::PreviewSlot;
use crate::trading::task::Task;
use crate::ui::broker::leverage_sheet::LeverageSheet;
use degenview_brokers::model::preview::PreviewGate;

pub(super) enum Stage {
    Editing,
    /// The review dialog is open, for the account and connection the figures in it were worked
    /// out against. The order goes only there.
    Confirming(Binding),
    Sending(Task<SubmitResult>),
}

pub struct SheetState {
    pub draft: TradeDraft,
    /// The market the typed prices were for; a different chart starts the prices over.
    pub(super) market: Option<MarketRef>,
    /// What the venue calls that market, once its rules are read.
    pub(super) market_name: Option<String>,
    pub(super) venue: Option<TradingVenue>,
    pub(super) prefilled: bool,
    /// The prices in the draft came from a click and have not been put on the tick yet.
    pub(super) snap_prices: bool,
    pub(super) preview: PreviewSlot,
    pub(super) stage: Stage,
    /// Orders on their way that the form has moved on from, each with its market: their answers are
    /// told on the tab.
    left_sending: Vec<(String, Task<SubmitResult>)>,
    /// The form was drawn in this frame, and says itself what comes of its order.
    pub(super) is_form_drawn: bool,
    pub(super) notice: Option<(String, bool, Instant)>,
    pub(super) cancels: Vec<Task<CancelResult>>,
    /// The change of the market's leverage that is open.
    pub(super) leverage: Option<LeverageSheet>,
    /// Whether the open-orders list is unfolded; none until the user folds it either way.
    pub(super) orders_open: Option<bool>,
    /// Where the Buy/Sell button was drawn last frame, for the tests that press it.
    #[cfg(test)]
    pub(crate) button: Option<egui::Rect>,
    #[cfg(test)]
    pub(super) button_enabled: bool,
}

impl Default for SheetState {
    fn default() -> Self {
        Self {
            draft: TradeDraft::new(Side::Buy),
            market: None,
            market_name: None,
            venue: None,
            prefilled: false,
            snap_prices: false,
            preview: PreviewSlot::default(),
            stage: Stage::Editing,
            left_sending: Vec::new(),
            is_form_drawn: false,
            notice: None,
            cancels: Vec::new(),
            leverage: None,
            orders_open: None,
            #[cfg(test)]
            button: None,
            #[cfg(test)]
            button_enabled: false,
        }
    }
}

fn out_of_date() -> &'static str {
    tr!("The check of this order is out of date. Nothing was sent. Check the order again.")
}

impl SheetState {
    /// Starts an order from somewhere else (a header pill, a click on the chart): the side, and a
    /// price where there is one. What was typed for another order is replaced.
    pub fn start(&mut self, side: Side, class: Option<OrderClass>, price: Option<Decimal>) {
        let class = class.unwrap_or(self.draft.class);
        self.draft = match price {
            Some(price) => TradeDraft::at_price(side, class, price),
            None => {
                let mut draft = TradeDraft::new(side);
                draft.class = class;
                draft
            }
        };
        self.prefilled = price.is_some();
        // A clicked price is a raw float: it goes onto the market's tick once the market is known.
        self.snap_prices = price.is_some();
        self.start_over();
    }

    /// The market the order is for, as the venue calls it.
    fn market_title(&self) -> String {
        let symbol = self.market.as_ref().map(|market| market.symbol.clone());
        self.market_name.clone().or(symbol).unwrap_or_default()
    }

    /// Back to editing, for another order than the one so far. One that is on its way cannot be
    /// called back, and what comes of it is still to be told.
    pub(super) fn start_over(&mut self) {
        if let Stage::Sending(task) = std::mem::replace(&mut self.stage, Stage::Editing) {
            self.left_sending.push((self.market_title(), task));
        }
    }

    /// What came of the orders the form does not tell of, in words, and whether it is a problem:
    /// those it has moved on from, and the last one while the form is not drawn (the sheet is
    /// closed, say). Asked for in every frame, after the sheet.
    pub fn take_late_answers(&mut self, ctx: &egui::Context) -> Vec<(String, bool)> {
        let mut said = Vec::new();
        self.left_sending.retain_mut(|(market, task)| {
            let (text, error) = match task.poll() {
                Some(Ok(_)) => (tr!("Order placed."), false),
                Some(Err(text)) => (text.as_str(), true),
                None => return true,
            };
            said.push((format!("{market}: {text}"), error));
            false
        });
        let mut is_waiting = !self.left_sending.is_empty();
        let is_form_drawn = std::mem::take(&mut self.is_form_drawn);
        if !is_form_drawn && matches!(self.stage, Stage::Sending(_)) {
            self.take_send_result();
            is_waiting |= matches!(self.stage, Stage::Sending(_));
            if matches!(self.stage, Stage::Editing)
                && let Some((text, error, _)) = &self.notice
            {
                said.push((format!("{}: {text}", self.market_title()), *error));
            }
        }
        if is_waiting {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        said
    }

    /// Puts an order on its way, as the button does.
    #[cfg(test)]
    pub(crate) fn send_for_test(&mut self, task: Task<SubmitResult>) {
        self.stage = Stage::Sending(task);
    }

    /// Asks the venue again what the order would do: something it depends on changed.
    pub fn recheck(&mut self) {
        self.preview.retry(Instant::now());
    }

    /// The order as it is sent: what is typed, with what the venue's check said it would do, and
    /// `reduce_only` as it was shown. The venue sends it only within that.
    pub(super) fn approved(&self, reduce_only: bool) -> TradeDraft {
        TradeDraft {
            reduce_only: Some(reduce_only),
            approved: self
                .preview
                .result()
                .map(|preview| preview.approves)
                .unwrap_or_default(),
            ..self.draft.clone()
        }
    }

    /// Whether the button was pressable when it was last drawn.
    #[cfg(test)]
    pub(crate) fn button_enabled_for_test(&self) -> bool {
        self.button_enabled
    }

    /// The prices are typed, so the sheet need not fill one in from the market.
    #[cfg(test)]
    pub(crate) fn mark_prefilled_for_test(&mut self) {
        self.prefilled = true;
    }

    /// Whether the venue's preview failed (it could not be asked, or it errored).
    #[cfg(test)]
    pub(crate) fn preview_failed(&self) -> bool {
        matches!(self.preview.gate(Instant::now()), PreviewGate::Failed(_))
    }

    /// Asks the venue again (the "Try again" button).
    #[cfg(test)]
    pub(crate) fn retry_preview(&mut self) {
        self.preview.retry(Instant::now());
    }

    /// Whether the review dialog is open.
    #[cfg(test)]
    pub(crate) fn is_reviewing(&self) -> bool {
        matches!(self.stage, Stage::Confirming(_))
    }

    /// Whether an order is on its way to the venue.
    #[cfg(test)]
    pub(crate) fn is_sending(&self) -> bool {
        matches!(self.stage, Stage::Sending(_))
    }

    #[cfg(test)]
    pub(crate) fn notice_text(&self) -> Option<&str> {
        self.notice.as_ref().map(|(text, _, _)| text.as_str())
    }

    /// Closes the review dialog without sending (a replay began). True when one was open.
    pub fn close_review(&mut self) -> bool {
        let open = matches!(self.stage, Stage::Confirming(_));
        if open {
            self.stage = Stage::Editing;
        }
        open
    }

    /// Closes the review dialog because what it describes is no longer there (not connected).
    pub(super) fn drop_review(&mut self) {
        if matches!(self.stage, Stage::Confirming(_)) {
            self.stage = Stage::Editing;
        }
    }

    /// The form is not drawn for now (the connection dropped, say). What is typed stays; what the
    /// venue said of it does not, as anything may happen until it is back.
    pub(super) fn set_aside(&mut self, is_connection_down: bool) {
        self.preview = PreviewSlot::default();
        if self.close_review() {
            self.say(out_of_date(), true);
        }
        // What went wrong is still news when the form is back, however long that takes.
        if is_connection_down && let Some((_, true, at)) = &mut self.notice {
            *at = Instant::now();
        }
    }

    /// Points the sheet at `market` on `venue`. Prices typed for another market or venue mean
    /// nothing here, so they are dropped; the same market and venue leave it as it is.
    pub(super) fn follow(&mut self, market: &MarketRef, venue: TradingVenue) {
        if self.market.as_ref() == Some(market) && self.venue == Some(venue) {
            return;
        }
        if self.market.is_some() {
            self.draft.price_text.clear();
            self.draft.stop_text.clear();
            self.draft.size_text.clear();
            self.draft.take_profit_text.clear();
            self.draft.stop_loss_text.clear();
            self.draft.reduce_only = None;
        }
        self.leverage = None;
        // Before the market changes: it names the order's own.
        self.start_over();
        // It was about an order for the other one.
        self.notice = None;
        self.market = Some(market.clone());
        self.market_name = None;
        self.venue = Some(venue);
        self.prefilled = false;
    }

    pub(super) fn say(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some((text.into(), error, Instant::now()));
    }

    /// Ends a review that no longer describes the order. It stands only while the order would still
    /// go where it was reviewed (if the account or the connection changed, the figures are for
    /// somewhere else), and on an answer that is still good (one that went stale while the dialog
    /// was open is not).
    pub(super) fn expire_review(&mut self, backend: &dyn TradingBackend, gate: &PreviewGate) {
        let Stage::Confirming(reviewed) = &self.stage else {
            return;
        };
        let now = backend.binding();
        let text = if !now.is_same_place(reviewed) {
            tr!(
                "The account changed since you set this order up. Nothing was sent. Check the order again."
            )
        } else if now != *reviewed || !gate.allows_review() {
            out_of_date()
        } else {
            return;
        };
        self.stage = Stage::Editing;
        self.say(text, true);
    }

    /// Takes the venue's answer to a send, when it has one.
    pub(super) fn take_send_result(&mut self) {
        let Stage::Sending(task) = &mut self.stage else {
            return;
        };
        let Some(result) = task.poll().cloned() else {
            return;
        };
        self.stage = Stage::Editing;
        match result {
            Ok(_) => {
                // The order is on its way: what was typed for it is done with, the side and prices stay.
                self.draft.size_text.clear();
                self.draft.take_profit_text.clear();
                self.draft.stop_loss_text.clear();
                self.draft.reduce_only = None;
                self.say(tr!("Order placed."), false);
            }
            Err(text) => {
                self.say(text, true);
                // It may have been refused for something that changed since the check.
                self.recheck();
            }
        }
    }

    /// Takes the answers to cancels that have one, and says the ones that failed.
    pub(super) fn poll_cancels(&mut self) {
        let mut said = Vec::new();
        self.cancels.retain_mut(|task| match task.poll() {
            Some(Err(text)) => {
                said.push(text.clone());
                false
            }
            Some(Ok(())) => false,
            None => true,
        });
        if !said.is_empty() {
            self.say(crate::i18n::join_sentences(&said), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    fn market(symbol: &str) -> MarketRef {
        MarketRef {
            source: "coinbase".to_owned(),
            symbol: symbol.to_owned(),
        }
    }

    fn sheet_on(symbol: &str) -> SheetState {
        let mut state = SheetState::default();
        state.follow(&market(symbol), TradingVenue::Paper);
        state
    }

    /// A message stays for some seconds. One about an order that was not sent, said as the
    /// connection was lost, must still be there when it is back, a minute later.
    #[test]
    fn what_went_wrong_outlasts_an_outage() {
        let mut state = SheetState {
            stage: Stage::Confirming(Binding::default()),
            ..SheetState::default()
        };
        state.set_aside(true);
        assert_eq!(state.notice_text(), Some(out_of_date()));
        let a_minute = Duration::from_secs(60);
        let grow_old = |state: &mut SheetState| {
            let then = Instant::now().checked_sub(a_minute);
            if let Some((_, _, at)) = &mut state.notice {
                *at = then.expect("the computer has been on for a minute");
            }
        };
        let age = |state: &SheetState| state.notice.as_ref().expect("still said").2.elapsed();
        grow_old(&mut state);
        state.set_aside(true);
        assert!(age(&state) < a_minute / 2);

        // A market that is not traded here is no outage: the message ends in its time.
        grow_old(&mut state);
        state.set_aside(false);
        assert!(age(&state) >= a_minute);
    }

    /// The chart is changed at once after "Place": what came of the order is still told, and by the
    /// market it was for. What is typed for the next one stays.
    #[test]
    fn the_answer_to_an_order_is_told_after_another_market_is_chosen() {
        let ctx = egui::Context::default();
        let answered = Arc::new(AtomicBool::new(false));
        let answer = Arc::clone(&answered);
        let mut state = sheet_on("BTC");
        state.send_for_test(Task::new(move || {
            answer
                .load(SeqCst)
                .then(|| Err("Not enough margin.".to_owned()))
        }));
        state.follow(&market("ETH"), TradingVenue::Paper);
        state.draft.size_text = "2".to_owned();
        assert!(!state.is_sending(), "another order can be made");
        assert!(state.take_late_answers(&ctx).is_empty());

        answered.store(true, SeqCst);
        let refused = ("BTC: Not enough margin.".to_owned(), true);
        assert_eq!(state.take_late_answers(&ctx), [refused]);
        assert!(state.take_late_answers(&ctx).is_empty(), "told once");
        assert_eq!(state.draft.size_text, "2");

        // The same for an order started from the chart meanwhile.
        state.send_for_test(Task::ready(Err("Refused.".to_owned())));
        state.start(Side::Sell, None, None);
        let refused = ("ETH: Refused.".to_owned(), true);
        assert_eq!(state.take_late_answers(&ctx), [refused]);
    }

    /// The sheet is closed right after "Place": nothing draws the message under its button.
    #[test]
    fn the_answer_to_an_order_is_told_when_the_sheet_is_closed() {
        let ctx = egui::Context::default();
        let mut state = sheet_on("BTC");
        state.send_for_test(Task::ready(Err("Refused.".to_owned())));
        state.is_form_drawn = true;
        let late = state.take_late_answers(&ctx);
        assert!(late.is_empty(), "the form says it by itself");
        let refused = ("BTC: Refused.".to_owned(), true);
        assert_eq!(state.take_late_answers(&ctx), [refused]);
        assert!(state.take_late_answers(&ctx).is_empty(), "told once");
        assert!(!state.is_sending());
        assert_eq!(state.notice_text(), Some("Refused."), "there when it opens");
    }

    #[test]
    fn a_message_about_an_order_does_not_follow_to_another_market() {
        let mut state = sheet_on("BTC");
        state.say("Refused", true);
        state.follow(&market("BTC"), TradingVenue::Paper);
        assert_eq!(state.notice_text(), Some("Refused"));
        state.follow(&market("ETH"), TradingVenue::Paper);
        assert_eq!(state.notice_text(), None);
    }

    #[test]
    fn two_cancels_that_fail_together_are_both_told() {
        let mut state = SheetState::default();
        for why in ["It filled first.", "It is not known."] {
            state.cancels.push(Task::ready(Err(why.to_owned())));
        }
        state.poll_cancels();
        assert_eq!(
            state.notice_text(),
            Some("It filled first. It is not known.")
        );
    }
}
