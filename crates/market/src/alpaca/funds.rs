//! Which of Alpaca's assets are exchange-traded funds.
//!
//! `/v2/assets` says nothing of it: SPY and QQQ come with the same fields as AAPL, and a fund's name
//! need not mention one ("Invesco QQQ Trust, Series 1", "SPDR Gold Trust"). The US exchanges'
//! listings do: Nasdaq Trader publishes the symbol directories of every US listing, keyless, with
//! an `ETF` column of `Y` and `N` (`nasdaqlisted.txt` for Nasdaq, `otherlisted.txt` for NYSE, NYSE
//! American, NYSE Arca and Cboe BZX). Both are read once a day, like the asset list, and a symbol
//! is a fund when either says so. Checked on 2026-12-09: 5,864 of Alpaca's 14,472 assets.

use super::Alpaca;
use crate::error::ProviderError;
use crate::ports::http::Request;
use degenview_market_core::DataSource;
use std::sync::Arc;

const NASDAQ_LISTED: &str = "https://www.nasdaqtrader.com/dynamic/SymDir/nasdaqlisted.txt";
const OTHER_LISTED: &str = "https://www.nasdaqtrader.com/dynamic/SymDir/otherlisted.txt";

impl Alpaca {
    /// The symbols the US listings mark as funds, sorted. Without them (the directory is down and
    /// no earlier copy is held) the list is empty: search still works, and its funds are listed as
    /// shares until the next search finds the directory again.
    pub(super) fn funds(&self) -> Arc<Vec<String>> {
        self.funds.get(|| self.download_funds()).unwrap_or_default()
    }

    fn download_funds(&self) -> Result<Vec<String>, ProviderError> {
        let mut funds = Vec::new();
        for url in [NASDAQ_LISTED, OTHER_LISTED] {
            let body = self.http.fetch(
                DataSource::Alpaca,
                &Request::get(url).max_body_bytes(8 * 1024 * 1024),
            )?;
            funds.extend(parse_funds(&body)?);
        }
        funds.sort_unstable();
        funds.dedup();
        Ok(funds)
    }
}

/// Whether `symbol` is among the sorted `funds`.
pub(super) fn is_fund(funds: &[String], symbol: &str) -> bool {
    funds
        .binary_search_by(|fund| fund.as_str().cmp(&symbol.to_ascii_uppercase()))
        .is_ok()
}

/// The funds of one directory: pipe-separated, a header naming the columns (the symbol is the
/// first, `ETF` is found by name since the two files put it in different places) and a trailer
/// that says when the file was made.
fn parse_funds(body: &str) -> Result<Vec<String>, ProviderError> {
    let mut lines = body.lines();
    let column = lines
        .next()
        .and_then(|header| header.split('|').position(|name| name.trim() == "ETF"))
        .ok_or_else(|| ProviderError::malformed(DataSource::Alpaca, "no ETF column"))?;
    Ok(lines
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('|').collect();
            (fields.get(column)?.trim() == "Y")
                .then(|| fields[0].trim().to_ascii_uppercase())
                .filter(|symbol| !symbol.is_empty())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::venue;
    use crate::ports::fakes::Rig;
    use crate::venue::search::SymbolSearch;

    const NASDAQ: &str = "Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot Size|ETF|NextShares\n\
        AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N\n\
        QQQ|Invesco QQQ Trust, Series 1|G|N|N|100|Y|N\n\
        File Creation Time: 1209202607:00|||||||\n";
    const OTHER: &str = "ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol\n\
        GS.PRD|Goldman Sachs Preferred|N|GS PRD|N|100|N|GS-D\n\
        SPY|State Street SPDR S&P 500 ETF Trust|P|SPY|Y|100|N|SPY\n\
        File Creation Time: 1209202607:00||||||\n";

    #[test]
    fn a_directory_names_its_funds_by_its_etf_column_wherever_that_is() {
        assert_eq!(parse_funds(NASDAQ).expect("nasdaq"), ["QQQ"]);
        assert_eq!(parse_funds(OTHER).expect("other"), ["SPY"]);
        assert!(parse_funds("Symbol|Name\nAAPL|Apple").is_err());
        assert!(parse_funds("").is_err());
    }

    #[test]
    fn a_symbol_is_a_fund_in_any_case_only_when_listed_as_one() {
        let funds = vec!["QQQ".to_owned(), "SPY".to_owned()];
        assert!(is_fund(&funds, "spy"));
        assert!(is_fund(&funds, "QQQ"));
        assert!(!is_fund(&funds, "AAPL"));
        assert!(!is_fund(&[], "SPY"));
    }

    fn directories(rig: &Rig) {
        rig.http.on("/v2/assets?", ASSETS);
        rig.http.on("nasdaqlisted.txt", NASDAQ);
        rig.http.on("otherlisted.txt", OTHER);
    }

    const ASSETS: &str = r#"[
        {"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true},
        {"symbol":"QQQ","name":"Invesco QQQ Trust, Series 1","tradable":true},
        {"symbol":"SPY","name":"SPDR S&P 500 ETF Trust","tradable":true}]"#;

    #[test]
    fn a_fund_is_marked_though_its_name_does_not_say_so_and_the_lists_are_read_once() {
        let rig = Rig::new();
        directories(&rig);
        let hits = venue(&rig).search_tickers("").expect("hits").hits;
        let funds: Vec<_> = hits
            .iter()
            .map(|hit| (hit.full_symbol.as_str(), hit.etf))
            .collect();
        assert_eq!(funds, [("AAPL", false), ("QQQ", true), ("SPY", true)]);
        venue(&rig).search_tickers("q").expect("hits");
        let sent = rig.http.sent();
        let asked = |part: &str| {
            sent.iter()
                .filter(|request| request.url.contains(part))
                .count()
        };
        assert_eq!(
            (
                asked("/v2/assets"),
                asked("nasdaqlisted"),
                asked("otherlisted")
            ),
            (1, 1, 1)
        );
    }

    #[test]
    fn with_the_directories_down_search_still_answers_with_every_asset_a_share() {
        let rig = Rig::new();
        rig.http.on("/v2/assets?", ASSETS);
        let hits = venue(&rig).search_tickers("").expect("hits").hits;
        assert_eq!(hits.len(), 3);
        assert!(hits.iter().all(|hit| !hit.etf));
    }
}
