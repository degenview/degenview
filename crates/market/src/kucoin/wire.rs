//! What KuCoin answers in, whatever the request: `{"code":"200000","data":…}`. A refusal is
//! mostly HTTP 200 with another `code` and a `msg`. `400100` is its code for any bad parameter,
//! so only its message tells an unknown market (`Unsupported trading pair.`) apart. `429000` is a
//! rate limit; some regions are refused with HTTP 403.

use super::KuCoin;
use crate::error::{Asked, ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Request, Retry};
use degenview_market_core::DataSource;
use serde_json::Value;

/// What the statuses of every request mean beyond a rate limit.
const STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

const OK: &str = "200000";
const RATE_LIMITED: &str = "429000";
const BAD_PARAMETER: &str = "400100";
const UNKNOWN_PAIR: &str = "Unsupported trading pair";

impl KuCoin {
    /// The `data` of the answer to a GET of `url`, which asked for `asked`.
    pub(super) fn data(
        &self,
        url: &str,
        asked: Asked,
        retry: Retry,
    ) -> Result<Value, ProviderError> {
        let request = Request::get(url).statuses(STATUSES).retry(retry);
        data_of(&self.http.fetch(DataSource::KuCoin, &request)?, asked)
    }
}

/// The `data` of an answer, or the provider's refusal.
fn data_of(body: &str, asked: Asked) -> Result<Value, ProviderError> {
    let venue = DataSource::KuCoin;
    let mut value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))?;
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::malformed(venue, "expected a code"))?;
    if code == OK {
        return value
            .get_mut("data")
            .map(Value::take)
            .ok_or_else(|| ProviderError::malformed(venue, "expected data"));
    }
    if code == RATE_LIMITED {
        return Err(ProviderError::new(venue, ErrorKind::RateLimited));
    }
    let message = value.get("msg").and_then(Value::as_str);
    if code == BAD_PARAMETER
        && asked == Asked::Markets
        && message.is_some_and(|message| message.starts_with(UNKNOWN_PAIR))
    {
        return Err(ProviderError::new(venue, ErrorKind::UnknownSymbol));
    }
    Err(ProviderError::refused_because(venue, message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;

    #[test]
    fn a_refusal_is_told_apart_by_its_code_and_what_was_asked() {
        let refused = |code: &str, message: &str, asked| {
            data_of(&format!(r#"{{"code":"{code}","msg":"{message}"}}"#), asked).unwrap_err()
        };
        let kucoin = |kind| ProviderError::new(DataSource::KuCoin, kind);
        assert_eq!(
            refused("429000", "Too Many Requests", Asked::Markets),
            kucoin(ErrorKind::RateLimited)
        );
        assert_eq!(
            refused("400100", "Unsupported trading pair.", Asked::Markets),
            kucoin(ErrorKind::UnknownSymbol)
        );
        // The same code answers any bad parameter, and a list names no market.
        for (message, asked) in [
            ("Incorrect candlestick type.", Asked::Markets),
            ("Unsupported trading pair.", Asked::List),
        ] {
            assert_eq!(
                refused("400100", message, asked),
                ProviderError::refused(DataSource::KuCoin, message)
            );
        }
        assert!(data_of("not json", Asked::List).is_err());
        assert!(data_of(r#"{"data":[]}"#, Asked::List).is_err());
        assert!(data_of(r#"{"code":"200000"}"#, Asked::List).is_err());
    }

    #[test]
    fn a_refused_region_is_blocked() {
        let rig = Rig::new();
        rig.http.fail("/symbols", Error::Status(403));
        let error = KuCoin::new(&rig.context())
            .data(
                "https://api.kucoin.com/api/v2/symbols",
                Asked::List,
                Retry::Never,
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Blocked);
    }
}
