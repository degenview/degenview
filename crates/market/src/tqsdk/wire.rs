//! DIFF response shapes: kline bars and quote ticks.

use degenview_market_core::Kline;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;

pub fn parse_kline_entry(bar: &Value, duration_ms: i64) -> Option<Kline> {
    let datetime_ns = bar.get("datetime")?.as_i64()?;
    if datetime_ns <= 0 {
        return None;
    }
    let open = bar.get("open")?.as_f64()?;
    let high = bar.get("high")?.as_f64()?;
    let low = bar.get("low")?.as_f64()?;
    let close = bar.get("close")?.as_f64()?;
    if !(open.is_finite() && high.is_finite() && low.is_finite() && close.is_finite()) {
        return None;
    }
    let volume = bar
        .get("volume")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    let open_time = datetime_ns / 1_000_000;
    let close_time = open_time + duration_ms - 1;
    Some(Kline {
        open_time,
        open,
        high,
        low,
        close,
        volume,
        close_time,
    })
}

pub fn parse_live_kline(text: &str, duration_ms: i64) -> Option<(String, Kline)> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let duration_key = (duration_ms * 1_000_000).to_string();
    let packs = value.get("data")?.as_array()?;
    let mut best: Option<(String, Kline)> = None;
    for pack in packs {
        let klines = pack.get("klines")?.as_object()?;
        for (symbol, durations) in klines {
            let bars = durations.get(&duration_key)?.get("data")?.as_object()?;
            for (id, bar) in bars {
                let kline = parse_kline_entry(bar, duration_ms)?;
                if best.as_ref().is_none_or(|(_, old)| {
                    id.parse::<i64>().unwrap_or(i64::MAX) >= 0 && kline.open_time >= old.open_time
                }) {
                    best = Some((symbol.clone(), kline));
                }
            }
        }
    }
    best
}

fn finite_positive(val: Option<&Value>) -> Option<f64> {
    val.and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
}

pub fn parse_quote_entry(quote: &Value) -> Option<SourceQuote> {
    let previous = finite_positive(quote.get("pre_settlement"))
        .or_else(|| finite_positive(quote.get("pre_close")));
    let price = finite_positive(quote.get("last_price")).or(previous)?;
    let volume = quote
        .get("volume")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0);
    Some(SourceQuote {
        price,
        previous_day_price: previous,
        volume_24h: volume,
        volume_kind: Some(VolumeKind::Base),
        timestamp_ms: None,
        extended: None,
    })
}