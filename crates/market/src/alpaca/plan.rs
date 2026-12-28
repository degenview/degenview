//! Which market data plan the account has. Alpaca names it in no answer, so it is found by asking
//! for one SIP snapshot: the free plan (Basic) refuses it with a 403, the paid one (Algo Trader
//! Plus) answers. The answer is kept per login and asked again after an hour, so an upgrade or a
//! lapsed subscription is picked up without a restart.

use super::wire::bars_statuses;
use super::{Alpaca, BARS_URL};
use crate::error::ErrorKind;
use crate::ports::credentials::AlpacaAuth;
use crate::ports::http::{Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::feed::{AlpacaFeed, AlpacaPlan};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// How long an answer about the plan stands.
const HOLD_MS: i64 = 60 * 60_000;
/// How long after a request that told nothing (offline, rate limited, keys refused) the next is.
const RETRY_MS: i64 = 60_000;

#[derive(Default)]
pub(super) struct Held {
    /// Held while asking, so that requests started together ask once.
    asked: Mutex<Option<Asked>>,
    /// The answer, for what must not wait on a request (the socket's thread).
    paid: AtomicBool,
    /// The login stamp `paid` was found under: another login is another account.
    paid_stamp: AtomicU64,
}

struct Asked {
    /// The credentials' login stamp when asked: a login replaced since makes the answer old, the
    /// same one saved again included.
    stamp: u64,
    /// The login that was asked about; `None` stands for any, in a test.
    login: Option<AlpacaAuth>,
    until_ms: i64,
    plan: AlpacaPlan,
}

impl Alpaca {
    /// The plan of the account `auth` signs in to, asking Alpaca when it is not known. A request
    /// that tells nothing keeps what was known of this login, else Basic.
    pub(super) fn plan(&self, auth: &AlpacaAuth, stamp: u64) -> AlpacaPlan {
        let mut asked = lock(&self.plan.asked);
        let now = self.clock.now_ms();
        let in_use = || self.credentials.alpaca_login_stamp() == stamp;
        let known = asked.as_ref().filter(|asked| {
            asked.stamp == stamp && asked.login.as_ref().is_none_or(|login| login == auth)
        });
        if let Some(known) = known.filter(|known| now < known.until_ms) {
            if in_use() {
                self.publish_plan(known.plan, stamp);
            }
            return known.plan;
        }
        let before = known.map(|known| known.plan);
        let url = format!("{BARS_URL}/snapshots?symbols=AAPL&feed=sip");
        let answer = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(&url)
                .headers(&auth.headers())
                .retry(Retry::Never)
                .statuses(bars_statuses(AlpacaFeed::Sip)),
        );
        let (plan, hold) = match answer {
            // Only Alpaca's own snapshot says so: a proxy's page answers 200 too.
            Ok(body) if is_snapshot(&body) => (AlpacaPlan::AlgoTraderPlus, HOLD_MS),
            Ok(_) => (before.unwrap_or_default(), RETRY_MS),
            Err(error) if error.kind == ErrorKind::NotInPlan => (AlpacaPlan::Basic, HOLD_MS),
            Err(_) => (before.unwrap_or_default(), RETRY_MS),
        };
        // A login replaced while Alpaca was asked: the answer is good for this request, which
        // the old login signs, and says nothing of the account now in use.
        if in_use() {
            *asked = Some(Asked {
                stamp,
                login: Some(auth.clone()),
                until_ms: now + hold,
                plan,
            });
            self.publish_plan(plan, stamp);
        }
        plan
    }

    /// The plan as last found out, without asking. A login saved or removed since is another
    /// account: the answer is taken back, from the labels too.
    pub(super) fn known_plan(&self) -> AlpacaPlan {
        if !self.plan.paid.load(Ordering::Relaxed) {
            return AlpacaPlan::Basic;
        }
        if self.plan.paid_stamp.load(Ordering::Relaxed) != self.credentials.alpaca_login_stamp() {
            self.publish_plan(AlpacaPlan::Basic, self.credentials.alpaca_login_stamp());
            return AlpacaPlan::Basic;
        }
        AlpacaPlan::AlgoTraderPlus
    }

    /// Drops the answer held: a SIP request was refused as outside the plan, so the next request
    /// asks again.
    pub(super) fn forget_plan(&self) {
        *lock(&self.plan.asked) = None;
    }

    fn publish_plan(&self, plan: AlpacaPlan, stamp: u64) {
        self.plan.paid_stamp.store(stamp, Ordering::Relaxed);
        self.plan.paid.store(plan.is_paid(), Ordering::Relaxed);
        plan.publish();
    }

    /// Takes the plan as known without asking, and without telling the rest of the process,
    /// whose other tests read it.
    #[cfg(test)]
    pub(super) fn assume_plan(&self, plan: AlpacaPlan) {
        self.plan
            .paid_stamp
            .store(self.credentials.alpaca_login_stamp(), Ordering::Relaxed);
        self.plan.paid.store(plan.is_paid(), Ordering::Relaxed);
        *lock(&self.plan.asked) = Some(Asked {
            stamp: self.credentials.alpaca_login_stamp(),
            login: None,
            until_ms: i64::MAX,
            plan,
        });
    }
}

fn is_snapshot(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body).is_ok_and(|value| value.get("AAPL").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;
    use crate::venue::candles::{CandleRequest, CandleSource};
    use crate::venue::quotes::{QuoteRequest, QuoteSource};
    use crate::venue::streams::QuoteStream;
    use degenview_market_core::exchange::Market;
    use degenview_market_core::{Timeframe, VenueSymbol};
    use std::time::Duration;

    /// One bar of Friday 13 Nov 2026, inside the regular session.
    const MINUTES: &str =
        r#"{"bars":[{"t":"2026-11-13T15:00:00Z","o":1,"h":2,"l":1,"c":2,"v":1}]}"#;

    const PROBE: &str = "/snapshots?symbols=AAPL&feed=sip";
    const PAID: &str = r#"{"AAPL":{}}"#;

    /// A venue with saved keys that has not found the plan yet.
    fn unasked(rig: &Rig) -> Alpaca {
        rig.credentials.save_alpaca("key-id", "secret");
        Alpaca::new(&rig.context())
    }

    fn auth() -> AlpacaAuth {
        AlpacaAuth::keys("key-id", "secret")
    }

    /// The plan asked for the login as it is now.
    fn ask(alpaca: &Alpaca, auth: &AlpacaAuth) -> AlpacaPlan {
        alpaca.plan(auth, alpaca.credentials.alpaca_login_stamp())
    }

    fn bars(alpaca: &Alpaca, timeframe: Timeframe) {
        let aapl = VenueSymbol::new(DataSource::Alpaca, "AAPL");
        alpaca
            .fetch_candles(&CandleRequest::latest(&aapl, timeframe, 3))
            .expect("bars");
    }

    #[test]
    fn a_paid_account_is_found_once_and_takes_intraday_bars_and_trades_from_sip() {
        let rig = Rig::new();
        rig.http.on(PROBE, PAID).on("/AAPL/bars?", MINUTES);
        rig.http.on("/AAPL/bars?", MINUTES);
        let alpaca = unasked(&rig);
        let before = alpaca.login_stamp();
        bars(&alpaca, Timeframe::MINUTE_1);
        bars(&alpaca, Timeframe::MINUTE_1);

        let urls = rig.http.urls();
        assert_eq!(urls.len(), 3, "{urls:?}");
        assert!(urls[1].contains("feed=sip"), "{urls:?}");
        let (session, _) = alpaca.open(&[VenueSymbol::new(DataSource::Alpaca, "AAPL")]);
        assert_eq!(session.url, "wss://stream.data.alpaca.markets/v2/sip");
        assert_ne!(alpaca.login_stamp(), before, "the socket is opened again");
        assert_eq!(alpaca.symbol_allowance(), None);
    }

    #[test]
    fn a_paid_plan_ends_with_the_login_it_was_found_for() {
        for change in [
            |rig: &Rig| rig.credentials.save_alpaca("other", "secret"),
            |rig: &Rig| rig.credentials.forget_alpaca(),
        ] {
            let rig = Rig::new();
            let alpaca = unasked(&rig);
            alpaca.assume_plan(AlpacaPlan::AlgoTraderPlus);
            assert_eq!(alpaca.symbol_allowance(), None);

            change(&rig);
            let (session, _) = alpaca.open(&[]);
            assert_eq!(session.url, "wss://stream.data.alpaca.markets/v2/iex");
            assert_eq!(alpaca.symbol_allowance(), Some(30));
        }
    }

    #[test]
    fn an_answer_belongs_to_the_login_in_use_when_it_was_asked() {
        let rig = Rig::new();
        rig.http.on(PROBE, PAID).on(PROBE, PAID).on(PROBE, PAID);
        let alpaca = unasked(&rig);
        // A request signed with a login since replaced: good for that request alone.
        let (old, stamp) = alpaca.signed_in().expect("keys");
        rig.credentials.save_alpaca("other", "secret");
        assert_eq!(alpaca.plan(&old, stamp), AlpacaPlan::AlgoTraderPlus);
        assert_eq!(alpaca.symbol_allowance(), Some(30), "not the new account's");
        assert!(lock(&alpaca.plan.asked).is_none());

        // The first login saved again within the hour is asked about again, so that the
        // socket goes by the same plan as the requests.
        rig.credentials.save_alpaca("key-id", "secret");
        ask(&alpaca, &auth());
        rig.credentials.save_alpaca("key-id", "secret");
        assert_eq!(alpaca.symbol_allowance(), Some(30));
        ask(&alpaca, &auth());
        assert_eq!(alpaca.symbol_allowance(), None);
        assert_eq!(rig.http.urls().len(), 3);
    }

    #[test]
    fn the_first_request_of_a_login_holds_the_plan_it_found() {
        let rig = Rig::new();
        rig.http.on(PROBE, PAID).on("/AAPL/bars?", MINUTES);
        let alpaca = unasked(&rig);
        rig.credentials.find_alpaca_by_reading();
        bars(&alpaca, Timeframe::MINUTE_1);
        assert_eq!(alpaca.symbol_allowance(), None);
    }

    /// A paid account's SIP holds the pre and post market too, which the regular session leaves
    /// out: the page has room for them, so that a few wanted bars are still one request.
    #[test]
    fn a_few_paid_session_bars_are_looked_for_past_the_hours_outside_it() {
        // The rig stands at 07:00 New York on a Monday; four hours on, the session is open.
        // Shut, the 9 bars asked take the 1260 minutes outside a session with them.
        for (hours, limit) in [(0, "limit=1269&"), (4, "limit=9&")] {
            let rig = Rig::new();
            rig.clock.advance(Duration::from_secs(hours * 3_600));
            rig.http.on("/AAPL/bars?", MINUTES);
            let alpaca = unasked(&rig);
            alpaca.assume_plan(AlpacaPlan::AlgoTraderPlus);
            bars(&alpaca, Timeframe::MINUTE_1);
            let urls = rig.http.urls();
            assert!(urls[0].contains(limit), "{urls:?}");
        }
    }

    #[test]
    fn a_page_that_is_no_snapshot_is_not_the_paid_plan() {
        let rig = Rig::new();
        rig.http.on(PROBE, "<html>Sign in to the network</html>");
        assert_eq!(ask(&unasked(&rig), &auth()), AlpacaPlan::Basic);
    }

    #[test]
    fn a_free_account_keeps_iex_and_its_symbol_limit() {
        let rig = Rig::new();
        rig.http.fail(PROBE, Error::Status(403));
        rig.http
            .on("/AAPL/bars?", MINUTES)
            .on("/AAPL/bars?", MINUTES);
        let alpaca = unasked(&rig);
        bars(&alpaca, Timeframe::MINUTE_1);

        let urls = rig.http.urls();
        // SIP's history, then IEX's newest bars.
        assert!(urls[1].contains("feed=sip"), "{urls:?}");
        assert!(urls[2].contains("feed=iex"), "{urls:?}");
        let (session, _) = alpaca.open(&[]);
        assert_eq!(session.url, "wss://stream.data.alpaca.markets/v2/iex");
        assert_eq!(alpaca.symbol_allowance(), Some(30));
    }

    #[test]
    fn the_plan_is_asked_again_after_an_hour_and_sooner_when_nothing_was_told() {
        let rig = Rig::new();
        rig.http.fail(PROBE, Error::Status(429));
        let alpaca = unasked(&rig);
        assert_eq!(ask(&alpaca, &auth()), AlpacaPlan::Basic);
        assert_eq!(ask(&alpaca, &auth()), AlpacaPlan::Basic);
        assert_eq!(rig.http.urls().len(), 1);
        rig.clock.advance(Duration::from_millis(RETRY_MS as u64));
        ask(&alpaca, &auth());
        assert_eq!(rig.http.urls().len(), 2);

        // Another login is another account.
        ask(&alpaca, &AlpacaAuth::keys("other", "secret"));
        assert_eq!(rig.http.urls().len(), 3);

        let rig = Rig::new();
        rig.http.fail(PROBE, Error::Status(403));
        let alpaca = unasked(&rig);
        ask(&alpaca, &auth());
        rig.clock.advance(Duration::from_millis(HOLD_MS as u64 - 1));
        ask(&alpaca, &auth());
        assert_eq!(rig.http.urls().len(), 1);
        rig.clock.advance(Duration::from_millis(1));
        ask(&alpaca, &auth());
        assert_eq!(rig.http.urls().len(), 2);
    }

    #[test]
    fn a_paid_accounts_quotes_are_one_real_time_round() {
        let rig = Rig::new();
        rig.http.on(
            "/snapshots?symbols=AAPL&feed=sip",
            r#"{"AAPL":{"latestTrade":{"p":190.5,"t":"2026-11-16T17:00:00Z"}}}"#,
        );
        let alpaca = unasked(&rig);
        alpaca.assume_plan(AlpacaPlan::AlgoTraderPlus);
        let outcome = alpaca
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(DataSource::Alpaca, "AAPL")],
            )
            .expect("quotes");
        assert_eq!(outcome.outcome.quotes["AAPL"].price, 190.5);
        assert_eq!(rig.http.urls().len(), 1);
    }

    #[test]
    fn a_refused_sip_request_on_the_paid_plan_asks_about_the_plan_again() {
        let rig = Rig::new();
        rig.http.fail("/AAPL/bars?", Error::Status(403));
        let alpaca = unasked(&rig);
        alpaca.assume_plan(AlpacaPlan::AlgoTraderPlus);
        let aapl = VenueSymbol::new(DataSource::Alpaca, "AAPL");
        let refused = alpaca
            .fetch_candles(&CandleRequest::latest(&aapl, Timeframe::MINUTE_1, 3))
            .unwrap_err();
        assert_eq!(refused.kind, ErrorKind::NotInPlan);
        assert!(lock(&alpaca.plan.asked).is_none());
    }
}
