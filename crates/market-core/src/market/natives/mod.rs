//! The candle lengths each source serves itself, and from them which timeframes it can chart.
//!
//! Every provider plans its requests from these lists (`bucket::FoldPlan`), and the symbol picker
//! asks `DataSource::serves` before offering a timeframe, so the two agree by construction. A
//! source folds the coarsest finer native candle for a timeframe it lacks and never substitutes a
//! nearby length (`Grid::fold_base` says what nests).

use super::bucket::{FoldPlan, Grid, KOLKATA_ZONE};
use super::crypto_cap;
use super::custom;
use super::grammar::biquote::Class;
use super::samples;
use super::source::DataSource;
use crate::market::feed::AlpacaPlan;
use crate::market::formula;
use crate::market::index::IndexHours;
use crate::market::metatrader;
use crate::market::option;
use crate::market::schedule::{self, OpenWeek, Schedule};
use crate::market::session::SessionMode;
use crate::{InstrumentId, TimeUnit, Timeframe};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::time::Duration;

const fn seconds(count: u16) -> Timeframe {
    native(count, TimeUnit::Second)
}

const fn minutes(count: u16) -> Timeframe {
    native(count, TimeUnit::Minute)
}

const fn hours(count: u16) -> Timeframe {
    native(count, TimeUnit::Hour)
}

const fn days(count: u16) -> Timeframe {
    native(count, TimeUnit::Day)
}

/// A native length, checked when the list is built.
const fn native(count: u16, unit: TimeUnit) -> Timeframe {
    match Timeframe::new(count, unit) {
        Ok(timeframe) => timeframe,
        Err(_) => panic!("a native timeframe is out of range"),
    }
}

/// Binance's spot kline intervals, its `1s` among them. Its `3d` is left out: Binance counts those from a day of its own
/// (not a multiple of three since 1970-01-01), so they would not match every other source's.
/// Weeks start on Monday, as here.
const BINANCE: [Timeframe; 15] = [
    seconds(1),
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(8),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// Binance's USDⓈ-M futures kline intervals: the spot ones without `1s`, which it refuses.
pub(super) const BINANCE_PERPETUAL: [Timeframe; 14] = {
    let mut natives = [Timeframe::MINUTE_1; 14];
    let mut index = 0;
    while index < natives.len() {
        natives[index] = BINANCE[index + 1];
        index += 1;
    }
    natives
};

/// OKX's candle bars, `1s` among them. Its plain `6H`, `12H`, `1D`, `1W`, `1M` and `3M` are cut at UTC+8
/// midnight, so the `utc` bars are the ones used: they are cut as everything else is. Left out:
/// `8H` (OKX has no such bar), `2D` and `3D` (counted from a day that is not a multiple of the
/// length since 1970-01-01, as Binance's `3d` is: they fold from days) and the year (it folds from
/// the quarter).
const OKX: [Timeframe; 15] = [
    seconds(1),
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
    Timeframe::MONTH_3,
];

/// Gate.io's documented candlestick intervals (it also answers `3m`, `2h`, `6h` and `12h`, which
/// its docs do not list, so they fold): 10 seconds, 1, 5, 15, 30 minutes, 1, 4 and 8 hours, `1d`, `7d` and
/// `30d`. Its days are cut at UTC midnight, its `7d` weeks start on Monday and its `30d` is the
/// calendar month, so all of them are cut where this app cuts.
const GATE: [Timeframe; 11] = [
    seconds(10),
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    hours(8),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// MEXC's kline intervals: 1, 5, 15, 30 and 60 minutes, 4 and 8 hours, `1d`, `1W` and `1M`. They
/// are cut where this app cuts, except in the oldest part of its history: the days, weeks and
/// months before about 2018-12 are cut at UTC+8 midnight, and those candles are left out.
const MEXC: [Timeframe; 10] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    hours(8),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// BingX's candle lengths, those both of its markets cut where this app cuts: 1, 3, 5, 15 and 30
/// minutes, and 1, 2, 4 and 8 hours. From six hours up its spot candles are cut at UTC+8 midnight
/// (a spot day opens at 16:00 UTC; measured 2026-12-22) while its perpetuals' are cut at UTC, so
/// those lengths, the day, the week and the month, fold from hours in both markets, and a spot day
/// is the UTC one as on every other source.
const BINGX: [Timeframe; 9] = [
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(8),
];

/// KuCoin's candle `type`s: 1, 3, 5, 15 and 30 minutes, 1, 2, 4, 6, 8 and 12 hours, `1day` and
/// `1month`, which is the calendar month. Left out: its `1week` starts on a Thursday (weeks counted
/// from 1970-01-01), so weeks fold from days.
const KUCOIN: [Timeframe; 13] = [
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(8),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::MONTH_1,
];

/// Bitget's candle lengths: `1min` to `30min`, `1h`, `4h`, and from six hours up the `utc` bars.
/// Spot has no two-hour candle, so that folds from hours on both markets.
const BITGET: [Timeframe; 12] = [
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    hours(6),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// Bybit's kline intervals: 1, 3, 5, 15, 30, 60, 120, 240, 360 and 720 minutes, `D`, `W` and `M`.
/// All of them are cut where this app cuts: days at UTC midnight, weeks on Monday and months on
/// the calendar, so the quarter and the year fold from months.
const BYBIT: [Timeframe; 13] = [
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// Bitpanda Fusion's candle intervals: 1, 5, 10, 15 and 30 minutes, 1 and 4 hours and `1d`.
const BITPANDA: [Timeframe; 8] = [
    minutes(1),
    minutes(5),
    minutes(10),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    Timeframe::DAY_1,
];

/// Robinhood's candle intervals: 1, 5 and 30 minutes, an hour and `day`. Its 10 minutes, `week`
/// and `month` are left out: they reach no further back than what they fold from.
const ROBINHOOD: [Timeframe; 5] = [
    minutes(1),
    minutes(5),
    minutes(30),
    hours(1),
    Timeframe::DAY_1,
];

/// Bitvavo's candle intervals: 1, 5, 15 and 30 minutes, 1, 2, 4, 6, 8 and 12 hours and `1d`. Left
/// out: its `1W` and `1M`, which paging with `end` returns cut off, or not at all (the week or
/// short month before the cursor), so weeks, months and years fold from days.
const BITVAVO: [Timeframe; 11] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(8),
    hours(12),
    Timeframe::DAY_1,
];

/// MetaTrader 5's periods: the minutes and hours that fill an hour and a day evenly, a day, a week
/// and a month.
const METATRADER: [Timeframe; 21] = [
    minutes(1),
    minutes(2),
    minutes(3),
    minutes(4),
    minutes(5),
    minutes(6),
    minutes(10),
    minutes(12),
    minutes(15),
    minutes(20),
    minutes(30),
    hours(1),
    hours(2),
    hours(3),
    hours(4),
    hours(6),
    hours(8),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// Deriv's `granularity` steps: 1, 2, 3, 5, 10, 15 and 30 minutes, 1, 2, 4 and 8 hours and a day,
/// all cut on the UTC clock (checked against the API, 2026-12-18); it has no week or month, which
/// fold from days.
const DERIV: [Timeframe; 12] = [
    minutes(1),
    minutes(2),
    minutes(3),
    minutes(5),
    minutes(10),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(8),
    days(1),
];

/// Bitstamp's candle steps: 1, 3, 5, 15 and 30 minutes, 1, 2, 4, 6 and 12 hours, one day and
/// three. All are cut where this app cuts, checked against the API (a three-day bar opens on a
/// multiple of three days since 1970-01-01); it has no week or month, which fold from days.
const BITSTAMP: [Timeframe; 12] = [
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(12),
    Timeframe::DAY_1,
    days(3),
];

/// Hyperliquid's candle intervals: 1, 3, 5, 15 and 30 minutes, 1, 2, 4, 8 and 12 hours, `1d` and
/// `3d`. All are cut where this app cuts, checked against the API: minutes and hours from UTC
/// midnight, days at midnight and a `3d` on a multiple of three days since 1970-01-01. Left out:
/// its `1w` opens on a Thursday (weeks counted from 1970-01-01) and its `1M` is thirty days counted
/// from 1970-01-01, not the calendar month, so weeks, months and years fold from days.
const HYPERLIQUID: [Timeframe; 12] = [
    minutes(1),
    minutes(3),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(8),
    hours(12),
    Timeframe::DAY_1,
    days(3),
];

/// Kraken's OHLC intervals in minutes: 1, 5, 15, 30, 60, 240 and 1440. Left out: its week
/// (`10080`) starts on a Thursday and its `21600` is a 15-day length counted from 1970-01-01, so
/// weeks, months and years fold from days.
const KRAKEN: [Timeframe; 7] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    Timeframe::DAY_1,
];

/// The candles Kraken's OHLC answers with: always the newest 720, whatever `since` says, so a
/// chart reaches back 12 hours of 1-minute bars, 30 days of hours and 2 years of days.
pub const KRAKEN_BARS: usize = 720;

/// Coinbase's granularities: 60, 300, 900, 3600, 21600 and 86400 seconds.
const COINBASE: [Timeframe; 6] = [
    minutes(1),
    minutes(5),
    minutes(15),
    hours(1),
    hours(6),
    Timeframe::DAY_1,
];

/// Alpaca serves any minute count to 59 and hour count to 23, but only the lengths that divide
/// the hour are used: it is not documented where its other bars start. Its `1Hour` bars are cut on
/// the clock hour (09:00 to 10:00 New York), which is not where a stock's session grid cuts
/// (09:30), so a stock's hours fold from the 30 minute bars (`Grid::UsEquities`) and the native
/// hour is never the base. Days, weeks and months are as it stamps them (at New York midnight).
const ALPACA: [Timeframe; 8] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// dxFeed builds a candle of any length asked of it (`AAPL{=3m}`): these are the ones a chart is
/// built up from.
const DXFEED: [Timeframe; 11] = [
    minutes(1),
    minutes(2),
    minutes(3),
    minutes(5),
    minutes(10),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    Timeframe::DAY_1,
];

/// Interactive Brokers' historical bars are asked in the lengths that nest in a stock's session:
/// minutes to the half hour and days. It also serves 1 hour to 8 hours, a week and a month, but
/// where those bars start (a week is dated at its end, an hour is cut by the exchange's own clock)
/// is not what a stock's session grid cuts, so they fold from half hours and days
/// (`Grid::UsEquities`), as Alpaca's do.
const IBKR_OPTION: [Timeframe; 4] = [
    Timeframe::MINUTE_1,
    Timeframe::MINUTE_5,
    Timeframe::MINUTE_15,
    Timeframe::MINUTE_30,
];
const IBKR: [Timeframe; 5] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    Timeframe::DAY_1,
];

/// Yahoo Finance's chart API (`interval=`) also serves 2m, 90m, 1h, 5d, 1wk, 1mo and 3mo. Only the
/// lengths that nest in a stock's session are native here, and the rest fold: its hours and
/// multi-minute bars fold from the 30 minute ones (so their cut is this app's, not Yahoo's), and
/// weeks, months, quarters and years from days, whose stamps (09:30 New York) are put on the trading
/// day's UTC midnight when read. The 1m bars reach back 30 days, 5m to 30m 60 days. A future's, a
/// currency pair's and a share's hours are native too ([`YAHOO_HOURLY`]).
const YAHOO: [Timeframe; 5] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    Timeframe::DAY_1,
];

/// What Yahoo has of a future on the Globex grid, of a currency pair and of a share on the regular
/// session: [`YAHOO`]'s and its `1h`, which reaches back about two years where its 30 minute
/// candles reach 59 days; and of an Indian index, whose hours it stamps from the 09:15 open.
/// Yahoo stamps a future's and a pair's hours on the whole hour, which
/// nests in the hours of both grids, and a share's from 09:30, where the session grid cuts them
/// ([`YAHOO_SESSION_CUT`]). The grains' shut at quarter hours: they stay on [`YAHOO`].
const YAHOO_HOURLY: [Timeframe; 6] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    Timeframe::DAY_1,
];

/// What of [`YAHOO_HOURLY`] a share's regular session cuts as its grid does: the hour, from the
/// open at 09:30, which is not the clock hour Alpaca's is.
const YAHOO_SESSION_CUT: [Timeframe; 1] = [hours(1)];

/// The candle lengths of a perpetual's open interest, made from samples of it: nothing under five
/// minutes, the finest either venue keeps.
const BINANCE_OPEN_INTEREST: [Timeframe; 9] = [
    Timeframe::MINUTE_5,
    Timeframe::MINUTE_15,
    Timeframe::MINUTE_30,
    Timeframe::HOUR_1,
    Timeframe::HOUR_2,
    Timeframe::HOUR_4,
    Timeframe::HOUR_6,
    Timeframe::HOUR_12,
    Timeframe::DAY_1,
];
const BYBIT_OPEN_INTEREST: [Timeframe; 6] = [
    Timeframe::MINUTE_5,
    Timeframe::MINUTE_15,
    Timeframe::MINUTE_30,
    Timeframe::HOUR_1,
    Timeframe::HOUR_4,
    Timeframe::DAY_1,
];

/// What Yahoo has of an option contract: it answers its 5 to 60 minute candles with no row at all,
/// so everything intraday folds from the minute (measured 2026-12-08).
const YAHOO_OPTION: [Timeframe; 2] = [minutes(1), Timeframe::DAY_1];

/// Vietcap's chart API native lengths. Its intraday bars are cut on the Ho Chi Minh clock, so
/// they fold on [`Grid::Zoned`] (a whole-hour offset with no clock changes to model).
const VCI: [Timeframe; 3] = [minutes(1), hours(1), Timeframe::DAY_1];

/// The Moscow Exchange's candle intervals (`interval=` 1, 10, 60, 24, 7, 31 and 4): a minute, ten
/// minutes, an hour, a day, a week (from Monday), a calendar month and a calendar quarter, all cut
/// on the Moscow clock, so they fold on [`Grid::Zoned`].
const MOEX: [Timeframe; 7] = [
    minutes(1),
    minutes(10),
    hours(1),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
    Timeframe::MONTH_3,
];

/// Oanda's granularities: S5, S10, S15, S30, M1, M2, M4, M5, M10, M15, M30, H1, H2, H4, H6, H8,
/// H12, D and W. Every request asks Oanda for its own alignment (5pm New York), the forex trading
/// day TradingView cuts these markets on, so these bars are [`Grid::Forex`]'s. Its weekly candle
/// is not one of the grid's and the monthly one is stamped on the month before, so weeks and
/// months fold from days.
const OANDA_SESSION_CUT: [Timeframe; 6] =
    [hours(2), hours(3), hours(4), hours(6), hours(8), hours(12)];

const OANDA: [Timeframe; 19] = [
    seconds(5),
    seconds(10),
    seconds(15),
    seconds(30),
    minutes(1),
    minutes(2),
    minutes(4),
    minutes(5),
    minutes(10),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(6),
    hours(8),
    hours(12),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
];

/// FOREX.com's `barhistory` intervals: minutes 1, 2, 3, 5, 10, 15 and 30, hours 1, 2, 4 and 8,
/// a day and a week. Its daily bar is taken to roll over at 17:00 New York ([`Grid::Forex`]),
/// which was not checked against an account; a month folds from days.
const FOREXCOM: [Timeframe; 13] = [
    minutes(1),
    minutes(2),
    minutes(3),
    minutes(5),
    minutes(10),
    minutes(15),
    minutes(30),
    hours(1),
    hours(2),
    hours(4),
    hours(8),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
];

/// Tiingo's forex bars are kept on disk as half hours, the one length every chart of a currency
/// pair folds from: Tiingo cuts its own hours, days and weeks on the UTC clock, and a pair's 4h,
/// days, weeks and months are cut on the forex trading day (`Grid::Forex`), which rolls over at
/// 17:00 New York.
const TIINGO: [Timeframe; 1] = [minutes(30)];

/// Twelve Data's `interval`s for a currency pair, a metal and a coin: 1, 5, 15 and 30 minutes,
/// 1 and 4 hours, `1day`, `1week` and `1month`, all cut on the UTC clock (read 2026-12-22 on
/// `EUR/USD`, `XAU/USD` and `BTC/USD`: hours on the hour, `4h` at 00, 04, 08…, days at midnight,
/// weeks from Monday, months from the 1st). Its `2h` and `45min` are left out: not measured. A
/// share's hours are cut from 09:30 (`AAPL`: `1h` at 14:30 UTC in winter, `4h` at 14:30 and 18:30),
/// which this grid folds the same from its half hours: on the session grid the clock-cut `1h` and
/// `4h` are not a base, as Alpaca's are not.
const TWELVE_DATA: [Timeframe; 9] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

/// biquote's `interval`s. Its bars are cut on the UTC clock; longer lengths fold from days, and it
/// keeps only a few hundred bars of each.
const BIQUOTE: [Timeframe; 7] = [
    minutes(1),
    minutes(5),
    minutes(15),
    minutes(30),
    hours(1),
    hours(4),
    Timeframe::DAY_1,
];

/// GeckoTerminal's OHLCV aggregates (it indexes DEXScreener's pools): minute 1, 5 and 15, hour 1,
/// 4 and 12, and the day.
const GECKOTERMINAL: [Timeframe; 7] = [
    minutes(1),
    minutes(5),
    minutes(15),
    hours(1),
    hours(4),
    hours(12),
    Timeframe::DAY_1,
];

/// The most candles one GeckoTerminal request returns.
pub const GECKOTERMINAL_PAGE: usize = 1_000;
/// How far back GeckoTerminal's free API reaches, in days.
pub const GECKOTERMINAL_HISTORY_DAYS: i64 = 180;

impl DataSource {
    /// The candle lengths the source serves itself, shortest first. Empty for a source that has no
    /// candles to ask for (CoinGecko and the crypto market caps build them from readings, the line charts are not candles).
    pub fn natives(self) -> &'static [Timeframe] {
        match self {
            Self::Binance => &BINANCE,
            Self::Coinbase => &COINBASE,
            Self::Okx => &OKX,
            Self::Kraken => &KRAKEN,
            Self::Bybit => &BYBIT,
            Self::Bitget => &BITGET,
            Self::KuCoin => &KUCOIN,
            Self::BingX => &BINGX,
            Self::Gate => &GATE,
            Self::Mexc => &MEXC,
            Self::Bitvavo => &BITVAVO,
            Self::Bitstamp => &BITSTAMP,
            Self::Bitpanda => &BITPANDA,
            Self::Robinhood => &ROBINHOOD,
            Self::Deriv => &DERIV,
            Self::Hyperliquid => &HYPERLIQUID,
            Self::Alpaca => &ALPACA,
            Self::Yahoo => &YAHOO,
            Self::Ibkr => &IBKR,
            Self::Vci => &VCI,
            Self::Moex => &MOEX,
            Self::Oanda => &OANDA,
            Self::ForexCom => &FOREXCOM,
            Self::Tiingo => &TIINGO,
            Self::TwelveData => &TWELVE_DATA,
            Self::DxFeed => &DXFEED,
            Self::Biquote => &BIQUOTE,
            Self::MetaTrader => &METATRADER,
            Self::DexScreener => &GECKOTERMINAL,
            Self::CoinGecko
            | Self::CryptoCap
            | Self::Polymarket
            | Self::Kalshi
            | Self::CoinMarketCap
            | Self::Formula
            // A user's series is cut from its own observations, whatever their length.
            | Self::Custom => &[],
        }
    }

    /// The candle lengths of the market `symbol` names where they are not its listing's
    /// ([`Self::natives`]), as shown on `grid`: an option contract has fewer, a future or currency
    /// pair on an around-the-clock grid has the hour besides, and so does a share on the regular
    /// session. `None` where the listing's are the market's.
    pub(crate) fn own_natives(self, symbol: &str, grid: Grid) -> Option<&'static [Timeframe]> {
        if self.open_interest_of(symbol).is_some() {
            return Some(match self {
                Self::Bybit => &BYBIT_OPEN_INTEREST,
                _ => &BINANCE_OPEN_INTEREST,
            });
        }
        // Interactive Brokers has no end-of-day bars for options: a day is folded from half hours.
        if self == Self::Ibkr && self.option(symbol).is_some() {
            return Some(IBKR_OPTION.as_slice());
        }
        if self != Self::Yahoo {
            return None;
        }
        // Alpaca serves a contract every length it serves a share.
        if self.option(symbol).is_some() {
            return Some(YAHOO_OPTION.as_slice());
        }
        // Yahoo's hours of an Indian index run from its 09:15 open, as the grid's do. A share's
        // there carry no volume in the opening hour (measured 2026-12-25), so they are folded from
        // half hours, which do.
        let indian_index = grid == Grid::Zoned(&KOLKATA_ZONE) && self.index(symbol).is_some();
        if self.has_session_cut_hours(symbol, grid) || indian_index {
            return Some(YAHOO_HOURLY.as_slice());
        }
        self.contract(symbol)
            .filter(|contract| matches!(contract.grid, Grid::Forex | Grid::Globex))
            .map(|_| YAHOO_HOURLY.as_slice())
    }

    /// The natives of the market `symbol` names on `grid` that the source cuts from the session's
    /// open, as the grid does ([`Grid::fold_base_cut`]).
    pub(crate) fn session_cut_natives(self, symbol: &str, grid: Grid) -> &'static [Timeframe] {
        if self == Self::Oanda && grid == Grid::Forex {
            // Counted from 17:00 New York, as the grid's own.
            &OANDA_SESSION_CUT
        } else if self.has_session_cut_hours(symbol, grid) {
            &YAHOO_SESSION_CUT
        } else {
            &[]
        }
    }

    /// Whether Yahoo's own `1h` of the market `symbol` names is cut as `grid` cuts its hours: a
    /// share or ETF on the regular session, whose hours run from 09:30 (measured 2026-12-14,
    /// `AAPL`, `SPY`, `BRK-B`, `GLDM`, `TSLA`, `PLUG`: the last, from 15:30, is a half hour, and its
    /// prices equal the half hours'). Not the extended hours: Yahoo's hour there is the clock
    /// hour before the open and after the close but the 09:30 one in between (09:00 is a half
    /// hour, 09:30 to 15:30 the session's), which no grid cuts, and its pre and post market prices
    /// are not those of the half hours. Not an index, a Toronto or European listing (not
    /// measured, or their first hour has no volume), nor a contract.
    fn has_session_cut_hours(self, symbol: &str, grid: Grid) -> bool {
        self == Self::Yahoo && grid == Grid::UsEquities && self.has_extended_hours(symbol)
    }

    /// The most candles of one length the source has at all; `None` where older ones can be paged
    /// to.
    pub fn candles_kept(self) -> Option<usize> {
        (self == Self::Kraken).then_some(KRAKEN_BARS)
    }

    /// Whether a value of zero or less is a real value here, and not a bad price: a formula can
    /// subtract one market from a bigger one, and a user's own series is whatever it measures (a
    /// net flow, a rate).
    pub fn takes_values_below_zero(self) -> bool {
        matches!(self, Self::Formula | Self::Custom)
    }

    /// Whether a move from `from` to `to` has a share to write beside it: `from` has to be above
    /// zero, and where values below zero are real, `to` as well. A spread that crossed zero moved
    /// by so much, and by no percentage of where it started.
    pub fn move_has_share(self, from: f64, to: f64) -> bool {
        from > 0.0 && (to > 0.0 || !self.takes_values_below_zero())
    }

    /// The market whose hours the market `symbol` names keeps: itself, and for a formula, which
    /// has candles only where every leg has one, the leg that is open the least of its week
    /// ([`Self::open_week`]); of those open equally long, one with a session of its own
    /// (`contract`) before one cut on UTC, else the last written. A leg whose value
    /// stands ([`Self::holds_last_value`]) takes no candle away, so its hours count only where
    /// every leg is such a one.
    pub fn hours_market(self, symbol: &str) -> (Self, Cow<'_, str>) {
        let mut legs = self.legs(symbol);
        match open_least(&legs) {
            Some(index) => {
                let leg = legs.swap_remove(index);
                (leg.source, leg.symbol.into())
            }
            None => (self, symbol.into()),
        }
    }

    /// The providers a request for the market `symbol` names goes to: its own, and for a formula
    /// one for each of its markets.
    pub fn request_sources(self, symbol: &str) -> Vec<Self> {
        let legs = self.legs(symbol);
        if legs.is_empty() {
            vec![self]
        } else {
            legs.into_iter().map(|leg| leg.source).collect()
        }
    }

    /// The user's own series the market `symbol` names is read from, as their symbols: itself, or
    /// those among a formula's legs.
    pub fn own_series(self, symbol: &str) -> Vec<String> {
        match self {
            Self::Custom => vec![symbol.to_owned()],
            _ => self
                .legs(symbol)
                .into_iter()
                .filter(|leg| leg.source == Self::Custom)
                .map(|leg| leg.symbol)
                .collect(),
        }
    }

    /// Whether what is shown of the market `symbol` names comes from the user's own data.
    pub fn reads_own_data(self, symbol: &str) -> bool {
        !self.own_series(symbol).is_empty()
    }

    /// The markets a formula is made of; none for any other market.
    pub fn legs(self, symbol: &str) -> Vec<InstrumentId> {
        if self != Self::Formula {
            return Vec::new();
        }
        // The id names every leg's provider, so who serves the US exchanges does not come into it.
        formula::parse(symbol, Self::Yahoo)
            .map(|formula| formula.legs().to_vec())
            .unwrap_or_default()
    }

    /// Where the market `symbol` names cuts its buckets. Hours belong to a market, not to its
    /// provider, so this is what everything outside this crate asks. Yahoo's currency pairs keep
    /// the forex grid, its futures the grid of their session, and `^VIX` hours of its own.
    pub fn market_grid(self, symbol: &str) -> Grid {
        if self == Self::Custom {
            return custom::find(symbol).map_or(Grid::Utc, |market| market.grid);
        }
        // One terminal, one clock for all its symbols.
        if self == Self::MetaTrader {
            return metatrader::grid();
        }
        let (held, name) = self.hours_market(symbol);
        if held != self {
            return held.market_grid(&name);
        }
        if self == Self::Yahoo
            && let Some(listing) = crate::market::yahoo_listing::find(symbol)
        {
            return listing.grid;
        }
        if let Some(contract) = self.contract(symbol) {
            return contract.grid;
        }
        // Its shares follow the New York session; its pairs and coins the UTC clock.
        if self.is_twelvedata_share(symbol) {
            return Grid::UsEquities;
        }
        // Its shares follow the New York session; the rest, indices included, the UTC clock.
        if self == Self::DxFeed {
            return match self.market_class(symbol) {
                Some(Class::Stock) => Grid::UsEquities,
                _ => Grid::Utc,
            };
        }
        match self.index(symbol).map(|index| index.hours) {
            Some(IndexHours::CboeFull) => Grid::CboeFull,
            Some(IndexHours::Nse) => Grid::Zoned(&KOLKATA_ZONE),
            Some(IndexHours::Stocks) | None => self.grid(),
        }
    }

    /// The hours of the exchange of `symbol`, where they are its own and not a session grid's.
    pub fn schedule(self, symbol: &str) -> Option<&'static Schedule> {
        let (held, name) = self.hours_market(symbol);
        if held != self {
            return held.schedule(&name);
        }
        match self {
            Self::Yahoo => match self.index(symbol).map(|index| index.hours) {
                Some(IndexHours::Nse) => Some(&schedule::NSE),
                _ => {
                    crate::market::yahoo_listing::find(symbol).and_then(|listing| listing.schedule)
                }
            },
            Self::Vci => Some(&schedule::VIETNAM),
            Self::Moex => Some(&schedule::MOEX),
            _ => None,
        }
    }

    /// How much of a week the market `symbol` names trades, shown on `grid`: its exchange's
    /// hours where it keeps its own, else the grid's.
    pub fn open_week(self, symbol: &str, grid: Grid) -> OpenWeek {
        let (held, name) = self.hours_market(symbol);
        if held != self {
            return held.open_week(&name, grid);
        }
        if let Some(schedule) = self.schedule(symbol) {
            return schedule.open_week();
        }
        if self == Self::MetaTrader
            && metatrader::find(symbol).is_some_and(|market| market.kind.shuts_at_weekends())
        {
            return OpenWeek {
                ms: Grid::WeekdayUtc.open_week_ms(),
                days: Grid::WeekdayUtc.open_days(),
            };
        }
        // A currency market quoted on the UTC grid still rests at the weekend.
        let resting = grid == Grid::Utc
            && (self.is_forex()
                || self.is_shutting_biquote_market(symbol)
                || self.is_shutting_twelvedata_market(symbol)
                || self.is_shutting_synthetic(symbol));
        let grid = if self.is_spot_metal(symbol) {
            // Whichever clock its days are cut on, it rests for an hour of each.
            Grid::Globex
        } else if resting {
            Grid::WeekdayUtc
        } else {
            grid
        };
        OpenWeek {
            ms: grid.open_week_ms(),
            days: grid.open_days(),
        }
    }

    /// How late the prices of `symbol` are published; `None` where they are current. A provider
    /// has a default and a market may say otherwise (the entry of a listed index, future or
    /// currency pair is authoritative, as for its hours). Not what [`Self::bars_are_real_time`] answers: that is whether a chart's
    /// last close can price an order, which Alpaca's daily bars cannot on a free plan. The app
    /// marks no delay for those, not knowing the plan.
    pub fn data_delay(self, symbol: &str) -> Option<Duration> {
        // A formula is as late as its latest leg.
        if self == Self::Formula {
            return self
                .legs(symbol)
                .iter()
                .filter_map(|leg| leg.source.data_delay(&leg.symbol))
                .max();
        }
        if let Some(contract) = self.contract(symbol) {
            return contract.delay;
        }
        // Interactive Brokers' options are as late as its shares: as the account subscribes.
        if self != Self::Ibkr && self.option(symbol).is_some() {
            return Some(option::DELAY);
        }
        match self.index(symbol) {
            Some(index) => index.delay,
            None => self.default_delay(),
        }
    }

    /// How far behind the clock the candles of `symbol` over `session` may arrive: the market's own
    /// delay, and for Alpaca's hours outside the regular session, which come from SIP and Blue
    /// Ocean, the quarter hour a Basic account gets them late. A paid plan has SIP in real time;
    /// Blue Ocean, the 24 hour session's night, counts as late on every plan. Whatever asks "has
    /// this bar closed?" must not call a bar finished before it has arrived.
    /// Nothing on screen marks it as [`Self::data_delay`] is marked.
    pub fn bars_delay(self, symbol: &str, session: SessionMode) -> Option<Duration> {
        if self == Self::Alpaca
            && !session.is_regular()
            && (!AlpacaPlan::current().is_paid() || session == SessionMode::Hours24)
        {
            return Some(Duration::from_secs(15 * 60));
        }
        self.data_delay(symbol)
    }

    /// The market time the data of `symbol` arriving at `now_ms` has reached: what "has this bar
    /// closed?" is asked of, since the last bar of a late market is still filling after the clock
    /// passes its close.
    pub fn market_time_ms(self, symbol: &str, session: SessionMode, now_ms: i64) -> i64 {
        self.bars_delay(symbol, session)
            .map_or(now_ms, |delay| now_ms - delay.as_millis() as i64)
    }

    /// The delay of a provider's markets unless one has its own. Every provider has to say, so a
    /// new one decides.
    const fn default_delay(self) -> Option<Duration> {
        match self {
            Self::Binance
            | Self::Coinbase
            | Self::Okx
            | Self::Kraken
            | Self::Bybit
            | Self::Bitget
            | Self::KuCoin
            | Self::BingX
            | Self::Gate
            | Self::Mexc
            | Self::Bitvavo
            | Self::Bitstamp
            | Self::Bitpanda
            | Self::Robinhood
            | Self::Hyperliquid
            | Self::CoinGecko
            | Self::DexScreener
            | Self::Alpaca
            | Self::Yahoo
            | Self::Ibkr
            | Self::Oanda
            | Self::ForexCom
            | Self::Tiingo
            | Self::TwelveData
            | Self::DxFeed
            | Self::Biquote
            | Self::MetaTrader
            | Self::Deriv
            | Self::Vci
            | Self::CryptoCap
            | Self::Polymarket
            | Self::Kalshi
            | Self::CoinMarketCap
            | Self::Formula
            | Self::Custom => None,
            // The service's data is free with a quarter hour's delay (checked 2026-12-15: a
            // price's `TIME` was 15 minutes behind its `SYSTIME`, as the newest candle was).
            Self::Moex => Some(Duration::from_secs(15 * 60)),
        }
    }

    /// Where the source's markets cut their buckets unless one has hours of its own: a stock's
    /// intraday candles follow the US session, a currency pair's the forex trading day,
    /// everything else the UTC day.
    pub(crate) const fn grid(self) -> Grid {
        match self {
            Self::Alpaca | Self::Yahoo | Self::Ibkr => Grid::UsEquities,
            Self::Vci => Grid::Zoned(&crate::market::bucket::VIETNAM_ZONE),
            Self::Moex => Grid::Zoned(&crate::market::bucket::MOSCOW_ZONE),
            Self::Oanda | Self::ForexCom | Self::Tiingo => Grid::Forex,
            _ => Grid::Utc,
        }
    }

    /// Whether `symbol` has a pre and post market beside its regular session. An index is only
    /// calculated in the session, and an option trades in it.
    pub fn has_extended_hours(self, symbol: &str) -> bool {
        // A formula keeps a leg's hours, and has no price of its own outside them.
        // Interactive Brokers' bars are asked for the regular session only, so it has no pre or
        // post market to show; Twelve Data serves the regular session only too.
        !matches!(
            self,
            Self::Formula | Self::Custom | Self::Ibkr | Self::TwelveData | Self::DxFeed
        ) && self.market_grid(symbol) == Grid::UsEquities
            && self.index(symbol).is_none()
            && self.option(symbol).is_none()
    }

    /// The hours an intraday chart of `symbol` can be switched between, TradingView's order. None
    /// where there is no choice: no stock, or a provider with the regular session alone. Yahoo
    /// has no night.
    pub fn sessions(self, symbol: &str) -> &'static [SessionMode] {
        use SessionMode::{Extended, Hours23, Hours24, Regular};
        if !self.has_extended_hours(symbol) {
            return &[];
        }
        match self {
            Self::Alpaca => &[Regular, Extended, Hours24, Hours23],
            Self::Yahoo => &[Regular, Extended],
            _ => &[],
        }
    }

    /// The hours a stock's menu lists: all of them where its provider has a choice and Alpaca
    /// can show the ones it lacks ([`Self::session_market`]).
    pub fn session_choices(self, symbol: &str) -> &'static [SessionMode] {
        use SessionMode::{Extended, Hours23, Hours24, Regular};
        let own = self.sessions(symbol);
        if own.is_empty() || (self != Self::Alpaca && alpaca_name(symbol).is_none()) {
            own
        } else {
            &[Regular, Extended, Hours24, Hours23]
        }
    }

    /// Where the candles of `symbol` over `session` come from, and the name they go by there:
    /// the chart's own provider where it has those hours, else Alpaca, the one with a night.
    pub fn session_market(self, symbol: &str, session: SessionMode) -> Option<(Self, String)> {
        if self.sessions(symbol).contains(&session) {
            Some((self, symbol.to_owned()))
        } else if self.session_choices(symbol).contains(&session) {
            Some((Self::Alpaca, alpaca_name(symbol)?))
        } else {
            None
        }
    }

    /// The hours a chart of `symbol` at `timeframe` shows when `wanted` is chosen for it: the
    /// regular session from a day up, else [`Self::session_held`].
    pub fn session_shown(
        self,
        symbol: &str,
        timeframe: Timeframe,
        wanted: SessionMode,
    ) -> SessionMode {
        if timeframe.is_intraday() {
            self.session_held(symbol, wanted)
        } else {
            SessionMode::Regular
        }
    }

    /// The most of `wanted` that `symbol`'s provider has: those hours; else, for a night asked
    /// of one that has none, its pre-market and after-hours; else the regular session.
    pub fn session_held(self, symbol: &str, wanted: SessionMode) -> SessionMode {
        let held = self.sessions(symbol);
        if held.contains(&wanted) {
            wanted
        } else if !wanted.is_regular() && held.contains(&SessionMode::Extended) {
            SessionMode::Extended
        } else {
            SessionMode::Regular
        }
    }

    /// [`Self::market_grid`] for a series that shows `session`.
    pub fn session_grid(self, symbol: &str, session: SessionMode) -> Grid {
        if !session.is_regular() && self.sessions(symbol).contains(&session) {
            session.grid()
        } else {
            self.market_grid(symbol)
        }
    }

    /// The grid the opening times of the bars of `symbol` can be counted on past the data held.
    /// None where they follow no clock known here: a line's points are as far apart as the
    /// provider spaces them, and a currency market shuts at weekends, which no grid says.
    pub fn bar_clock(self, symbol: &str) -> Option<Grid> {
        let (held, name) = self.hours_market(symbol);
        if held != self {
            return held.bar_clock(&name);
        }
        let shuts = matches!(self, Self::Oanda | Self::ForexCom)
            || self.is_shutting_biquote_market(symbol)
            || self.is_shutting_twelvedata_market(symbol)
            || self.is_shutting_synthetic(symbol);
        (!self.is_line_chart() && !shuts).then(|| self.market_grid(symbol))
    }

    /// Whether the source's bars close on the UTC clock, which a countdown to a bar's close needs.
    /// Not a source without candles of its own (CoinGecko's are cut from price samples that come
    /// minutes late, the rest draw lines), and not a stock's: its bars follow a session, which
    /// [`Self::counts_down_bars_of`] reads off the market.
    pub fn counts_down_bars(self) -> bool {
        !self.natives().is_empty()
            && (self.grid() == Grid::Utc || matches!(self, Self::Oanda | Self::ForexCom))
    }

    /// Whether the bars of the market `symbol` names close on a clock a countdown can follow: the
    /// source's ([`Self::counts_down_bars`]), a Yahoo future or currency pair, whose day is the
    /// forex trading day and whose hours are known ([`Self::trades_at`]), or a share, ETF or index
    /// on a US or Toronto session, whose hours and days off are known too. Not an option, which
    /// trades on past the close for some, nor a European or Saudi listing, a Vietnamese or Russian
    /// share, whose exchanges' hours are not kept here.
    pub fn counts_down_bars_of(self, symbol: &str) -> bool {
        let legs = self.legs(symbol);
        // A formula counts down where every leg's bars close on the UTC clock, and no leg needs
        // its provider to say it is trading, which is not asked for a formula.
        if !legs.is_empty() {
            return legs.iter().all(|leg| {
                leg.source.counts_down_bars()
                    && !leg.source.counts_down_only_while_said_open()
                    && !leg.source.is_shutting_synthetic(&leg.symbol)
            });
        }
        // A Twelve Data share follows its exchange's session, which `keeps_session` reads.
        (self.counts_down_bars()
            && !self.is_shutting_synthetic(symbol)
            && !self.is_twelvedata_share(symbol))
            || self.trading_day_contract(symbol).is_some()
            || self.keeps_session(symbol)
            || self.counted_schedule(symbol).is_some()
    }

    /// The hours a countdown follows on an exchange of its own clock: India's National Stock
    /// Exchange. Its holidays are not kept, so such a market also waits for a candle of the day
    /// ([`Self::counts_down_from_todays_candle`]).
    fn counted_schedule(self, symbol: &str) -> Option<&'static Schedule> {
        self.schedule(symbol)
            .filter(|hours| **hours == schedule::NSE)
    }

    /// Whether a countdown to a bar of a day or shorter needs a candle of the current trading
    /// day: the provider sends none on a holiday, which nothing else here tells.
    pub fn counts_down_from_todays_candle(self, symbol: &str) -> bool {
        self.counted_schedule(symbol).is_some()
    }

    /// Whether `symbol` is a share or fund of Twelve Data, whose other markets are cut on the UTC
    /// clock.
    fn is_twelvedata_share(self, symbol: &str) -> bool {
        self == Self::TwelveData && self.market_class(symbol) == Some(Class::Stock)
    }

    /// Whether the market `symbol` names has candles of its own on a session of the New York clock
    /// (its exchange's days off and half days are known), as a share does.
    fn keeps_session(self, symbol: &str) -> bool {
        !self.natives().is_empty()
            && self.option(symbol).is_none()
            && self.market_grid(symbol).is_us_session()
    }

    /// Whether the market `symbol` names trades at `t_ms` while its chart shows `session`, where
    /// its hours are known: a Yahoo future or currency pair's, and a stock's, whose session is the
    /// chart's (a holiday and the nights and weekends around a session are shut). Any other
    /// market is taken to, as a source's candles say.
    pub fn trades_at(self, symbol: &str, session: SessionMode, t_ms: i64) -> bool {
        if let Some(contract) = self.trading_day_contract(symbol) {
            return contract.trades_at(t_ms);
        }
        if let Some(hours) = self.counted_schedule(symbol) {
            return hours.is_open(t_ms);
        }
        let grid = self.session_grid(symbol, session);
        !grid.is_us_session() || grid.is_trading(t_ms)
    }

    /// Where trading stops in the bar of `timeframe` that the market `symbol` names opens at
    /// `opened_ms`, when its chart shows `session`, and is followed by the one that opens at
    /// `next_ms`: where the market shuts, when it does within the bar (a future's week ends on
    /// Friday and a grain's hour at 14:20, a stock's day at the close and its week at the close
    /// of its last trading day), else `next_ms`.
    pub fn bar_end_ms(
        self,
        symbol: &str,
        timeframe: Timeframe,
        session: SessionMode,
        opened_ms: i64,
        next_ms: i64,
    ) -> i64 {
        if let Some(contract) = self.trading_day_contract(symbol) {
            return contract.bar_end_ms(opened_ms, next_ms);
        }
        if let Some(hours) = self.counted_schedule(symbol) {
            return hours
                .last_close_ms(opened_ms, next_ms)
                .map_or(next_ms, |close| close.min(next_ms));
        }
        let grid = self.session_grid(symbol, session);
        if grid.is_us_session() {
            grid.session_end_ms(timeframe, opened_ms)
        } else {
            next_ms
        }
    }

    /// Whether a countdown needs the provider to answer that the market is trading: biquote,
    /// dxFeed and a broker's terminal publish no hours, and shut markets at times neither the clock nor
    /// their candles tell (a bar's bucket outlasts the shut).
    pub fn counts_down_only_while_said_open(self) -> bool {
        matches!(
            self,
            Self::Biquote | Self::MetaTrader | Self::DxFeed | Self::ForexCom
        )
    }

    /// How `timeframe` is made from the source's own candles; `None` for a source that has none
    /// or whose candles no fold of reaches it.
    pub fn plan(self, timeframe: Timeframe) -> Option<FoldPlan> {
        FoldPlan::in_grid_cut(
            self.grid(),
            timeframe,
            self.natives(),
            self.session_cut_natives("", self.grid()),
        )
    }

    /// Whether the source can chart `timeframe`: its candles fold to it, CoinGecko's price
    /// samples are fine enough, or the source draws a line that follows any timeframe.
    pub fn serves(self, timeframe: Timeframe) -> bool {
        match self {
            Self::Binance
            | Self::Coinbase
            | Self::Okx
            | Self::Kraken
            | Self::Bybit
            | Self::Bitget
            | Self::KuCoin
            | Self::BingX
            | Self::Gate
            | Self::Mexc
            | Self::Bitvavo
            | Self::Bitstamp
            | Self::Bitpanda
            | Self::Robinhood
            | Self::Hyperliquid
            | Self::Alpaca
            | Self::Yahoo
            | Self::Ibkr
            | Self::Vci
            | Self::Moex
            | Self::Oanda
            | Self::ForexCom
            | Self::Tiingo
            | Self::TwelveData
            | Self::DxFeed
            | Self::Biquote
            | Self::MetaTrader
            | Self::Deriv
            | Self::DexScreener => self.plan(timeframe).is_some(),
            Self::CoinGecko => samples::chart_days(timeframe, 1).is_some(),
            // Its readings are five minutes apart, or coarser where a longer candle is built.
            Self::CryptoCap => samples::divides(timeframe, crypto_cap::FINEST_SPACING_MS),
            // Their lines are drawn from points a minute or more apart.
            Self::Polymarket | Self::Kalshi => !timeframe.is_subminute(),
            // Which lengths one series has is its venue's say.
            Self::CoinMarketCap | Self::Custom => true,
            // Its legs' say: each is asked for what its bars need (`formula::Plan`), and one that
            // has no candles of that length answers so.
            Self::Formula => true,
        }
    }

    /// Whether the source's history goes on past one page of its base candles at `timeframe`.
    /// GeckoTerminal's free API (DexScreener's candles) reaches back only 180 days: a page of its
    /// base candles that already spans that has no older one. Whether the source serves older
    /// pages at all is its venue's say (`service::pages_back`).
    pub fn history_outlasts_a_page(self, timeframe: Timeframe) -> bool {
        match self {
            Self::DexScreener => self.plan(timeframe).is_some_and(|plan| {
                let page_days = plan.base().nominal_ms() * GECKOTERMINAL_PAGE as i64 / 86_400_000;
                page_days < GECKOTERMINAL_HISTORY_DAYS
            }),
            // It keeps fewer bars of every length than one request brings.
            Self::Biquote => false,
            _ => true,
        }
    }
}

/// Which of the markets `legs` of a formula gives it its hours ([`DataSource::hours_market`]).
pub(crate) fn open_least(legs: &[InstrumentId]) -> Option<usize> {
    let stands = |leg: &InstrumentId| leg.source.holds_last_value(&leg.symbol);
    let all_stand = legs.iter().all(stands);
    legs.iter()
        .enumerate()
        .filter(|(_, leg)| all_stand || !stands(leg))
        .max_by_key(|(_, leg)| {
            let grid = leg.source.market_grid(&leg.symbol);
            (
                Reverse(leg.source.open_week(&leg.symbol, grid).ms),
                leg.source.contract(&leg.symbol).is_some(),
            )
        })
        .map(|(index, _)| index)
}

/// What Alpaca calls a stock Yahoo calls `symbol`. A share class is `BRK-B` there and `BRK.B`
/// here; preferred shares and warrants (`BAC-PL`, `-WT`) are spelled by other rules, so none.
fn alpaca_name(symbol: &str) -> Option<String> {
    match symbol.split_once('-') {
        None => Some(symbol.to_owned()),
        Some((root, class)) if class.len() == 1 => Some(format!("{root}.{class}")),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests;
