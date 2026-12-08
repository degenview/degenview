//! US equity option contracts, named as the OCC, Yahoo and Alpaca name them: `AAPL261218C00200000` is the
//! root `AAPL`, the expiry 2026-12-18, a call, and a strike of 200.000. Everything the app needs to
//! know about one (its name, expiry, strike, that it is no share) comes from the symbol alone.

use crate::calendar::{civil_from_days, days_from_civil};
use std::time::Duration;

/// How many shares one standard contract is on: what a premium is multiplied by to give its value.
pub const MULTIPLIER: f64 = 100.0;
/// The decimal places a premium is quoted in.
pub const DECIMALS: u8 = 2;
/// How late the prices are taken to be. Options quotes outside a paid feed are published delayed:
/// Alpaca's free indicative feed says 15 minutes for its trades; not measured against Yahoo.
pub const DELAY: Duration = Duration::from_secs(15 * 60);

/// The longest root the symbology holds.
const ROOT: usize = 6;
/// Everything after the root: `261218`, `C`, `00200000`.
const TAIL: usize = 15;

/// What a contract is the right to do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Right {
    Call,
    Put,
}

impl Right {
    /// The word in a contract's name. Market data, so never translated.
    pub const fn word(self) -> &'static str {
        match self {
            Self::Call => "Call",
            Self::Put => "Put",
        }
    }
}

/// One contract, read out of its symbol.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OptionContract {
    /// What the contract is on, as the symbol writes it: a share class has no separator (`BRKB`).
    pub root: String,
    /// The expiry date, as days since 1970-01-01.
    pub expiry_day: i64,
    pub right: Right,
    strike_thousandths: u64,
}

impl OptionContract {
    pub fn strike(&self) -> f64 {
        self.strike_thousandths as f64 / 1_000.0
    }

    /// `AAPL Dec 18 2026 200 Call`, in English as every market's name is.
    pub fn name(&self) -> String {
        format!(
            "{} {} {} {}",
            self.root,
            self.expiry_text(),
            strike_text(self.strike()),
            self.right.word()
        )
    }

    /// `AAPL 200C`: the contract where there is only room for its stock, strike and right.
    pub fn short_name(&self) -> String {
        format!(
            "{} {}{}",
            self.root,
            strike_text(self.strike()),
            &self.right.word()[..1]
        )
    }

    /// `Dec 18 2026`.
    pub fn expiry_text(&self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let (year, month, day) = civil_from_days(self.expiry_day);
        format!("{} {day} {year}", MONTHS[(month - 1) as usize])
    }
}

/// A strike without the zeros that say nothing: `200`, `202.5`, `0.375`.
pub fn strike_text(strike: f64) -> String {
    let text = format!("{strike:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The contract `symbol` names, in any case; `None` for anything else.
pub fn parse(symbol: &str) -> Option<OptionContract> {
    let symbol = symbol.trim();
    if !symbol.is_ascii() || symbol.len() <= TAIL || symbol.len() > ROOT + TAIL {
        return None;
    }
    let (root, tail) = symbol.split_at(symbol.len() - TAIL);
    if !root.starts_with(|c: char| c.is_ascii_alphabetic())
        || !root.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let digits = |text: &str| -> Option<i64> {
        text.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| text.parse().ok())
            .flatten()
    };
    let year = 2_000 + digits(&tail[..2])?;
    let month = digits(&tail[2..4])?;
    let day = digits(&tail[4..6])?;
    let right = match &tail[6..7] {
        "C" | "c" => Right::Call,
        "P" | "p" => Right::Put,
        _ => return None,
    };
    let strike = digits(&tail[7..])?;
    let expiry_day = days_from_civil(year, month, day);
    // A date that does not exist (a 30 February) comes back as another one.
    if civil_from_days(expiry_day) != (year, month, day) || strike == 0 {
        return None;
    }
    Some(OptionContract {
        root: root.to_ascii_uppercase(),
        expiry_day,
        right,
        strike_thousandths: strike as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contract_is_read_out_of_its_symbol() {
        let call = parse("AAPL261218C00200000").expect("a call");
        assert_eq!(call.root, "AAPL");
        assert_eq!(civil_from_days(call.expiry_day), (2026, 12, 18));
        assert_eq!(call.right, Right::Call);
        assert_eq!(call.strike(), 200.0);
        assert_eq!(call.name(), "AAPL Dec 18 2026 200 Call");
        let put = parse("spy270115p00452500").expect("a put");
        assert_eq!(put.name(), "SPY Jan 15 2027 452.5 Put");
        assert_eq!(put.short_name(), "SPY 452.5P");
        assert_eq!(put.expiry_text(), "Jan 15 2027");
        // A root of one letter and an adjusted one with a digit.
        assert_eq!(parse("F261218C00012000").expect("Ford").root, "F");
        assert_eq!(
            parse("AAPL1261218C00012000").expect("adjusted").root,
            "AAPL1"
        );
    }

    #[test]
    fn nothing_else_is_a_contract() {
        for symbol in [
            "",
            "AAPL",
            "BRK-B",
            "^GSPC",
            "EURUSD=X",
            "261218C00200000",
            "TOOLONGX261218C00200000",
            "AAPL261318C00200000",
            "AAPL260230C00200000",
            "AAPL261218X00200000",
            "AAPL261218C00000000",
            "AAPL261218C0020000A",
            "ÄPPL261218C00200000",
        ] {
            assert_eq!(parse(symbol), None, "{symbol}");
        }
    }

    #[test]
    fn a_strike_drops_the_zeros_that_say_nothing() {
        assert_eq!(strike_text(200.0), "200");
        assert_eq!(strike_text(0.5), "0.5");
        assert_eq!(strike_text(12.375), "12.375");
    }
}
