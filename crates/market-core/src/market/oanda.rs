//! Oanda's two environments and the login that belongs to one.

use serde::{Deserialize, Serialize};

/// Which of Oanda's two systems an account and its access token belong to. Each has its own API
/// host, and a token works only in the environment it was generated in.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OandaEnvironment {
    /// fxTrade: funded accounts.
    #[default]
    Live,
    /// fxTrade Practice: free demo accounts.
    Practice,
}

impl OandaEnvironment {
    pub const ALL: [Self; 2] = [Self::Live, Self::Practice];

    /// The environment written as `live` or `practice`, in any case.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Self::Live),
            "practice" => Some(Self::Practice),
            _ => None,
        }
    }
}

/// A market Oanda quotes without listing it among an account's tradeable instruments.
#[derive(Clone, Copy, Debug)]
pub struct QuotedMarket {
    /// Oanda's id, as `BASE_QUOTE`: `XAU_USD`, `SPX500_USD`.
    pub name: &'static str,
    /// How Oanda writes it for people: `Gold`, `S&P 500`.
    pub display_name: &'static str,
}

const fn quoted(name: &'static str, display_name: &'static str) -> QuotedMarket {
    QuotedMarket { name, display_name }
}

/// The metals, index, commodity and crypto markets `/v3/instruments/{instrument}/candles` answers
/// for without an account, while `/v3/accounts/{id}/instruments` names them only where the
/// account's regulatory division trades them: a forex-only account's search would find no gold.
///
/// Hand-listed: Oanda renames a CFD now and then, and a name it no longer knows answers 400.
/// `docs/agent-guides/market-data.md` says how to check the list against a live account.
pub const QUOTED_MARKETS: [QuotedMarket; 20] = [
    quoted("XAU_USD", "Gold"),
    quoted("XAG_USD", "Silver"),
    quoted("SPX500_USD", "S&P 500"),
    quoted("NAS100_USD", "Nasdaq 100"),
    quoted("US30_USD", "Wall Street 30"),
    quoted("DE30_EUR", "Germany 30"),
    quoted("UK100_GBP", "UK 100"),
    quoted("JP225_USD", "Japan 225"),
    quoted("EU50_EUR", "Europe 50"),
    quoted("FR40_EUR", "France 40"),
    quoted("HK33_HKD", "Hong Kong 33"),
    quoted("AU200_AUD", "Australia 200"),
    quoted("WTICO_USD", "WTI Crude Oil"),
    quoted("BCO_USD", "Brent Crude Oil"),
    quoted("NATGAS_USD", "Natural Gas"),
    quoted("COPPER_USD", "Copper"),
    quoted("BTC_USD", "Bitcoin"),
    quoted("ETH_USD", "Ethereum"),
    quoted("LTC_USD", "Litecoin"),
    quoted("BCH_USD", "Bitcoin Cash"),
];

/// The Oanda account id, personal access token and the environment they belong to, as one login.
/// How it is stored is the keychain's business (`service::keychain::api_keys`); its `Debug` leaves
/// the token out, so a login in a log or a failed assertion does not leak it.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct OandaCredentials {
    pub account_id: String,
    pub access_token: String,
    pub environment: OandaEnvironment,
}

impl OandaCredentials {
    /// The login without the whitespace a pasted id or token may carry.
    pub fn trimmed(&self) -> Self {
        Self {
            account_id: self.account_id.trim().to_owned(),
            access_token: self.access_token.trim().to_owned(),
            environment: self.environment,
        }
    }
}

impl std::fmt::Debug for OandaCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OandaCredentials")
            .field("account_id", &self.account_id)
            .field("access_token", &"<redacted>")
            .field("environment", &self.environment)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_is_written_live_or_practice() {
        assert_eq!(
            OandaEnvironment::parse(" Practice "),
            Some(OandaEnvironment::Practice)
        );
        assert_eq!(
            OandaEnvironment::parse("LIVE"),
            Some(OandaEnvironment::Live)
        );
        assert_eq!(OandaEnvironment::parse("demo"), None);
        assert_eq!(OandaEnvironment::parse(""), None);
    }

    #[test]
    fn a_login_is_trimmed_in_its_id_and_token_and_keeps_its_environment() {
        let pasted = OandaCredentials {
            account_id: " 101-001-1 \n".to_owned(),
            access_token: "\ttoken ".to_owned(),
            environment: OandaEnvironment::Practice,
        };
        assert_eq!(
            pasted.trimmed(),
            OandaCredentials {
                account_id: "101-001-1".to_owned(),
                access_token: "token".to_owned(),
                environment: OandaEnvironment::Practice,
            }
        );
    }

    #[test]
    fn every_quoted_market_is_one_oanda_id_written_once() {
        for (index, market) in QUOTED_MARKETS.iter().enumerate() {
            let (base, quote) = market.name.split_once('_').expect(market.name);
            assert!(!base.is_empty() && !quote.is_empty(), "{}", market.name);
            assert_eq!(market.name.to_uppercase(), market.name);
            assert!(!market.display_name.is_empty(), "{}", market.name);
            assert!(
                !QUOTED_MARKETS[..index]
                    .iter()
                    .any(|earlier| earlier.name == market.name),
                "{} twice",
                market.name
            );
        }
    }

    #[test]
    fn a_login_printed_for_debugging_does_not_hold_its_token() {
        let login = OandaCredentials {
            account_id: "101-001-1".to_owned(),
            access_token: "s3cr3t-token".to_owned(),
            environment: OandaEnvironment::Live,
        };
        let printed = format!("{login:?} {login:#?}");
        assert!(!printed.contains("s3cr3t-token"), "{printed}");
        assert!(printed.contains("101-001-1"), "the account is no secret");
    }
}
