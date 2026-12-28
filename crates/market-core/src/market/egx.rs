//! The Egyptian Exchange (EGX) listings and their search.
//!
//! Yahoo Finance serves the older EGX tickers as `TICKER.CA` with daily history, and the newer
//! ones only by ISIN (`EGS…CA`), whose chart answers intraday bars and one current-day daily bar
//! (measured 2026-12-27). A listed company therefore carries both: the exchange's ticker (`TAQA`)
//! that a search types, and the symbol Yahoo charts (`EGS490S1C014.CA`). See `NOTICE.md` in
//! `crates/market/src/yahoo/` for the source and attribution.

use crate::DataSource;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EgxEquity {
    /// The symbol Yahoo Finance charts it under: `COMI.CA` or an ISIN such as `EGS490S1C014.CA`.
    pub symbol: &'static str,
    /// The ticker the Egyptian Exchange lists it under: `COMI`, `TAQA`.
    pub ticker: &'static str,
    pub name: &'static str,
    pub sector: &'static str,
    /// The ISIN the exchange lists it under, which Yahoo's newer Cairo symbols are built from.
    pub isin: &'static str,
}

#[path = "egx_listings.rs"]
mod egx_listings;

pub use egx_listings::EQUITIES;

/// The EGX listing Yahoo calls `written`: its chart symbol, its exchange ticker or that ticker with
/// the `.CA` suffix. In any case. `None` for another source or a ticker not listed.
pub fn equity_for_listing(source: DataSource, written: &str) -> Option<&'static EgxEquity> {
    if source != DataSource::Yahoo {
        return None;
    }
    let written = written.trim();
    let bare = written
        .get(..written.len().saturating_sub(3))
        .filter(|_| written.len() > 3 && written.is_char_boundary(written.len() - 3))
        .filter(|_| written[written.len() - 3..].eq_ignore_ascii_case(".CA"))
        .unwrap_or(written);
    EQUITIES.iter().find(|equity| {
        equity.symbol.eq_ignore_ascii_case(written)
            || equity.ticker.eq_ignore_ascii_case(bare)
    })
}

/// The EGX equities a search for `query` finds, by ticker, name or ISIN, in catalog order.
pub fn equities_matching(query: &str) -> impl Iterator<Item = &'static EgxEquity> + '_ {
    let raw = query.trim();
    let normalized = normalize(raw);
    let without_suffix = raw
        .get(..raw.len().saturating_sub(3))
        .filter(|_| raw.len() > 3 && raw.is_char_boundary(raw.len() - 3))
        .filter(|_| raw[raw.len() - 3..].eq_ignore_ascii_case(".CA"))
        .map(normalize)
        .unwrap_or_default();
    EQUITIES.iter().filter(move |equity| {
        let matches = |field: &str| {
            let field = normalize(field);
            (!normalized.is_empty() && field.contains(&normalized))
                || (!without_suffix.is_empty() && field.contains(&without_suffix))
        };
        matches(equity.ticker) || matches(equity.symbol) || matches(equity.name) || matches(equity.isin)
    })
}

/// Whether Yahoo's symbol `symbol` is an EGX ISIN listing (`EGS…CA`): its chart has intraday
/// history and only a current-day daily bar, so its longer candles fold from the hourly bars
/// (`DataSource::own_natives`). An older EGX ticker that merely starts with `EGS` (`EGSA.CA`) is
/// not one, and keeps Yahoo's daily bars.
pub fn folds_days_from_hours(symbol: &str) -> bool {
    let Some((ticker, suffix)) = symbol.rsplit_once('.') else {
        return false;
    };
    suffix.eq_ignore_ascii_case("CA")
        && (12..=20).contains(&ticker.len())
        && ticker
            .get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case("EGS"))
}

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_the_whole_active_egx_list_and_matches_ticker_and_name() {
        assert_eq!(EQUITIES.len(), 277);
        let mut tickers: Vec<_> = EQUITIES.iter().map(|equity| equity.ticker).collect();
        tickers.sort_unstable();
        let found = tickers.len();
        tickers.dedup();
        assert_eq!(tickers.len(), found, "a ticker is listed twice");
        let mut symbols: Vec<_> = EQUITIES.iter().map(|equity| equity.symbol).collect();
        symbols.sort_unstable();
        let found = symbols.len();
        symbols.dedup();
        assert_eq!(symbols.len(), found, "a symbol is listed twice");
        let mut isins: Vec<_> = EQUITIES.iter().map(|equity| equity.isin).collect();
        isins.sort_unstable();
        let found = isins.len();
        isins.dedup();
        assert_eq!(isins.len(), found, "an ISIN is listed twice");
        assert_eq!(
            equity_for_listing(DataSource::Yahoo, "abuk.ca").map(|equity| equity.name),
            Some("Abu Qir Fertilizers & Chemical Industries Company (S.A.E)")
        );
        assert_eq!(equity_for_listing(DataSource::Alpaca, "ABUK.CA"), None);
        // A stock Yahoo charts only by ISIN is still found by its exchange ticker and name.
        let taqa = equity_for_listing(DataSource::Yahoo, "TAQA").expect("TAQA");
        assert_eq!(taqa.symbol, "EGS490S1C014.CA");
        assert_eq!(taqa.name, "TAQA Arabia");
        assert_eq!(
            equity_for_listing(DataSource::Yahoo, "TAQA.CA").map(|equity| equity.symbol),
            Some("EGS490S1C014.CA")
        );
        assert!(equities_matching("TAQA").any(|equity| equity.ticker == "TAQA"));
        // A ticker search also finds a company whose name holds those letters (Moltaqa, Ataqa).
        assert!(equities_matching("TAQA").any(|equity| equity.ticker == "AMIA"));
        assert_eq!(
            equities_matching("mnt-halan")
                .map(|equity| equity.symbol)
                .collect::<Vec<_>>(),
            ["EGS59231C018.CA"]
        );
        assert_eq!(
            equities_matching("Banque du Caire")
                .map(|equity| equity.ticker)
                .collect::<Vec<_>>(),
            ["BQDC"]
        );
        assert_eq!(
            equities_matching("SODIC")
                .map(|equity| equity.ticker)
                .collect::<Vec<_>>(),
            ["OCDI"]
        );
        assert_eq!(
            equities_matching("EGS490S1C014")
                .map(|equity| equity.ticker)
                .collect::<Vec<_>>(),
            ["TAQA"]
        );
        // Edita: found by its company name; Yahoo now charts it by ISIN, not its old EFID.CA.
        let edita = equities_matching("edita").collect::<Vec<_>>();
        assert!(edita
            .iter()
            .any(|equity| equity.ticker == "EFID" && equity.symbol == "EGS305I1C011.CA"));
    }

    #[test]
    fn the_catalog_holds_only_active_listings_with_their_exchange_identity() {
        for equity in &EQUITIES {
            assert!(equity.symbol.ends_with(".CA"), "{}", equity.symbol);
            assert!(!equity.ticker.trim().is_empty(), "{}", equity.symbol);
            assert!(!equity.name.trim().is_empty(), "{}", equity.symbol);
            assert!(equity.isin.starts_with("EGS"), "{}", equity.ticker);
            assert!(
                !equity.name.to_ascii_lowercase().contains("delisted"),
                "{} is delisted",
                equity.ticker
            );
            // The exchange's own ticker, not an `EGS…` instrument code or an old ISIN-shaped name.
            assert!(
                !(equity.ticker.starts_with("EGS") && equity.ticker.len() >= 12),
                "{}",
                equity.ticker
            );
        }
        // The older tickers Yahoo charts with days stay `TICKER.CA`, eg. the satellite company
        // whose ticker begins with the same letters as an ISIN but is not one.
        assert!(EQUITIES
            .iter()
            .any(|equity| equity.symbol == "EGSA.CA" && equity.ticker == "EGSA"));
    }

    #[test]
    fn only_egx_isin_symbols_fold_their_days_from_hours() {
        for (symbol, expected) in [
            ("EGS490S1C014.CA", true),
            ("EGS60171C013-EGP.CA", true),
            ("egs59231c018.ca", true),
            ("COMI.CA", false),
            ("EGSA.CA", false),
            ("EEP.CA", false),
            ("EGS490S1C014", false),
            ("AAPL", false),
        ] {
            assert_eq!(folds_days_from_hours(symbol), expected, "{symbol}");
        }
    }
}
