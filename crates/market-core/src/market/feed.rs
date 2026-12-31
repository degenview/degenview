//! Which Alpaca data feed serves bars of a timeframe, and what a chart says about it.
//!
//! IEX is a single venue: real time, but its volume is 2-4% of the consolidated one, which skews
//! Volume, VWAP and every volume-based script. SIP carries every US venue: real time on the paid
//! plan (Algo Trader Plus), 15 minutes late on the free one (Basic). A paid account takes every bar
//! from SIP. On Basic the delay is invisible on a daily bar, so bars of a day and longer come from
//! SIP. Intraday bars stay live on IEX: [`AlpacaFeed::for_bars`] names the feed of the newest one,
//! and the venue fills the history behind it from SIP. Which plan the account has is found by the Alpaca venue and
//! published here ([`AlpacaPlan::publish`]); until then it counts as Basic.
//!
//! IEX holds almost nothing outside the regular session, so a chart that shows more of the day
//! ([`SessionMode`]) takes all of its bars from SIP, which has the exchanges' night too. The
//! off-exchange night (Blue Ocean) is a feed of its own, which the 24 hour session adds.

use super::contract::ContractKind;
use crate::market::session::SessionMode;
use crate::{DataSource, Timeframe};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

/// How long after the regular close a stock's bars may still change: a Basic account gets the
/// consolidated tape 15 minutes late, and late trades follow.
const SETTLING_MS: i64 = 20 * 60_000;
/// How long after a late market's last bar has arrived it may still change.
const LATE_TRADES_MS: i64 = 5 * 60_000;

/// How often a source is asked for candles that cannot change but for a late correction. Well
/// under the 30 seconds after which paper trading refuses an order's price, the strictest of the
/// ages a stock's data is held to.
pub const SETTLED_POLL: Duration = Duration::from_secs(20);

/// How long after a socket delivered a bar it still stands in for asking again.
const STREAM_FRESH: Duration = Duration::from_secs(10);

/// How often a [`DataSource::metered_poll`] source is asked while its socket delivers: the
/// answer only mends what the socket missed.
const METERED_STREAMING_POLL: Duration = Duration::from_secs(60);

/// And while it does not: well under the 30 seconds after which paper trading refuses a price.
const METERED_QUIET_POLL: Duration = Duration::from_secs(15);

/// The market data plan of the Alpaca account in use. Alpaca states it nowhere, so the venue finds
/// out by asking for SIP data.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AlpacaPlan {
    /// The free plan: IEX in real time, SIP 15 minutes late.
    #[default]
    Basic,
    /// SIP in real time.
    AlgoTraderPlus,
}

/// The plan last published ([`published`]); [`UNPUBLISHED`] until one is.
static PLAN: AtomicU8 = AtomicU8::new(UNPUBLISHED);
const UNPUBLISHED: u8 = 0;
/// How often the published plan has changed, and with it which feeds Alpaca's bars come from
/// ([`DataSource::feed_revision`]).
static FEED_REVISION: AtomicU64 = AtomicU64::new(0);

impl AlpacaPlan {
    /// The plan last published; Basic until one is.
    pub fn current() -> Self {
        if PLAN.load(Ordering::Relaxed) == Self::AlgoTraderPlus.published() {
            Self::AlgoTraderPlus
        } else {
            Self::Basic
        }
    }

    /// Makes this the plan charts, labels and paper trading go by.
    pub fn publish(self) {
        let before = PLAN.swap(self.published(), Ordering::SeqCst);
        if self.changes_feeds(before) {
            FEED_REVISION.fetch_add(1, Ordering::SeqCst);
        }
    }

    const fn published(self) -> u8 {
        match self {
            Self::Basic => 1,
            Self::AlgoTraderPlus => 2,
        }
    }

    /// Whether publishing this plan after `before` moves bars to other feeds. The first plan
    /// found does not: every request for bars finds the plan first, so none came from another.
    const fn changes_feeds(self, before: u8) -> bool {
        before != UNPUBLISHED && before != self.published()
    }

    pub const fn is_paid(self) -> bool {
        matches!(self, Self::AlgoTraderPlus)
    }
}

/// An Alpaca stock data feed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlpacaFeed {
    Iex,
    Sip,
    /// Blue Ocean ATS: 20:00 to 04:00 New York, 15 minutes late on Basic.
    Boats,
}

impl AlpacaFeed {
    /// The feed bars of `bar` (the length asked of Alpaca, not a folded one) of a series showing
    /// `session` come from on `plan`.
    pub const fn for_bars(bar: Timeframe, session: SessionMode, plan: AlpacaPlan) -> Self {
        if !plan.is_paid() && bar.is_intraday() && matches!(session, SessionMode::Regular) {
            Self::Iex
        } else {
            Self::Sip
        }
    }

    /// The `feed` query parameter.
    pub const fn query(self) -> &'static str {
        match self {
            Self::Iex => "iex",
            Self::Sip => "sip",
            Self::Boats => "boats",
        }
    }

    /// Whether `plan` may get this feed 15 minutes late. Blue Ocean's counts as late on every
    /// plan: Alpaca's docs do not say which plan has it in real time.
    pub const fn is_delayed(self, plan: AlpacaPlan) -> bool {
        match self {
            Self::Iex => false,
            Self::Sip => !plan.is_paid(),
            Self::Boats => true,
        }
    }
}

/// Whether Alpaca's bars of a share may be late on `plan`: those of a feed it delays, and on any
/// plan the 24 hour chart's intraday bars, whose night is Blue Ocean's.
fn alpaca_bars_late(timeframe: Timeframe, session: SessionMode, plan: AlpacaPlan) -> bool {
    AlpacaFeed::for_bars(timeframe, session, plan).is_delayed(plan)
        || session == SessionMode::Hours24 && timeframe.is_intraday()
}

impl DataSource {
    /// Which feeds the candles of `symbol` come from, as a number that moves when they change (an
    /// Alpaca account's plan; 0 for a market with one feed). Candles of two revisions are two
    /// series and are never joined. Note it before asking for candles, so that an answer a change
    /// overtook is not taken for one of the new feed.
    pub fn feed_revision(self, symbol: &str) -> u64 {
        let alpaca =
            |source: Self, symbol: &str| source == Self::Alpaca && source.option(symbol).is_none();
        let follows_the_plan = alpaca(self, symbol)
            || self
                .legs(symbol)
                .iter()
                .any(|leg| alpaca(leg.source, &leg.symbol));
        if follows_the_plan {
            FEED_REVISION.load(Ordering::SeqCst)
        } else {
            0
        }
    }

    /// How a chart of `symbol` at `timeframe` names where its bars come from: the exchange, and
    /// for Alpaca the feed that carries them. [`DataSource::display_name`] stays the venue's
    /// stable name; portfolio and paper keys are built from it. What a person reads is written in
    /// words of the language in use by `model::labels::chart_feed`, which adds what this crate has
    /// no words for.
    pub fn chart_feed_label(
        self,
        symbol: &str,
        timeframe: Timeframe,
        session: SessionMode,
    ) -> &'static str {
        self.chart_feed_label_on(symbol, timeframe, session, AlpacaPlan::current())
    }

    fn chart_feed_label_on(
        self,
        symbol: &str,
        timeframe: Timeframe,
        session: SessionMode,
        plan: AlpacaPlan,
    ) -> &'static str {
        if self == Self::Alpaca && self.option(symbol).is_some() {
            return "Alpaca (indicative · 15 min delay)";
        }
        match (self, AlpacaFeed::for_bars(timeframe, session, plan)) {
            (Self::Alpaca, AlpacaFeed::Sip) if plan.is_paid() => "Alpaca (SIP)",
            (Self::Alpaca, AlpacaFeed::Sip) => "Alpaca (SIP · 15 min delay on Basic)",
            // SIP's history with IEX's newest bars.
            (Self::Alpaca, AlpacaFeed::Iex) => "Alpaca (SIP · live IEX)",
            (source, _) => source.display_name(),
        }
    }

    /// Whether no bar of `symbol` is expected to change at `now_ms`: a market that trades in sessions, from
    /// shortly after a close to the next open of the hours `shown`. Asking then as often as inside
    /// them spends the account's requests on the same answer.
    pub fn bars_are_settled(self, symbol: &str, shown: SessionMode, now_ms: i64) -> bool {
        // The user's own data can be corrected at any hour, on whatever hours it keeps.
        if self.restates_history(symbol) {
            return false;
        }
        let (held, name) = self.hours_market(symbol);
        if held != self {
            return held.bars_are_settled(&name, shown, now_ms);
        }
        let grid = self.session_grid(symbol, shown);
        // A market can be later than that: its last bars have yet to arrive.
        let settling = self
            .bars_delay(symbol, shown)
            .map_or(0, |delay| delay.as_millis() as i64 + LATE_TRADES_MS)
            .max(SETTLING_MS);
        // An exchange with hours of its own keeps those, not New York's.
        if let Some(schedule) = self.schedule(symbol) {
            return !(schedule.is_open(now_ms) || schedule.is_open(now_ms - settling));
        }
        if !grid.is_us_session() {
            return false;
        }
        let day = grid.session_day(now_ms);
        let moving = grid.day_open_ms(day)..grid.day_close_ms(day) + settling;
        !(grid.exchanges().is_trading_day(day) && moving.contains(&now_ms))
    }

    /// How often candles are asked of a source that weighs every request against one small
    /// allowance per address (Hyperliquid: 1,200 a minute, 20 or more a request): seldom while
    /// its socket brings the bar, oftener while it does not. `since_push` is how long ago the
    /// socket last delivered one of the series. `None` for a source with no such allowance.
    pub fn metered_poll(self, since_push: Option<Duration>) -> Option<Duration> {
        (self == Self::Hyperliquid).then(|| {
            if since_push.is_some_and(|age| age < STREAM_FRESH) {
                METERED_STREAMING_POLL
            } else {
                METERED_QUIET_POLL
            }
        })
    }

    /// Whether this source answers from what is kept on this computer (Tiingo's archive), and is
    /// a currency market, whose week and whose quiet pairs the rules of a kept price follow
    /// (`KEPT_PRICE_AGE_SECS`, the weekend). See [`Self::answers_with_kept_readings`] for the
    /// part that does not depend on that.
    pub fn answers_from_kept_prices(self) -> bool {
        self == Self::Tiingo
    }

    /// Whether this source may answer a request with a reading it kept when the request fails or
    /// is refused (Tiingo's archive, the crypto market caps' kept windows and listing): the
    /// answer arriving says nothing of how old its price is, only the price's own time does, so
    /// a quote is as current as that time and not as the moment it was received.
    pub fn answers_with_kept_readings(self) -> bool {
        self.answers_from_kept_prices() || self == Self::CryptoCap
    }

    /// Whether a watchlist polls this source's quotes although its socket carries its prices:
    /// Tiingo's poll is what downloads the history it keeps, biquote's socket says neither
    /// whether a market is open nor what its day's change is measured from, Bitstamp's,
    /// Deriv's, KuCoin's, BingX's and dxFeed's carry the last price alone, and Alpaca's trades say
    /// nothing of the previous close, the volume or the extended hours' price.
    pub fn polls_beside_its_stream(self) -> bool {
        self.answers_from_kept_prices()
            || matches!(
                self,
                Self::Biquote
                    | Self::Bitstamp
                    | Self::Deriv
                    | Self::KuCoin
                    | Self::BingX
                    | Self::Alpaca
                    | Self::DxFeed
            )
    }

    /// Whether a tick of this source's socket is the last trade's price and nothing else: the
    /// day's figures beside it are the last poll's. True of the crypto exchanges whose sockets
    /// send prices, of Deriv's ticks, and of Alpaca's and dxFeed's trades.
    pub fn ticks_are_bare_trades(self) -> bool {
        matches!(
            self,
            Self::Bitstamp | Self::Deriv | Self::KuCoin | Self::BingX | Self::Alpaca | Self::DxFeed
        )
    }

    /// Whether a tick of this source's socket does not say whether its market is open, so only
    /// what a recent poll answered does: biquote's and dxFeed's, which also send a shut market's
    /// last price.
    pub fn ticks_lack_market_state(self) -> bool {
        matches!(self, Self::Biquote | Self::DxFeed)
    }

    /// Whether a quote of this source is only as new as the tick it carries: Tiingo's kept prices,
    /// biquote, which answers a request with a tick that may be minutes old, dxFeed, whose demo runs a
    /// quarter hour late, and a terminal, whose last tick stands while its market is shut. Paper trading
    /// ages such a quote from its tick, not from when it was read.
    pub fn prices_age_from_their_tick(self) -> bool {
        self.answers_with_kept_readings()
            || matches!(
                self,
                Self::DxFeed | Self::Biquote | Self::MetaTrader | Self::Custom
            )
    }

    /// Whether the last close of a chart of `symbol` at `timeframe` is the newest price there is
    /// for it on this account (a market published late is as late as its quote). False for a
    /// share's Alpaca bars the account may get 15 minutes late ([`alpaca_bars_late`]; an option's bars
    /// are as new as its quotes, whatever their length), for bars read from what is kept, which
    /// may end long ago, for biquote and a terminal, whose shut markets answer with their last
    /// bars and say so only beside a quote, and for the days of a Yahoo future, which around a roll
    /// stay on the expiring month while its quote has moved to the next.
    pub fn bars_are_real_time(
        self,
        symbol: &str,
        timeframe: Timeframe,
        session: SessionMode,
    ) -> bool {
        self.bars_are_real_time_on(symbol, timeframe, session, AlpacaPlan::current())
    }

    fn bars_are_real_time_on(
        self,
        symbol: &str,
        timeframe: Timeframe,
        session: SessionMode,
        plan: AlpacaPlan,
    ) -> bool {
        // A formula's bar is no newer than its oldest leg's.
        let legs = self.legs(symbol);
        if !legs.is_empty() {
            return legs.iter().all(|leg| {
                leg.source
                    .bars_are_real_time_on(&leg.symbol, timeframe, session, plan)
            });
        }
        let rolls_late = !timeframe.is_intraday()
            && self
                .contract(symbol)
                .is_some_and(|contract| contract.kind == ContractKind::Future);
        !(self.answers_with_kept_readings()
            || matches!(
                self,
                Self::DxFeed | Self::Biquote | Self::MetaTrader | Self::Custom
            )
            || self == Self::Alpaca
                && self.option(symbol).is_none()
                && alpaca_bars_late(timeframe, session, plan)
            || rolls_late)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::parse_iso8601;

    #[test]
    fn only_a_plan_that_replaces_another_moves_the_feeds() {
        let (basic, paid) = (AlpacaPlan::Basic, AlpacaPlan::AlgoTraderPlus);
        assert!(!paid.changes_feeds(UNPUBLISHED));
        assert!(!basic.changes_feeds(UNPUBLISHED));
        assert!(!paid.changes_feeds(paid.published()));
        assert!(paid.changes_feeds(basic.published()));
        assert!(basic.changes_feeds(paid.published()));
    }

    #[test]
    fn a_vietnamese_shares_bars_settle_after_its_own_close_not_new_yorks() {
        let settled = |text: &str| {
            DataSource::Vci.bars_are_settled(
                "FPT",
                SessionMode::Regular,
                parse_iso8601(text).unwrap(),
            )
        };
        // Monday 2026-12-14 on the Ho Chi Minh clock: 10:00 trades, 14:55 is the settling
        // minutes after the close, 15:10 is settled, and so is the evening.
        assert!(!settled("2026-12-14T03:00:00Z"));
        assert!(!settled("2026-12-14T07:55:00Z"));
        assert!(settled("2026-12-14T08:10:00Z"));
        assert!(settled("2026-12-14T14:00:00Z"));
        // Saturday.
        assert!(settled("2026-12-12T03:00:00Z"));
    }

    #[test]
    fn a_russian_shares_bars_settle_after_the_moscow_exchanges_own_hours() {
        let settled = |text: &str| {
            DataSource::Moex.bars_are_settled(
                "SBER",
                SessionMode::Regular,
                parse_iso8601(text).unwrap(),
            )
        };
        // Monday 2026-12-14 on the Moscow clock (UTC+3): 12:00 trades, the evening trades until
        // 23:50, and the settling minutes after it pass by 00:10.
        assert!(!settled("2026-12-14T09:00:00Z"));
        assert!(!settled("2026-12-14T19:00:00Z"));
        assert!(!settled("2026-12-14T20:55:00Z"));
        assert!(settled("2026-12-14T21:10:00Z"));
        // The night before the morning session.
        assert!(settled("2026-12-14T02:00:00Z"));
        // Saturday has its own session, until 19:00 on the Moscow clock.
        assert!(!settled("2026-12-12T12:00:00Z"));
        assert!(settled("2026-12-12T17:00:00Z"));
    }

    #[test]
    fn a_stocks_bars_are_settled_outside_the_session_and_its_late_data() {
        let settled = |text: &str| {
            DataSource::Alpaca.bars_are_settled(
                "AAPL",
                SessionMode::Regular,
                parse_iso8601(text).unwrap(),
            )
        };
        // Monday 30 November 2026: the session is 14:30 to 21:00 UTC.
        assert!(settled("2026-11-30T14:29:59Z"));
        assert!(!settled("2026-11-30T14:30:00Z"));
        assert!(
            !settled("2026-11-30T21:19:59Z"),
            "late data is still coming"
        );
        assert!(settled("2026-11-30T21:20:00Z"));
        // The half day after Thanksgiving closes at 18:00 UTC.
        assert!(!settled("2026-11-27T18:19:00Z"));
        assert!(settled("2026-11-27T18:20:00Z"));
        // Thanksgiving and a Saturday, at what would be midsession.
        assert!(settled("2026-11-26T17:00:00Z"));
        assert!(settled("2026-11-28T17:00:00Z"));
        // The clocks differ in summer: 09:30 New York is 13:30 UTC.
        assert!(!settled("2026-07-06T13:30:00Z"));
    }

    #[test]
    fn a_european_funds_bars_are_settled_outside_its_exchange_hours() {
        let settled = |text: &str| {
            DataSource::Yahoo.bars_are_settled(
                "DCAM.PA",
                SessionMode::Regular,
                parse_iso8601(text).unwrap(),
            )
        };
        // Monday 30 November 2026: 09:00 to 17:30 Central European time is 08:00 to 16:30 UTC.
        assert!(settled("2026-11-30T07:59:59Z"));
        assert!(!settled("2026-11-30T08:00:00Z"));
        assert!(
            !settled("2026-11-30T16:49:59Z"),
            "late data is still coming"
        );
        assert!(settled("2026-11-30T16:50:00Z"));
        // A Saturday, at what would be midsession.
        assert!(settled("2026-11-28T12:00:00Z"));
        // Summer time: the session is an hour earlier in UTC.
        assert!(!settled("2026-07-06T07:00:00Z"));
    }

    /// Zurich's last bars arrive half an hour after its close, 16:30 UTC in winter, Milan's twenty
    /// minutes after.
    #[test]
    fn a_late_markets_bars_are_not_settled_before_they_have_arrived() {
        for (symbol, moving, settled) in [
            ("NESN.SW", "2026-11-30T16:49:59Z", "2026-11-30T16:50:00Z"),
            ("ENI.MI", "2026-11-30T16:49:59Z", "2026-11-30T16:50:00Z"),
        ] {
            let is_settled = |text: &str| {
                DataSource::Yahoo.bars_are_settled(
                    symbol,
                    SessionMode::Regular,
                    parse_iso8601(text).unwrap(),
                )
            };
            assert!(!is_settled(moving), "{symbol}");
            assert!(is_settled(settled), "{symbol}");
        }
    }

    #[test]
    fn a_market_that_never_shuts_is_never_settled() {
        let saturday = parse_iso8601("2026-11-28T17:00:00Z").unwrap();
        for source in [
            DataSource::Binance,
            DataSource::Oanda,
            DataSource::Polymarket,
        ] {
            assert!(
                !source.bars_are_settled("X", SessionMode::Regular, saturday),
                "{source:?}"
            );
        }
    }

    #[test]
    fn extended_hours_bars_move_while_the_extended_market_trades() {
        let settled = |shown, text: &str| {
            DataSource::Alpaca.bars_are_settled("AAPL", shown, parse_iso8601(text).unwrap())
        };
        // Wednesday 2 December 2026, New York five hours behind UTC: 06:00 and 22:00 there.
        let (early, night) = ("2026-12-02T11:00:00Z", "2026-12-03T03:00:00Z");
        assert!(settled(SessionMode::Regular, early));
        assert!(!settled(SessionMode::Extended, early));
        assert!(settled(SessionMode::Extended, night));
        assert!(!settled(SessionMode::Hours24, night));
        assert!(!settled(SessionMode::Hours23, night));
    }

    /// IEX trades too little outside the regular session to draw it.
    #[test]
    fn hours_outside_the_session_come_from_sip() {
        for session in [
            SessionMode::Extended,
            SessionMode::Hours24,
            SessionMode::Hours23,
        ] {
            assert_eq!(
                AlpacaFeed::for_bars(Timeframe::HOUR_1, session, AlpacaPlan::Basic).query(),
                "sip"
            );
            assert!(!DataSource::Alpaca.bars_are_real_time("AAPL", Timeframe::HOUR_1, session));
        }
    }

    #[test]
    fn a_paid_plan_takes_every_bar_from_sip_in_real_time() {
        let paid = AlpacaPlan::AlgoTraderPlus;
        let hour = Timeframe::HOUR_1;
        for session in [
            SessionMode::Regular,
            SessionMode::Extended,
            SessionMode::Hours23,
        ] {
            for timeframe in [hour, Timeframe::DAY_1] {
                assert_eq!(
                    AlpacaFeed::for_bars(timeframe, session, paid),
                    AlpacaFeed::Sip
                );
                assert_eq!(
                    DataSource::Alpaca.chart_feed_label_on("AAPL", timeframe, session, paid),
                    "Alpaca (SIP)"
                );
                assert!(
                    DataSource::Alpaca.bars_are_real_time_on("AAPL", timeframe, session, paid),
                    "{session:?} {timeframe}"
                );
            }
        }
        // The 24 hour chart's night is Blue Ocean's, not known to be real time on any plan.
        let real = |timeframe| {
            DataSource::Alpaca.bars_are_real_time_on("AAPL", timeframe, SessionMode::Hours24, paid)
        };
        assert!(!real(hour));
        assert!(real(Timeframe::DAY_1));
    }

    #[test]
    fn a_metered_source_is_asked_seldom_only_while_its_socket_delivers() {
        let poll =
            |age: Option<u64>| DataSource::Hyperliquid.metered_poll(age.map(Duration::from_secs));
        assert_eq!(poll(None), Some(METERED_QUIET_POLL));
        assert_eq!(poll(Some(1)), Some(METERED_STREAMING_POLL));
        assert_eq!(poll(Some(10)), Some(METERED_QUIET_POLL));
        assert_eq!(DataSource::Binance.metered_poll(None), None);
    }

    #[test]
    fn days_and_longer_come_from_sip_minutes_and_hours_from_iex() {
        for timeframe in [Timeframe::DAY_1, Timeframe::WEEK_1, Timeframe::MONTH_1] {
            assert_eq!(
                AlpacaFeed::for_bars(timeframe, SessionMode::Regular, AlpacaPlan::Basic).query(),
                "sip"
            );
        }
        for timeframe in [Timeframe::MINUTE_1, Timeframe::HOUR_1] {
            assert_eq!(
                AlpacaFeed::for_bars(timeframe, SessionMode::Regular, AlpacaPlan::Basic).query(),
                "iex"
            );
        }
    }

    #[test]
    fn a_charts_feed_is_the_feed_of_the_bars_it_is_folded_from() {
        let timeframes = Timeframe::PRESETS.into_iter().chain(
            ["2d", "3h", "22m", "24h", "3M", "1Y"].map(|text| Timeframe::parse(text).unwrap()),
        );
        for timeframe in timeframes {
            let Some(plan) = DataSource::Alpaca.plan(timeframe) else {
                continue;
            };
            assert_eq!(
                AlpacaFeed::for_bars(timeframe, SessionMode::Regular, AlpacaPlan::Basic),
                AlpacaFeed::for_bars(plan.base(), SessionMode::Regular, AlpacaPlan::Basic),
                "{timeframe}"
            );
        }
    }

    #[test]
    fn a_chart_names_the_feed_that_carries_its_timeframe() {
        assert_eq!(
            DataSource::Alpaca.chart_feed_label("AAPL", Timeframe::HOUR_1, SessionMode::Regular),
            "Alpaca (SIP · live IEX)"
        );
        assert_eq!(
            DataSource::Alpaca.chart_feed_label("AAPL", Timeframe::DAY_1, SessionMode::Regular),
            "Alpaca (SIP · 15 min delay on Basic)"
        );
        assert_eq!(
            DataSource::Binance.chart_feed_label("AAPL", Timeframe::DAY_1, SessionMode::Regular),
            "Binance"
        );
    }

    #[test]
    fn a_source_that_answers_from_kept_readings_is_told_from_one_that_follows_the_forex_week() {
        use DataSource::*;
        for source in DataSource::ALL {
            // Tiingo is both; the crypto market caps answer from what they kept and are no
            // currency market, so none of the forex rules (five-minute window, weekend) is theirs.
            assert_eq!(
                source.answers_with_kept_readings(),
                matches!(source, Tiingo | CryptoCap),
                "{source:?}"
            );
            assert_eq!(
                source.answers_from_kept_prices(),
                source == Tiingo,
                "{source:?}"
            );
            assert_eq!(
                source.polls_beside_its_stream(),
                matches!(
                    source,
                    Tiingo | Biquote | Bitstamp | Deriv | KuCoin | BingX | Alpaca | DxFeed
                ),
                "{source:?}"
            );
            assert_eq!(
                source.ticks_are_bare_trades(),
                matches!(source, Bitstamp | Deriv | KuCoin | BingX | Alpaca | DxFeed),
                "{source:?}"
            );
        }
    }

    #[test]
    fn the_venue_name_stays_put_because_portfolio_and_paper_keys_use_it() {
        assert_eq!(DataSource::Alpaca.display_name(), "Alpaca (IEX)");
    }

    #[test]
    fn only_alpaca_sip_bars_may_be_late() {
        let real = |source: DataSource, symbol, timeframe| {
            source.bars_are_real_time(symbol, timeframe, SessionMode::Regular)
        };
        assert!(real(DataSource::Alpaca, "AAPL", Timeframe::HOUR_1));
        assert!(!real(DataSource::Alpaca, "AAPL", Timeframe::DAY_1));
        assert!(real(DataSource::Binance, "BTCUSDT", Timeframe::DAY_1));
        assert!(!real(DataSource::Tiingo, "AAPL", Timeframe::HOUR_1));
        assert!(real(DataSource::Yahoo, "ZC=F", Timeframe::HOUR_1));
        assert!(!real(DataSource::Yahoo, "ZC=F", Timeframe::DAY_1));
        assert!(!real(DataSource::Yahoo, "ZC=F", Timeframe::WEEK_1));
        assert!(real(DataSource::Yahoo, "EURUSD=X", Timeframe::DAY_1));
        assert!(real(DataSource::Yahoo, "AAPL", Timeframe::DAY_1));
        // A cap's windows are kept too.
        assert!(!real(DataSource::CryptoCap, "TOTAL", Timeframe::HOUR_1));
    }

    /// At 06:00 New York `^VIX` is being calculated and a stock is not; its candles settle twenty
    /// minutes after 16:15.
    #[test]
    fn vix_bars_move_on_its_own_hours() {
        let settled = |symbol, text: &str| {
            DataSource::Yahoo.bars_are_settled(
                symbol,
                SessionMode::Regular,
                parse_iso8601(text).unwrap(),
            )
        };
        // Wednesday 2 December 2026, New York five hours behind UTC.
        assert!(!settled("^VIX", "2026-12-02T11:00:00Z"));
        assert!(settled("^GSPC", "2026-12-02T11:00:00Z"));
        assert!(settled("^VIX", "2026-12-02T08:14:59Z"));
        assert!(!settled("^VIX", "2026-12-02T21:34:59Z"));
        assert!(settled("^VIX", "2026-12-02T21:35:00Z"));
    }
}

#[cfg(test)]
mod formula_tests {
    use super::*;

    #[test]
    fn a_formula_settles_with_the_leg_whose_hours_it_keeps() {
        // Thursday 2026-12-10, 11:00 UTC: Paris is trading.
        let open = 20_797 * 86_400_000 + 11 * 3_600_000;
        for symbol in [
            "YAHOO:DCAM.PA/BINANCE:BTCUSDT",
            "BINANCE:BTCUSDT/YAHOO:DCAM.PA",
        ] {
            assert!(
                !DataSource::Formula.bars_are_settled(symbol, SessionMode::Regular, open),
                "{symbol}"
            );
        }
    }
}
