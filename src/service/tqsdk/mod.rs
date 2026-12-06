//! TqSdk: HTTP auth (md) and DIFF WebSocket (diff_ws).

pub mod diff_ws;
pub mod md;

pub use diff_ws::{
    TqWebSocket, authenticate_session, chart_klines, connect_md_socket, connect_ws_with_headers,
    extract_klines, ins_query_catalog, md_quotes, merge_diff, read_and_merge_pack,
};
pub use degenview_market::tqsdk::{parse_kline_entry, parse_quote_entry};
pub use md::{request_token, resolve_md_url, test_connection, USER_AGENT};
