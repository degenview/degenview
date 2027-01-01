//! What a venue says about one market's price, before the app turns it into a watchlist row.

use crate::market::session;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VolumeKind {
    QuoteCurrency,
    Shares,
    /// Futures or option contracts.
    Contracts,
    Base,
}

/// When outside a stock's regular session an extended-hours price was traded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtendedSession {
    /// Before the open.
    Pre,
    /// From the close to 20:00 New York.
    Post,
    /// The night between two days: after 20:00 New York and before 04:00, Sunday evening to Friday
    /// morning.
    Overnight,
}

/// A trade that can be shown on a chart before the closing prices needed
/// to calculate watchlist changes have arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedTrade {
    pub session: ExtendedSession,
    pub price: f64,
    pub regular_close_ms: i64,
}

impl ExtendedTrade {
    /// A timestamped pre-market, post-market or overnight trade, valid until the next open.
    pub fn outside_regular(price: f64, at: i64, now: i64) -> Option<Self> {
        if at > now {
            return None;
        }
        let session = session::extended_session(at)?;
        // A night belongs to the trading date it leads into, including
        // Sunday evening and the hours on either side of midnight.
        let mut day = session::trade_date(at);
        match session {
            // The trade calendar admits the final print at 20:00 and late
            // Friday reports. A half day has its own earlier post-market end.
            ExtendedSession::Post
                if session::is_early_close(day)
                    && at > session::SessionMode::Extended.grid().day_close_ms(day) =>
            {
                return None;
            }
            ExtendedSession::Post => {}
            ExtendedSession::Pre | ExtendedSession::Overnight => {
                day -= 1;
                while !session::is_trading_day(day) {
                    day -= 1;
                }
            }
        }
        let regular_close_ms = session::close_ms(day);
        let trade = Self {
            session,
            price,
            regular_close_ms,
        };
        trade.holds_at(now).then_some(trade)
    }

    pub fn holds_at(self, now_ms: i64) -> bool {
        now_ms < session::next_open_ms(self.regular_close_ms)
    }
}

impl From<ExtendedQuote> for ExtendedTrade {
    fn from(quote: ExtendedQuote) -> Self {
        Self {
            session: quote.session,
            price: quote.price,
            regular_close_ms: quote.regular_close_ms,
        }
    }
}

/// A stock's latest price outside its regular session, beside the session it moved from. Only
/// there while that session is shut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedQuote {
    pub session: ExtendedSession,
    pub price: f64,
    pub timestamp_ms: i64,
    /// The close of the newest regular session before `price`.
    pub regular_close: f64,
    /// The close of the session before that one: what the regular session's change is from.
    pub previous_close: Option<f64>,
    /// When that regular session closed.
    pub regular_close_ms: i64,
}

impl ExtendedQuote {
    /// Whether the price is still of the break it was traded in at `now_ms`: no regular session
    /// has opened since the close it moves from. A price kept across one is yesterday's.
    pub fn holds_at(&self, now_ms: i64) -> bool {
        ExtendedTrade::from(*self).holds_at(now_ms)
    }

    /// The move from the regular close, as a price and in percent.
    pub fn change(&self) -> (f64, f64) {
        let change = self.price - self.regular_close;
        (change, change / self.regular_close * 100.0)
    }
}

/// The newest of one of the user's series that a price was made from: what tells a value just
/// published from one imported or corrected later.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct OwnReading {
    /// The series' symbol, `CODE` or `CODE.FIELD`.
    pub series: String,
    /// When its newest value was published, or its forming candle last arrived.
    pub known_ms: i64,
    pub value: f64,
}

/// A provider's answer for one market, before it becomes a row value. Mirrors the
/// Swift `SourceQuote`: only what the quote endpoints really return.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceQuote {
    pub price: f64,
    pub previous_day_price: Option<f64>,
    pub volume_24h: Option<f64>,
    pub volume_kind: Option<VolumeKind>,
    pub timestamp_ms: Option<i64>,
    /// `timestamp_ms` is when the source answered, not when `price` was traded, which may be long
    /// before (Bitstamp's ticker). The price is shown, and no price alert judges it by that time.
    pub trade_time_unknown: bool,
    /// Delay reported for this subscription, where it varies by entitlement.
    pub feed_delay: Option<std::time::Duration>,
    /// The price outside the regular session, from a source whose markets have one.
    pub extended: Option<ExtendedQuote>,
    /// The source says the market is shut, so the price is its last one. False where a source
    /// says nothing: its sessions are then known by [`crate::DataSource::market_grid`].
    pub market_closed: bool,
    /// For a formula made with the user's own series: the newest of each. Empty everywhere else.
    pub own: Vec<OwnReading>,
}
