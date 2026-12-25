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
    /// The login that was asked about; `None` stands for any, in a test.
    login: Option<AlpacaAuth>,
    until_ms: i64,
    plan: AlpacaPlan,
}

impl Alpaca {
    /// The plan of the account `auth` signs in to, asking Alpaca when it is not known. A request
    /// that tells nothing keeps what was known of this login, else Basic.
    pub(super) fn plan(&self, auth: &AlpacaAuth) -> AlpacaPlan {
        let mut asked = lock(&self.plan.asked);
        let now = self.clock.now_ms();
        let known = asked
            .as_ref()
            .filter(|asked| asked.login.as_ref().is_none_or(|login| login == auth));
        if let Some(known) = known.filter(|known| now < known.until_ms) {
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
            Ok(_) => (AlpacaPlan::AlgoTraderPlus, HOLD_MS),
            Err(error) if error.kind == ErrorKind::NotInPlan => (AlpacaPlan::Basic, HOLD_MS),
            Err(_) => (before.unwrap_or_default(), RETRY_MS),
        };
        *asked = Some(Asked {
            login: Some(auth.clone()),
            until_ms: now + hold,
            plan,
        });
        self.publish_plan(plan);
        plan
    }

    /// The plan as last found out, without asking. A login saved or removed since is another
    /// account: the answer is taken back, from the labels too.
    pub(super) fn known_plan(&self) -> AlpacaPlan {
        if !self.plan.paid.load(Ordering::Relaxed) {
            return AlpacaPlan::Basic;
        }
        if self.plan.paid_stamp.load(Ordering::Relaxed) != self.credentials.alpaca_login_stamp() {
            self.publish_plan(AlpacaPlan::Basic);
            return AlpacaPlan::Basic;
        }
        AlpacaPlan::AlgoTraderPlus
    }

    /// Drops the answer held: a SIP request was refused as outside the plan, so the next request
    /// asks again.
    pub(super) fn forget_plan(&self) {
        *lock(&self.plan.asked) = None;
    }

    fn publish_plan(&self, plan: AlpacaPlan) {
        self.plan
            .paid_stamp
            .store(self.credentials.alpaca_login_stamp(), Ordering::Relaxed);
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
            login: None,
            until_ms: i64::MAX,
            plan,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::DAYS;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;
    use crate::venue::candles::{CandleRequest, CandleSource};
    use crate::venue::quotes::{QuoteRequest, QuoteSource};
    use crate::venue::streams::QuoteStream;
    use degenview_market_core::exchange::Market;
    use degenview_market_core::{Timeframe, VenueSymbol};
    use std::time::Duration;

    const PROBE: &str = "/snapshots?symbols=AAPL&feed=sip";

    /// A venue with saved keys that has not found the plan yet.
    fn unasked(rig: &Rig) -> Alpaca {
        rig.credentials.save_alpaca("key-id", "secret");
        Alpaca::new(&rig.context())
    }

    fn auth() -> AlpacaAuth {
        AlpacaAuth::keys("key-id", "secret")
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
        rig.http.on(PROBE, "{}").on("/AAPL/bars?", DAYS);
        rig.http.on("/AAPL/bars?", DAYS);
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
    fn a_free_account_keeps_iex_and_its_symbol_limit() {
        let rig = Rig::new();
        rig.http.fail(PROBE, Error::Status(403));
        rig.http.on("/AAPL/bars?", DAYS);
        let alpaca = unasked(&rig);
        bars(&alpaca, Timeframe::MINUTE_1);

        let urls = rig.http.urls();
        assert!(urls[1].contains("feed=iex"), "{urls:?}");
        let (session, _) = alpaca.open(&[]);
        assert_eq!(session.url, "wss://stream.data.alpaca.markets/v2/iex");
        assert_eq!(alpaca.symbol_allowance(), Some(30));
    }

    #[test]
    fn the_plan_is_asked_again_after_an_hour_and_sooner_when_nothing_was_told() {
        let rig = Rig::new();
        rig.http.fail(PROBE, Error::Status(429));
        let alpaca = unasked(&rig);
        assert_eq!(alpaca.plan(&auth()), AlpacaPlan::Basic);
        assert_eq!(alpaca.plan(&auth()), AlpacaPlan::Basic);
        assert_eq!(rig.http.urls().len(), 1);
        rig.clock.advance(Duration::from_millis(RETRY_MS as u64));
        alpaca.plan(&auth());
        assert_eq!(rig.http.urls().len(), 2);

        // Another login is another account.
        alpaca.plan(&AlpacaAuth::keys("other", "secret"));
        assert_eq!(rig.http.urls().len(), 3);

        let rig = Rig::new();
        rig.http.fail(PROBE, Error::Status(403));
        let alpaca = unasked(&rig);
        alpaca.plan(&auth());
        rig.clock.advance(Duration::from_millis(HOLD_MS as u64 - 1));
        alpaca.plan(&auth());
        assert_eq!(rig.http.urls().len(), 1);
        rig.clock.advance(Duration::from_millis(1));
        alpaca.plan(&auth());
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
