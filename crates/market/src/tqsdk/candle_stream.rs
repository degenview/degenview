//! Live forming bars: one `set_chart` names every market of the workspace; `peek_message` drives
//! the DIFF queue.

use super::wire;
use super::TqSdk;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::json;
use std::time::Duration;

const DEFAULT_HOST: &str = "free-openmd.shinnytech.com";

impl CandleStream for TqSdk {
    fn listings(&self) -> &'static [Listing] {
        static LISTINGS: [Listing; 1] = [Listing::spot(DataSource::TqSdk)];
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        let duration_ms = base.nominal_ms();
        if duration_ms <= 0 {
            return None;
        }
        let duration_ns = duration_ms * 1_000_000;
        let ins_list: String = symbols
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let subscribe = vec![
            json!({
                "aid": "set_chart",
                "chart_id": "DGV_live",
                "ins_list": ins_list,
                "duration": duration_ns,
                "view_width": 2,
            })
            .to_string(),
            json!({"aid": "peek_message"}).to_string(),
        ];
        // Paid accounts may use another host from authenticate; live stream follows the free
        // gateway like the fork (permessage-deflate still limits the generic transport).
        let session = Session {
            url: format!("wss://{DEFAULT_HOST}/t/md/front/mobile"),
            host: DEFAULT_HOST.to_owned(),
            port: 443,
            subscribe,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Text {
                ping: r#"{"aid":"peek_message"}"#,
                pong: "\u{0}pong-never",
            },
        };
        Some(CandleSockets::text(vec![session], move |text| {
            wire::parse_live_kline(text, duration_ms)
        }))
    }
}