//! How a chart's choice of trading session is written: the names its menus give it, and the Pine
//! ticker id that carries it. TradingView's `syminfo.tickerid` on a chart of the extended hours is
//! not the plain symbol, which is how `request.security(syminfo.tickerid, …)` reads the chart's own
//! hours. Here the session is appended (`ALPACA:AAPL@extended`), in front of any chart construction
//! ([`crate::model::chart::synthetic::ticker`]); a plain ticker is the regular one.

use crate::i18n::tr_c;
use degenview_market_core::market::session::SessionMode;

/// What the chart's button says: TradingView's short names.
pub fn short(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => tr_c!("session button: regular trading hours", "RTH"),
        SessionMode::Extended => tr_c!("session button: extended trading hours", "ETH"),
        SessionMode::Hours24 => tr_c!("session button", "24h"),
        SessionMode::Hours23 => tr_c!("session button", "23h"),
    }
}

/// The name of a choice in a menu.
pub fn label(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => tr_c!("trading session", "Regular"),
        SessionMode::Extended => tr_c!("trading session", "Extended"),
        SessionMode::Hours24 => tr_c!("trading session", "24 hours"),
        SessionMode::Hours23 => tr_c!("trading session", "23 hours"),
    }
}

/// The hours a choice shows, New York time.
pub fn hours(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => "09:30–16:00",
        SessionMode::Extended => "04:00–20:00",
        SessionMode::Hours24 => "20:00–20:00",
        SessionMode::Hours23 => "21:00–20:00",
    }
}

/// TradingView's id of a session, as `syminfo.session` reads it.
pub fn id(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => "regular",
        SessionMode::Extended => "extended",
        SessionMode::Hours24 => "24h",
        SessionMode::Hours23 => "23h",
    }
}

fn suffix(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => "",
        SessionMode::Extended => "@extended",
        SessionMode::Hours24 => "@24h",
        SessionMode::Hours23 => "@23h",
    }
}

/// The symbol without a session, and the session it named.
pub fn split(ticker: &str) -> (&str, SessionMode) {
    [
        SessionMode::Extended,
        SessionMode::Hours24,
        SessionMode::Hours23,
    ]
    .into_iter()
    .find_map(|session| Some((ticker.strip_suffix(suffix(session))?, session)))
    .unwrap_or((ticker, SessionMode::Regular))
}

/// `ticker` showing `session`, in place of whichever it named.
pub fn encode(ticker: &str, session: SessionMode) -> String {
    format!("{}{}", split(ticker).0, suffix(session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_round_trips_and_a_plain_ticker_is_the_regular_one() {
        for session in [
            SessionMode::Regular,
            SessionMode::Extended,
            SessionMode::Hours24,
            SessionMode::Hours23,
        ] {
            let ticker = encode("ALPACA:AAPL", session);
            assert_eq!(split(&ticker), ("ALPACA:AAPL", session), "{ticker}");
        }
        assert_eq!(
            encode("ALPACA:AAPL@extended", SessionMode::Regular),
            "ALPACA:AAPL"
        );
    }
}
