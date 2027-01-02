//! Where a market cuts its buckets: the UTC grid every crypto source shares, the regular US
//! equity session, or the forex trading day. A stock's day is not a UTC day: its intraday candles
//! open at the session open (09:30 New York), every session restarts them, the last one is cut at
//! the close (16:00, or 13:00 on a half day), and the hours around the session hold none
//! (TradingView, `NASDAQ:AAPL`: 4h is `09:30` and `13:30`, 1h is `09:30 10:30 … 15:30`). Days,
//! weeks and months are the same on those two grids; only the instant a bucket stops trading
//! (`session_end_ms`) differs, a stock's day ending at the close.
//!
//! A currency pair trades around the clock from Sunday 17:00 to Friday 17:00 New York, and its day
//! rolls over at 17:00 ([`session::forex`]). Every bucket of it is cut on that day: intraday ones
//! anchor at the rollover (4h is `17:00 21:00 01:00 05:00 09:00 13:00` New York), and days, weeks
//! and months are made of whole trading days, each counted as the date it closes on. The two
//! trading days that close on a weekend hold no candles.
//!
//! A future keeps the same days, weeks and months, but its session opens after the rollover and
//! its intraday buckets count from that open (TradingView, 2026-12-07). [`Grid::Globex`] (metals,
//! energy and equity indices, `COMEX:GC1!`, `CME_MINI:ES1!`) opens at 18:00, so 4h is
//! `18:00 22:00 02:00 06:00 10:00 14:00`; [`Grid::Grains`] (`CBOT:ZC1!`) opens at 20:00, so 4h is
//! `20:00 00:00 04:00 08:00 12:00`. Their hours are the exchange's, in New York time: Chicago
//! changes its clocks on the same days.
//!
//! A stock chart may show more than the regular session ([`session::SessionMode`]). Its intraday
//! buckets then count from that session's open and are cut at its close (TradingView,
//! `NASDAQ:AAPL`, 2026-12-07): [`Grid::UsExtended`] runs 04:00 to 20:00 (4h is `04:00 08:00 12:00
//! 16:00`), [`Grid::Us24h`] from 20:00 the evening before (4h is `20:00 00:00 04:00 …`) and
//! [`Grid::Us23h`] from 21:00 (`21:00 01:00 05:00 …`). A half day's post market ends at 17:00.

use super::{
    DAY_MS, ZoneRules, bucket_start_ms as utc_bucket_start_ms, gcd, nests_in,
    next_bucket_start_ms as utc_next_bucket_start_ms,
};
use crate::market::session::{self, Exchanges, forex};
use crate::{Kline, TimeUnit, Timeframe};

/// How many times more base candles than the session holds a request asks for, see
/// [`Grid::fetch_slack`].
const EXTENDED_HOURS_SLACK: usize = 3;

/// The same for the extended hours: the consolidated tape's day also holds the exchanges' night,
/// 7 hours (21:00 to 04:00) beside the 16 that are shown.
const NIGHT_SLACK: usize = 2;

const HOUR_MS: i64 = 3_600_000;
const MINUTE_MS: i64 = 60_000;

/// When a grid of the forex trading day trades, as milliseconds from its session's open.
const PAIR_WINDOWS: &[(i64, i64)] = &[(0, DAY_MS)];
const GLOBEX_WINDOWS: &[(i64, i64)] = &[(0, 23 * HOUR_MS)];
/// 20:00 to 08:45 and 09:30 to 14:20 New York.
const GRAINS_WINDOWS: &[(i64, i64)] = &[
    (0, 12 * HOUR_MS + 45 * MINUTE_MS),
    (13 * HOUR_MS + 30 * MINUTE_MS, 18 * HOUR_MS + 20 * MINUTE_MS),
];

/// How a market's buckets are cut.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Grid {
    /// Midnight UTC: seconds, minutes and hours restart there (see the module docs of `bucket`).
    #[default]
    Utc,
    /// UTC-anchored candles for weekday-only markets without a modeled exchange session.
    WeekdayUtc,
    /// The regular US equity session, [`session`]: intraday buckets anchor at its open and end at
    /// its close, and only candles inside it exist.
    UsEquities,
    /// The Toronto exchanges' session: [`Grid::UsEquities`]'s hours, on their own days off and
    /// half days. No pre or post market.
    Toronto,
    /// `^VIX`'s day, as TradingView's full trading hours cut `CBOE:VIX` (measured 2026-12-04): one
    /// run of candles from 03:15 to 16:15 New York (13:15 on a half day) whose intraday buckets
    /// count from 03:15 and again from 09:30. Exchange holidays hold no candles.
    CboeFull,
    /// A US stock with its pre and post market: 04:00 to 20:00 New York.
    UsExtended,
    /// A US stock around the clock: a day runs from 20:00 the evening before to 20:00.
    Us24h,
    /// A US stock with the exchanges' night: a day runs from 21:00 the evening before to 20:00.
    Us23h,
    /// The forex trading day, [`forex`]: every bucket is cut on days that roll over at 17:00 New
    /// York, and only candles of the trading days that close on a weekday exist.
    Forex,
    /// A COMEX, NYMEX or CME Globex future: the forex trading day, whose session opens at 18:00
    /// New York after an hour's break.
    Globex,
    /// A CBOT grain or oilseed future: the forex trading day, whose session opens at 20:00 New
    /// York, pauses at 08:45 and 09:30 and ends at 14:20.
    Grains,
    /// Around the clock on a time zone's own calendar: its midnight cuts the day. For a market
    /// that says which zone its data is kept in.
    Zoned(&'static ZoneRules),
}

impl Grid {
    /// Whether the candles keep a session on the New York clock (Toronto's is the same one): its
    /// days open and shut, and weekends and nights hold none.
    pub fn is_us_session(self) -> bool {
        matches!(
            self,
            Self::UsEquities
                | Self::Toronto
                | Self::CboeFull
                | Self::UsExtended
                | Self::Us24h
                | Self::Us23h
        )
    }

    /// Whose days off and half days a session grid keeps.
    pub fn exchanges(self) -> Exchanges {
        match self {
            Self::Toronto => Exchanges::Toronto,
            _ => Exchanges::UnitedStates,
        }
    }

    /// Whether days, weeks and months are made of the forex trading day.
    pub fn is_forex_day(self) -> bool {
        matches!(self, Self::Forex | Self::Globex | Self::Grains)
    }

    /// How long after the 17:00 rollover a session of the forex trading day opens. Its intraday
    /// buckets count from there.
    pub(super) fn session_open_ms(self) -> i64 {
        match self {
            Self::Globex => HOUR_MS,
            Self::Grains => 3 * HOUR_MS,
            _ => 0,
        }
    }

    /// When a session of the forex trading day trades, from its open.
    pub(super) fn session_windows(self) -> &'static [(i64, i64)] {
        match self {
            Self::Globex => GLOBEX_WINDOWS,
            Self::Grains => GRAINS_WINDOWS,
            _ => PAIR_WINDOWS,
        }
    }

    /// The trading day of the session that holds `t_ms`, and when that session opened.
    fn session_at(self, t_ms: i64) -> (i64, i64) {
        let after = self.session_open_ms();
        let day = forex::trading_day(t_ms - after);
        (day, forex::day_open_ms(day) + after)
    }

    /// When the first session of the bar of a day or longer stamped `stamp_ms` opens, on a grid of
    /// the forex trading day. Such a bar is stamped at its first trading day's rollover, or at the
    /// UTC midnight of that day's date ([`Self::dated_ms`]), hours after its session opened.
    pub fn dated_open_ms(self, stamp_ms: i64) -> i64 {
        let day = first_trading_day(forex::trading_day(stamp_ms));
        forex::day_open_ms(day) + self.session_open_ms()
    }

    /// The end of a range of stamps that holds every trading day whose session opens before
    /// `end_ms`, where the days are stamped at the UTC midnight of their dates: that midnight, and
    /// so past `end_ms`, from the evening the day's session opens on.
    pub fn dated_end_ms(self, end_ms: i64) -> i64 {
        let (newest, _) = self.session_at(end_ms - 1);
        end_ms.max(newest * DAY_MS + 1)
    }

    /// On how many days of a week a market on this grid trades.
    pub fn open_days(self) -> i64 {
        match self {
            Self::Utc | Self::Zoned(_) => 7,
            _ => 5,
        }
    }

    /// How long a market on this grid trades in a week of whole sessions: five of them, or all
    /// of every day on a grid that never shuts.
    pub fn open_week_ms(self) -> i64 {
        let day = if self.is_forex_day() {
            self.session_windows()
                .iter()
                .map(|(from, to)| to - from)
                .sum()
        } else if self.is_us_session() {
            let close = match self {
                Self::CboeFull => session::CLOSE_MS + session::CBOE_LATE_MS,
                Self::UsExtended | Self::Us24h | Self::Us23h => session::NIGHT_MS,
                _ => session::CLOSE_MS,
            };
            close - self.open_offset_ms()
        } else {
            DAY_MS
        };
        self.open_days() * day
    }

    /// Whether a market of the forex trading day trades at `t_ms`: in a window of a session that
    /// closes on a weekday. The sessions of a weekend hold nothing, however long a clock change
    /// makes them. Holidays are not known here.
    pub fn trades_at(self, t_ms: i64) -> bool {
        let (day, open) = self.session_at(t_ms);
        forex::is_trading_day(day)
            && self
                .session_windows()
                .iter()
                .any(|(from, to)| (*from..*to).contains(&(t_ms - open)))
    }

    /// Where the sessions of the trading day `day` stop trading, earliest first.
    pub(crate) fn session_stops_ms(self, day: i64) -> impl DoubleEndedIterator<Item = i64> {
        let open = forex::day_open_ms(day) + self.session_open_ms();
        self.session_windows().iter().map(move |(_, to)| open + to)
    }

    /// Whether the bucket `start_ms..end_ms` of a grid of the forex trading day holds any trading.
    fn holds_trading(self, timeframe: Timeframe, start_ms: i64, end_ms: i64) -> bool {
        if !timeframe.is_intraday() {
            return has_trading_day(start_ms, end_ms);
        }
        let (day, open) = self.session_at(start_ms);
        forex::is_trading_day(day)
            && self
                .session_windows()
                .iter()
                .any(|(from, to)| start_ms - open < *to && end_ms - open > *from)
    }

    /// Where the session opens, from the New York midnight of its day.
    fn open_offset_ms(self) -> i64 {
        match self {
            Self::CboeFull => session::CBOE_OPEN_MS,
            Self::UsExtended => session::PRE_MARKET_MS,
            Self::Us24h => session::NIGHT_MS - DAY_MS,
            Self::Us23h => session::NIGHT_MS + HOUR_MS - DAY_MS,
            _ => session::OPEN_MS,
        }
    }

    /// The day of the session that holds `t_ms`: its New York day, except that a session which
    /// opens the evening before takes that evening into the next day.
    pub fn session_day(self, t_ms: i64) -> i64 {
        session::local_day(t_ms - self.open_offset_ms().min(0))
    }

    /// When the session of the New York day `day` opens.
    pub fn day_open_ms(self, day: i64) -> i64 {
        session::local_instant(day, self.open_offset_ms())
    }

    /// When it shuts.
    pub fn day_close_ms(self, day: i64) -> i64 {
        let close = self.exchanges().close_ms(day);
        match self {
            Self::CboeFull => close + session::CBOE_LATE_MS,
            // The post market lasts four hours, after a half day's close too.
            Self::UsExtended | Self::Us24h | Self::Us23h => {
                close + (session::NIGHT_MS - session::CLOSE_MS)
            }
            _ => close,
        }
    }

    /// How far into a session the buckets start over: `^VIX`'s at 09:30, six and a quarter hours
    /// after it opens.
    pub(super) fn second_anchor_ms(self) -> Option<i64> {
        (self == Self::CboeFull).then_some(session::OPEN_MS - session::CBOE_OPEN_MS)
    }

    /// Whether the session is open at `t_ms`. A holiday counts as a weekday for a stock, which
    /// has no candle to show for it, and not for `^VIX`, whose provider sends some.
    pub fn is_open(self, t_ms: i64) -> bool {
        let day = self.session_day(t_ms);
        let trades = if self == Self::CboeFull {
            session::is_trading_day(day)
        } else {
            session::is_weekday(day)
        };
        trades && (self.day_open_ms(day)..self.day_close_ms(day)).contains(&t_ms)
    }

    /// Whether the market trades at `t_ms` on a session grid: the session is open
    /// ([`Self::is_open`]) on a day its exchange is not shut for a holiday, which a candle's grid
    /// does not ask (a holiday holds no candle, so it needs no cut). What a countdown asks, since
    /// no bar forms in a shut market. A session that opens the evening before belongs to the day it
    /// leads into, so the evening before a holiday is shut too.
    pub fn is_trading(self, t_ms: i64) -> bool {
        self.is_open(t_ms) && self.exchanges().is_trading_day(self.session_day(t_ms))
    }

    /// Whether a candle that opens at `t_ms`, of a day or shorter, falls on a holiday this grid
    /// leaves out. Its date is the UTC one, for a day's candle and an intraday one alike.
    fn on_holiday(self, t_ms: i64) -> bool {
        self == Self::CboeFull && session::is_holiday(session::bar_day(t_ms))
    }

    /// Where the run of buckets that holds `t_ms` starts and ends.
    fn run(self, t_ms: i64) -> (i64, i64) {
        let day = self.session_day(t_ms);
        let (open, close) = (self.day_open_ms(day), self.day_close_ms(day));
        match self.second_anchor_ms().map(|after| open + after) {
            Some(second) if t_ms >= second => (second, close),
            Some(second) => (open, second),
            None => (open, close),
        }
    }

    /// Whether `timeframe` is cut on the session rather than the UTC day on this grid.
    fn anchors(self, timeframe: Timeframe) -> bool {
        self.is_us_session() && timeframe.is_intraday()
    }

    /// Open time of the bucket of `timeframe` that contains `t_ms`.
    ///
    /// On the session grid an intraday bucket starts at the open plus a whole number of lengths,
    /// counted from the session of the New York day that holds `t_ms`. A moment outside the
    /// session lies on that grid too (no candle does: see [`Grid::is_traded`]). On the forex grid an
    /// intraday bucket counts from its trading day's open, and a longer one starts at the open of
    /// its first trading day.
    pub fn bucket_start_ms(self, timeframe: Timeframe, t_ms: i64) -> i64 {
        if let Self::Zoned(zone) = self {
            return zone.bucket(timeframe, t_ms).0;
        }
        if self.is_forex_day() {
            return self.forex_bucket(timeframe, t_ms).0;
        }
        if !self.anchors(timeframe) {
            // `t_ms` is a moment of trading, and a day or more holds the date it counts for.
            return utc_bucket_start_ms(timeframe, self.dated_ms(t_ms));
        }
        let (anchor, _) = self.run(t_ms);
        let length = timeframe.nominal_ms();
        anchor + (t_ms - anchor).div_euclid(length) * length
    }

    /// Open time of the bucket after the one that contains `t_ms`; on the session grid the last
    /// bucket of a session ends at the close, not a length after it opens, and on the forex grid the
    /// last intraday bucket of a trading day ends at its rollover.
    pub fn next_bucket_start_ms(self, timeframe: Timeframe, t_ms: i64) -> i64 {
        if let Self::Zoned(zone) = self {
            return zone.bucket(timeframe, t_ms).1;
        }
        if self.is_forex_day() {
            return self.forex_bucket(timeframe, t_ms).1;
        }
        if !self.anchors(timeframe) {
            return utc_next_bucket_start_ms(timeframe, t_ms);
        }
        let start = self.bucket_start_ms(timeframe, t_ms);
        let (_, close) = self.run(start);
        let next = start + timeframe.nominal_ms();
        if start < close { next.min(close) } else { next }
    }

    /// Where trading in the bucket that opens at `start_ms` stops: the next bucket's open, except
    /// that a stock's day, week or month ends at the close of its last trading day (a week with
    /// Good Friday in it, on Thursday's), and a currency pair's week or month at the close of its
    /// last trading day that holds prices (Friday 17:00 for a week).
    pub fn session_end_ms(self, timeframe: Timeframe, start_ms: i64) -> i64 {
        let next = self.next_bucket_start_ms(timeframe, start_ms);
        if matches!(self, Self::Utc | Self::WeekdayUtc | Self::Zoned(_)) || timeframe.is_intraday()
        {
            return next;
        }
        let close = match self {
            Self::Forex | Self::Globex | Self::Grains => {
                let mut day = forex::trading_day(next) - 1;
                while !forex::is_trading_day(day) {
                    day -= 1;
                }
                forex::day_open_ms(day + 1)
            }
            _ => {
                let mut day = (next - 1).div_euclid(DAY_MS);
                while !self.exchanges().is_trading_day(day) {
                    day -= 1;
                }
                self.day_close_ms(day)
            }
        };
        if close > start_ms { close } else { next }
    }

    /// Where the candle after the bucket that opens at `start_ms` stops trading. On the session grid
    /// a bucket stops before the next one opens, so this is found from the next bucket that can hold
    /// a candle: past the night and the weekend. On the forex grid it is the next bucket that holds
    /// a trading day with prices, past the weekend. Holidays are not known here and count as
    /// weekdays.
    pub fn following_end_ms(self, timeframe: Timeframe, start_ms: i64) -> i64 {
        let mut next = self.next_bucket_start_ms(timeframe, start_ms);
        match self {
            Self::WeekdayUtc => {
                while !self.is_traded(timeframe, next) {
                    next = self.next_bucket_start_ms(timeframe, next);
                }
            }
            _ if self.is_us_session() && !timeframe.is_intraday() => {
                while !has_weekday(next, self.next_bucket_start_ms(timeframe, next)) {
                    next = self.next_bucket_start_ms(timeframe, next);
                }
            }
            _ if self.is_us_session() && !self.is_open(next) => {
                let mut day = self.session_day(start_ms) + 1;
                while !self.is_open(self.day_open_ms(day)) {
                    day += 1;
                }
                next = self.day_open_ms(day);
            }
            Self::Forex | Self::Globex | Self::Grains => {
                while !self.holds_trading(
                    timeframe,
                    next,
                    self.next_bucket_start_ms(timeframe, next),
                ) {
                    next = self.next_bucket_start_ms(timeframe, next);
                }
            }
            _ => {}
        }
        self.session_end_ms(timeframe, next)
    }

    /// Whether a candle of `timeframe` can open at `t_ms`: on the session grid an intraday candle
    /// opens inside a session of a weekday, never before the open or from the close on; on the forex
    /// grid any candle opens in a trading day that closes on a weekday.
    pub fn is_traded(self, timeframe: Timeframe, t_ms: i64) -> bool {
        match self {
            Self::WeekdayUtc if timeframe.is_intraday() => {
                session::is_weekday(t_ms.div_euclid(DAY_MS))
            }
            Self::WeekdayUtc => has_weekday(t_ms, self.next_bucket_start_ms(timeframe, t_ms)),
            // An intraday candle also belongs to a session: a future's has not opened at 17:00 on
            // Sunday, an hour or three after the forex week has.
            Self::Forex | Self::Globex | Self::Grains => {
                forex::is_open(t_ms)
                    && (!timeframe.is_intraday() || forex::is_trading_day(self.session_at(t_ms).0))
            }
            Self::CboeFull if timeframe.is_intraday() => self.is_open(t_ms),
            Self::CboeFull => timeframe > Timeframe::DAY_1 || !self.on_holiday(t_ms),
            _ => !self.anchors(timeframe) || self.is_open(t_ms),
        }
    }

    /// How many base candles to ask a provider for per candle that will be shown: the session grid
    /// leaves out the hours around the session, which a provider's answer holds, so the newest `n`
    /// base candles can be all pre or post market. A New York day has about 2.5 times as many half
    /// hours of trading in the extended hours as in the session (04:00 to 20:00 against 09:30 to
    /// 16:00); a request for three times as many leaves enough of the session in the answer.
    pub fn fetch_slack(self, base: Timeframe) -> usize {
        // `^VIX`'s answers hold next to nothing outside its day: no hours around it, only whole
        // holidays, which its fetch leaves out before it counts.
        match self {
            Self::UsEquities | Self::Toronto if self.anchors(base) => EXTENDED_HOURS_SLACK,
            Self::UsExtended if self.anchors(base) => NIGHT_SLACK,
            _ => 1,
        }
    }

    /// The longest length, an hour at most, that fits a whole number of times between a UTC
    /// midnight and every moment a session of this grid opens, shuts or starts its buckets over.
    /// New York is a whole number of hours from UTC, so its clock is as good.
    pub(crate) fn step_ms(self) -> i64 {
        let cut = self.cut_step_ms();
        if self.is_forex_day() {
            return self
                .session_windows()
                .iter()
                .flat_map(|(from, to)| [*from, *to])
                .fold(cut, gcd);
        }
        if !self.is_us_session() {
            return cut;
        }
        let late = match self {
            Self::CboeFull => session::CBOE_LATE_MS,
            _ => 0,
        };
        [session::CLOSE_MS, session::EARLY_CLOSE_MS]
            .iter()
            .fold(cut, |step, close| gcd(step, close + late))
    }

    /// The longest length, an hour at most, that fits a whole number of times between a UTC
    /// midnight and every moment this grid starts its intraday buckets over at. The sessions of the
    /// forex trading day open on the hour, and a pause within one starts nothing over.
    pub(crate) fn cut_step_ms(self) -> i64 {
        match self {
            Self::Zoned(zone) => zone.step_ms(),
            _ if self.is_us_session() => [
                self.open_offset_ms(),
                self.second_anchor_ms().unwrap_or_default(),
            ]
            .iter()
            .fold(HOUR_MS, |step, anchor| gcd(step, anchor.abs())),
            _ => HOUR_MS,
        }
    }

    /// Whether every bucket of `base` candles lies in the session grid of `target`: a base length
    /// that divides the open's offset into the day and the session's length, so a base bucket never
    /// straddles the open, a target bucket's start or the close. Always true on the UTC grid. On the
    /// forex grid only a base that divides the hour, and a day: the rollover is 21:00 or 22:00 UTC
    /// as New York changes its clocks, so a provider's longer bars (cut on the UTC day) straddle its
    /// buckets. A day is the one longer bar taken whole, as the trading day it is dated by
    /// ([`Grid::dated_ms`]): Yahoo's, for a future (cut on that day) and a currency pair (cut two
    /// hours from it). A provider that cuts its days on the UTC clock offers none here.
    fn aligns(self, base: Timeframe) -> bool {
        match self {
            Self::Forex | Self::Globex | Self::Grains => {
                base == Timeframe::DAY_1 || base.is_intraday() && HOUR_MS % base.nominal_ms() == 0
            }
            // Both runs of the day, and a half day's shorter second one.
            Self::CboeFull => {
                !self.anchors(base)
                    || [
                        session::CBOE_OPEN_MS,
                        session::OPEN_MS - session::CBOE_OPEN_MS,
                        session::CLOSE_MS + session::CBOE_LATE_MS - session::OPEN_MS,
                        session::EARLY_CLOSE_MS + session::CBOE_LATE_MS - session::OPEN_MS,
                    ]
                    .iter()
                    .all(|span| span % base.nominal_ms() == 0)
            }
            _ => {
                // Day 0, 1 January 1970, is a full one.
                let length = self.day_close_ms(0) - self.day_open_ms(0);
                !self.anchors(base)
                    || (self.open_offset_ms() % base.nominal_ms() == 0
                        && length % base.nominal_ms() == 0)
            }
        }
    }

    /// The coarsest of the `natives` whose buckets nest exactly in `target`'s, so `target` can be
    /// folded from it on this grid: `target` itself when it is native and aligned. None when no
    /// native does.
    ///
    /// Intraday natives must divide the day (their buckets restart at midnight like every intraday
    /// bucket on the UTC grid; one that does not has an anchoring a provider chooses, not us) and,
    /// for an intraday target, divide the target. Days nest in days of a multiple of their count,
    /// and in weeks and months as single days; weeks in weeks, months in months.
    pub fn fold_base(self, target: Timeframe, natives: &[Timeframe]) -> Option<Timeframe> {
        self.fold_base_cut(target, natives, &[])
    }

    /// [`Grid::fold_base`] for a source that cuts some of its `natives` as the session grid does
    /// (`session_cut`: counted from the session's open, the last one cut at the close), as Yahoo
    /// cuts a share's hours from 09:30, or Oanda's from 17:00 New York on the forex grid. Such a
    /// native nests wherever it divides the target, on any session grid, whatever the open's offset into the day: its buckets *are* the grid's. Natives
    /// not listed are cut on the clock, and nest only where [`Grid::aligns`] says. A source says so
    /// only for a grid it measured: the claim is that its bars are the grid's own.
    pub fn fold_base_cut(
        self,
        target: Timeframe,
        natives: &[Timeframe],
        session_cut: &[Timeframe],
    ) -> Option<Timeframe> {
        let aligned = |native: Timeframe| {
            self.aligns(native)
                || (session_cut.contains(&native)
                    && (self.anchors(native) || (self.is_forex_day() && native.is_intraday())))
        };
        if natives.contains(&target) && aligned(target) {
            return Some(target);
        }
        natives
            .iter()
            .copied()
            .filter(|native| nests_in(*native, target) && aligned(*native))
            .max()
    }

    /// Fold ascending candles into buckets of `timeframe`, leaving out the candles that open
    /// outside the session on the session grid. Each bucket opens at its start and closes a
    /// millisecond before the next; the forming last bucket is kept.
    ///
    /// `truncated` says the series starts where a request stopped rather than where the market
    /// began: its first bucket is then a fragment and is dropped, so no bar shows a range the data
    /// did not cover.
    pub fn fold(self, candles: &[Kline], timeframe: Timeframe, truncated: bool) -> Vec<Kline> {
        let traded: Vec<&Kline> = candles
            .iter()
            // The candles folded are a day long at most, whatever `timeframe` is.
            .filter(|candle| {
                self.is_traded(timeframe, candle.open_time) && !self.on_holiday(candle.open_time)
            })
            .collect();
        let mut out: Vec<Kline> = Vec::new();
        for candle in &traded {
            let bucket = self.bucket_start_ms(timeframe, candle.open_time);
            match out.last_mut() {
                Some(last) if last.open_time == bucket => last.absorb(candle),
                _ => out.push(Kline {
                    open_time: bucket,
                    close_time: self.next_bucket_start_ms(timeframe, bucket) - 1,
                    ..(*candle).clone()
                }),
            }
        }
        if truncated
            && let (Some(first), Some(bucket)) = (traded.first(), out.first())
            && first.open_time > bucket.open_time
            && out.len() > 1
        {
            out.remove(0);
        }
        out
    }

    /// The instant a bar of a day or longer that opens at `t_ms` is written as. A bar's own open,
    /// except on the forex grid, where a bar opens the evening before the day it trades on
    /// (Monday's daily candle on Sunday at 17:00 New York): midnight UTC of that day. A stock's
    /// extended grids hold only shorter bars: there it is the date a moment counts for.
    pub fn dated_ms(self, t_ms: i64) -> i64 {
        match self {
            Self::Forex | Self::Globex | Self::Grains => forex::trading_day(t_ms) * DAY_MS,
            Self::Zoned(zone) => zone.local_ms(t_ms).div_euclid(DAY_MS) * DAY_MS,
            // Their evenings are already the next date in UTC, and a 24 hour day's night counts
            // for the date it leads into.
            Self::UsExtended | Self::Us24h | Self::Us23h => self.session_day(t_ms) * DAY_MS,
            Self::Utc | Self::WeekdayUtc | Self::UsEquities | Self::Toronto | Self::CboeFull => {
                t_ms
            }
        }
    }

    /// The trading day of the bar that opens at `t_ms`, in days since the epoch: the date
    /// [`Self::dated_ms`] writes it as. The one answer to which day a bar belongs to.
    pub fn trading_day(self, t_ms: i64) -> i64 {
        self.dated_ms(t_ms).div_euclid(DAY_MS)
    }

    /// `candles` without the ones that open outside the session, on the session and forex grids,
    /// for a series that is already of `timeframe`.
    pub fn retain_traded(self, mut candles: Vec<Kline>, timeframe: Timeframe) -> Vec<Kline> {
        if self != Self::Utc {
            candles.retain(|candle| self.is_traded(timeframe, candle.open_time));
        }
        candles
    }

    /// The open of the forex bucket of `timeframe` that holds `t_ms`, and the open of the next one.
    /// Intraday buckets count from the session's open and the last one ends where the next session opens.
    /// Longer ones are cut as the UTC grid cuts days, with trading days for days (so weeks start on
    /// Monday's trading day, Sunday 17:00, and a month holds the trading days that close in it), and
    /// each opens when its first trading day does: a month that begins on a weekend opens with its
    /// Monday (TradingView, `OANDA:EURUSD`: February 2026 opens on Sunday 1 February at 17:00).
    fn forex_bucket(self, timeframe: Timeframe, t_ms: i64) -> (i64, i64) {
        if timeframe.is_intraday() {
            let (day, open) = self.session_at(t_ms);
            let length = timeframe.nominal_ms();
            let start = open + (t_ms - open).div_euclid(length) * length;
            let next = (start + length).min(forex::day_open_ms(day + 1) + self.session_open_ms());
            return (start, next);
        }
        let as_utc = forex::trading_day(t_ms) * DAY_MS;
        let mut first = utc_bucket_start_ms(timeframe, as_utc).div_euclid(DAY_MS);
        let mut after = utc_next_bucket_start_ms(timeframe, as_utc).div_euclid(DAY_MS);
        // Weeks begin on a Monday; only a month can begin on a day that holds no prices.
        if timeframe.unit() == TimeUnit::Month {
            first = first_trading_day(first);
            after = first_trading_day(after);
        }
        (forex::day_open_ms(first), forex::day_open_ms(after))
    }
}

fn first_trading_day(mut day: i64) -> i64 {
    while !forex::is_trading_day(day) {
        day += 1;
    }
    day
}

/// Whether any day of `start_ms..end_ms` (UTC days) is a weekday.
fn has_weekday(start_ms: i64, end_ms: i64) -> bool {
    (start_ms.div_euclid(DAY_MS)..end_ms.div_euclid(DAY_MS)).any(session::is_weekday)
}

/// Whether any forex trading day the bucket `start_ms..end_ms` covers holds prices.
fn has_trading_day(start_ms: i64, end_ms: i64) -> bool {
    (forex::trading_day(start_ms)..=forex::trading_day(end_ms - 1)).any(forex::is_trading_day)
}
