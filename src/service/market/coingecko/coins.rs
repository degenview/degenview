//! CoinGecko's market-cap ranking and the artwork of its coins. They are asked on CoinGecko's
//! schedule and asked again once after a failure that may pass: the callers keep what they learn
//! for a day or longer.

use super::{BASE_URL, CoinGecko, PACE};
use crate::model::DataSource;
use crate::model::market::coin::Coin;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::Request;
use crate::service::market::url::encode_component;
use crate::service::market::venue::coins::CoinDirectory;
use crate::service::market::venue::ticker::json;
use serde_json::Value;

impl CoinDirectory for CoinGecko {
    fn top_coins(&self, limit: usize) -> Result<Vec<Coin>, ProviderError> {
        let url = format!(
            "{BASE_URL}/coins/markets?vs_currency=usd&order=market_cap_desc&per_page={limit}&sparkline=false"
        );
        parse_ranking(&self.get(&url)?)
    }

    fn artwork_of(&self, id: &str) -> Result<Option<String>, ProviderError> {
        let url = format!(
            "{BASE_URL}/coins/markets?vs_currency=usd&ids={}&per_page=1&sparkline=false",
            encode_component(&id.to_lowercase())
        );
        let value = json(DataSource::CoinGecko, &self.get(&url)?)?;
        let coins = value.as_array().ok_or_else(not_a_market_list)?;
        Ok(coins
            .first()
            .and_then(|coin| coin.get("image"))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    /// `/search` reaches every listed coin.
    fn artwork_for_symbol(&self, symbol: &str) -> Result<Option<String>, ProviderError> {
        let url = format!("{BASE_URL}/search?query={}", encode_component(symbol));
        let value = json(DataSource::CoinGecko, &self.get(&url)?)?;
        Ok(best_search_image(&value, symbol))
    }
}

impl CoinGecko {
    fn get(&self, url: &str) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::CoinGecko, &Request::get(url).paced(PACE))
    }
}

fn not_a_market_list() -> ProviderError {
    ProviderError::malformed(DataSource::CoinGecko, "expected a market list")
}

/// The coins of a `/coins/markets` response that have an id, a symbol and artwork, in the order
/// CoinGecko ranked them. An answer with none is no ranking.
fn parse_ranking(body: &str) -> Result<Vec<Coin>, ProviderError> {
    let value = json(DataSource::CoinGecko, body)?;
    let coins: Vec<Coin> = value
        .as_array()
        .ok_or_else(not_a_market_list)?
        .iter()
        .filter_map(|coin| {
            let text = |field: &str| coin.get(field).and_then(Value::as_str);
            Some(Coin {
                id: text("id")?.to_owned(),
                symbol: text("symbol")?.to_owned(),
                name: text("name").unwrap_or_default().to_owned(),
                image: text("image")?.to_owned(),
            })
        })
        .collect();
    if coins.is_empty() {
        return Err(ProviderError::malformed(
            DataSource::CoinGecko,
            "no ranked coins",
        ));
    }
    Ok(coins)
}

/// Prefers an exact symbol and, among those, the best-ranked coin, so "btc" resolves to bitcoin
/// rather than a same-ticker copycat.
fn best_search_image(value: &Value, symbol: &str) -> Option<String> {
    let coins = value.get("coins")?.as_array()?;
    let exact: Vec<&Value> = coins
        .iter()
        .filter(|coin| {
            coin.get("symbol")
                .and_then(Value::as_str)
                .is_some_and(|listed| listed.eq_ignore_ascii_case(symbol))
        })
        .collect();
    let candidates: Vec<&Value> = if exact.is_empty() {
        coins.iter().collect()
    } else {
        exact
    };
    let best = candidates.into_iter().min_by_key(|coin| {
        coin.get("market_cap_rank")
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX)
    })?;
    best.get("large")
        .or_else(|| best.get("thumb"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::coingecko::INFO;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http::{Error, Retry};

    fn venue(rig: &Rig) -> CoinGecko {
        CoinGecko::new(&rig.context())
    }

    #[test]
    fn the_ranking_is_one_paced_request_that_keeps_coins_with_an_id_a_symbol_and_artwork() {
        let rig = Rig::new();
        rig.http.on(
            "/coins/markets?vs_currency=usd&order=market_cap_desc&per_page=250&sparkline=false",
            r#"[
                {"id":"bitcoin","symbol":"btc","name":"Bitcoin","image":"https://x/bitcoin.png"},
                {"id":"nameless","symbol":"nm","image":"https://x/nm.png"},
                {"id":"broken","symbol":"zzz","name":"No art"}
            ]"#,
        );
        let coins = venue(&rig).top_coins(250).expect("ranking");
        let listed: Vec<(&str, &str, &str, &str)> = coins
            .iter()
            .map(|coin| {
                (
                    coin.id.as_str(),
                    coin.symbol.as_str(),
                    coin.name.as_str(),
                    coin.image.as_str(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                ("bitcoin", "btc", "Bitcoin", "https://x/bitcoin.png"),
                ("nameless", "nm", "", "https://x/nm.png")
            ]
        );
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].pace, INFO.pace);
        assert_eq!(sent[0].retry, Retry::Transient);
    }

    #[test]
    fn an_answer_with_no_coins_is_no_ranking() {
        for body in ["[]", "not json", "{}", r#"[{"id":"x"}]"#] {
            let rig = Rig::new();
            rig.http.on("/coins/markets", body);
            let error = venue(&rig).top_coins(250).expect_err(body);
            assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{body}");
        }
        let rig = Rig::new();
        rig.http.fail("/coins/markets", Error::Status(429));
        assert!(venue(&rig).top_coins(250).is_err());
    }

    #[test]
    fn a_coins_artwork_by_id_is_one_paced_request_for_the_lower_cased_id() {
        let rig = Rig::new();
        rig.http.on(
            "/coins/markets?vs_currency=usd&ids=sei-network&per_page=1&sparkline=false",
            r#"[{"id":"sei-network","image":"https://x/sei.png"}]"#,
        );
        let artwork = venue(&rig).artwork_of("Sei-Network").expect("answer");
        assert_eq!(artwork.as_deref(), Some("https://x/sei.png"));
        assert_eq!(rig.http.sent()[0].pace, INFO.pace);

        rig.http.on("/coins/markets", "[]");
        assert_eq!(venue(&rig).artwork_of("nope").expect("answer"), None);
        // An answer that is no list is a failure to ask again soon, not a coin without artwork.
        rig.http
            .on("/coins/markets", r#"{"status":{"error_code":429}}"#);
        assert!(venue(&rig).artwork_of("sei-network").is_err());
    }

    #[test]
    fn a_symbol_search_prefers_an_exact_symbol_and_the_best_rank() {
        let value: Value = serde_json::from_str(
            r#"{"coins":[
                {"symbol":"SEIX","large":"https://x/seix.png","market_cap_rank":3},
                {"symbol":"SEI","large":"https://x/copy.png","market_cap_rank":900},
                {"symbol":"SEI","large":"https://x/sei.png","market_cap_rank":120},
                {"symbol":"SEI","thumb":"https://x/none.png"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            best_search_image(&value, "sei").as_deref(),
            Some("https://x/sei.png")
        );
        // With no exact symbol the best-ranked coin of any symbol answers.
        let loose: Value = serde_json::from_str(
            r#"{"coins":[{"symbol":"AAA","large":"https://x/a.png","market_cap_rank":50}]}"#,
        )
        .unwrap();
        assert_eq!(
            best_search_image(&loose, "zzz").as_deref(),
            Some("https://x/a.png")
        );
        assert!(best_search_image(&serde_json::json!({"coins": []}), "sei").is_none());
    }

    #[test]
    fn a_symbol_search_is_one_paced_request_for_the_escaped_symbol() {
        let rig = Rig::new();
        rig.http.on(
            "/search?query=a%26b",
            r#"{"coins":[{"symbol":"a&b","thumb":"https://x/ab.png"}]}"#,
        );
        let artwork = venue(&rig).artwork_for_symbol("a&b").expect("answer");
        assert_eq!(artwork.as_deref(), Some("https://x/ab.png"));
        assert_eq!(rig.http.sent()[0].pace, INFO.pace);
    }
}
