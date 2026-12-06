//! Shinny DIFF WebSocket (permessage-deflate): chart history, catalog query, quotes.

use super::md::{request_token, resolve_md_url, USER_AGENT};
use crate::service::keychain::api_keys::tqsdk_credentials;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::tqsdk::{parse_kline_entry, parse_quote_entry};
use degenview_market::tqsdk::{parse_catalog_nodes, FuturesAsset};
use degenview_market_core::Kline;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::SourceQuote;
use flate2::{Decompress, FlushDecompress, Status};
use ::http::header::{HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tungstenite::WebSocket;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const READ_TIMEOUT: Duration = Duration::from_secs(6);
const REQUEST_DEADLINE: Duration = Duration::from_secs(12);
const QUOTE_DEADLINE: Duration = Duration::from_secs(5);

const INS_QUERY_ID: &str = "PYSDK_api_1";
const INS_GRAPHQL_QUERY: &str = "query{multi_symbol_info(class:[FUTURE,CONT,INDEX],expired:false){... on basic{class instrument_id instrument_name exchange_id price_tick price_decs py_wh english_name} ... on tradeable{volume_multiple} ... on future{product_id expire_datetime} ... on derivative{underlying{edges{node{... on basic{instrument_id}}}}}}}";

static CHART_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct TokenEntry {
    username: String,
    password: String,
    access_token: String,
    md_url: String,
    expires_at: Instant,
}

static TOKEN_CACHE: LazyLock<Mutex<Option<TokenEntry>>> = LazyLock::new(|| Mutex::new(None));

fn credentials() -> Result<(String, String), ProviderError> {
    tqsdk_credentials().ok_or_else(|| ProviderError::new(DataSource::TqSdk, ErrorKind::MissingKey))
}

fn refused(message: impl Into<String>) -> ProviderError {
    ProviderError::new(
        DataSource::TqSdk,
        ErrorKind::Refused(Some(message.into())),
    )
}

fn transport(message: impl Into<String>) -> ProviderError {
    ProviderError::new(
        DataSource::TqSdk,
        ErrorKind::Transport(degenview_market::ports::http::Error::Network(message.into())),
    )
}

pub fn authenticate_session() -> Result<(String, String), ProviderError> {
    let (username, password) = credentials()?;
    {
        let cached = lock(&TOKEN_CACHE);
        if let Some(entry) = cached.as_ref()
            && entry.username == username
            && entry.password == password
            && Instant::now() < entry.expires_at
        {
            return Ok((entry.access_token.clone(), entry.md_url.clone()));
        }
    }
    let (access_token, expires_in) = request_token(&username, &password)?;
    let md_url = resolve_md_url(&access_token);
    let ttl = Duration::from_secs(expires_in.saturating_sub(60).max(60));
    *lock(&TOKEN_CACHE) = Some(TokenEntry {
        username,
        password,
        access_token: access_token.clone(),
        md_url: md_url.clone(),
        expires_at: Instant::now() + ttl,
    });
    Ok((access_token, md_url))
}

const MAX_WS_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Synchronous RFC 6455 WebSocket wrapper with RFC 7692 `permessage-deflate` decompression.
///
/// Shinny's DIFF gateways require `Sec-WebSocket-Extensions: permessage-deflate;
/// client_no_context_takeover; server_no_context_takeover` and always send compressed frames
/// (`RSV1=1`), which `tungstenite` 0.30 rejects with `Reserved bits are non-zero`.
pub struct TqWebSocket {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    deflate: bool,
}

impl TqWebSocket {
    pub fn set_read_timeout(&mut self, timeout: Duration) {
        match self.socket.get_mut() {
            MaybeTlsStream::Plain(stream) => {
                let _ = stream.set_read_timeout(Some(timeout));
            }
            MaybeTlsStream::Rustls(tls) => {
                let _ = tls.sock.set_read_timeout(Some(timeout));
            }
            _ => {}
        }
    }

    pub fn send_text(&mut self, text: &str) -> io::Result<()> {
        write_ws_frame(self.socket.get_mut(), 0x81, text.as_bytes())
    }

    pub fn close(&mut self) {
        let _ = write_ws_frame(self.socket.get_mut(), 0x88, &[]);
    }

    pub fn read_text(&mut self) -> io::Result<String> {
        let mut msg_buf = Vec::new();
        let mut msg_compressed = false;
        let mut in_fragment = false;

        loop {
            let (fin, rsv1, opcode, payload) = read_ws_frame(self.socket.get_mut())?;
            match opcode {
                0x8 => {
                    let close_info = if payload.len() >= 2 {
                        let code = u16::from_be_bytes([payload[0], payload[1]]);
                        let reason = String::from_utf8_lossy(&payload[2..]);
                        format!("TqSdk WebSocket closed by server ({code}: {reason})")
                    } else {
                        "TqSdk WebSocket closed by server".to_owned()
                    };
                    return Err(io::Error::new(io::ErrorKind::ConnectionAborted, close_info));
                }
                0x9 => {
                    write_ws_frame(self.socket.get_mut(), 0x8A, &payload)?;
                }
                0xA => {}
                0x1 | 0x2 => {
                    msg_buf.clear();
                    msg_buf.extend_from_slice(&payload);
                    msg_compressed = rsv1 && self.deflate;
                    in_fragment = !fin;
                    if fin {
                        break;
                    }
                }
                0x0 if in_fragment => {
                    if msg_buf.len().saturating_add(payload.len()) > MAX_WS_FRAME_BYTES {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "TqSdk WebSocket message exceeded 64 MiB limit",
                        ));
                    }
                    msg_buf.extend_from_slice(&payload);
                    if fin {
                        break;
                    }
                }
                _ => {}
            }
        }

        let bytes = if msg_compressed {
            inflate_permessage(&mut msg_buf)?
        } else {
            msg_buf
        };
        String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
}

fn read_ws_frame<R: Read>(stream: &mut R) -> io::Result<(bool, bool, u8, Vec<u8>)> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header)?;
    let fin = (header[0] & 0x80) != 0;
    let rsv1 = (header[0] & 0x40) != 0;
    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let len7 = header[1] & 0x7F;

    let payload_len: usize = match len7 {
        126 => {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            u16::from_be_bytes(ext) as usize
        }
        127 => {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext)?;
            usize::try_from(u64::from_be_bytes(ext)).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WebSocket frame length overflow",
                )
            })?
        }
        n => n as usize,
    };

    if payload_len > MAX_WS_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "TqSdk WebSocket frame exceeded 64 MiB limit",
        ));
    }

    let mut mask_key = [0u8; 4];
    if masked {
        stream.read_exact(&mut mask_key)?;
    }

    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        stream.read_exact(&mut payload)?;
        if masked {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask_key[i & 3];
            }
        }
    }

    Ok((fin, rsv1, opcode, payload))
}

fn write_ws_frame<W: Write>(stream: &mut W, first_byte: u8, payload: &[u8]) -> io::Result<()> {
    let mut mask = [0u8; 4];
    getrandom::fill(&mut mask)
        .map_err(|error| io::Error::other(format!("mask RNG failed: {error}")))?;

    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(first_byte);
    let len = payload.len();
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &byte) in payload.iter().enumerate() {
        frame.push(byte ^ mask[i & 3]);
    }
    stream.write_all(&frame)?;
    stream.flush()
}

fn inflate_permessage(compressed: &mut Vec<u8>) -> io::Result<Vec<u8>> {
    // RFC 7692 §7.2.2: append 0x00 0x00 0xFF 0xFF tail before raw deflate decompression.
    compressed.extend_from_slice(&[0x00, 0x00, 0xFF, 0xFF]);
    let mut decompressor = Decompress::new(false);
    let mut out = Vec::with_capacity(compressed.len().saturating_mul(4).max(256));
    let mut in_offset = 0usize;

    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity().max(1024));
        }
        let prev_in = decompressor.total_in();
        let prev_out = decompressor.total_out();
        let spare = out.spare_capacity_mut();
        // Safety: only the bytes written by `decompress` (`delta_out`) are exposed via `set_len`.
        let status = unsafe {
            let slice =
                std::slice::from_raw_parts_mut(spare.as_mut_ptr().cast::<u8>(), spare.len());
            decompressor.decompress(&compressed[in_offset..], slice, FlushDecompress::Sync)
        }
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let delta_in = (decompressor.total_in() - prev_in) as usize;
        let delta_out = (decompressor.total_out() - prev_out) as usize;
        in_offset += delta_in;
        unsafe {
            out.set_len(out.len() + delta_out);
        }

        match status {
            Status::StreamEnd => break,
            Status::Ok | Status::BufError => {
                if in_offset >= compressed.len() && delta_out == 0 {
                    break;
                }
                if delta_in == 0 && delta_out == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "permessage-deflate decompression stalled",
                    ));
                }
            }
        }
    }

    Ok(out)
}

/// Opens an authenticated DIFF WebSocket to the TqSdk market-data gateway.
pub fn connect_md_socket() -> Result<TqWebSocket, ProviderError> {
    let (token, md_url) = authenticate_session()?;
    let auth = format!("Bearer {token}");
    connect_ws_with_headers(
        &md_url,
        &[
            ("User-Agent", USER_AGENT),
            ("Accept", "application/json"),
            ("Authorization", &auth),
            (
                "Sec-WebSocket-Extensions",
                "permessage-deflate; client_no_context_takeover; server_no_context_takeover",
            ),
        ],
    )
    .map_err(refused)
}

pub fn connect_ws_with_headers(
    url: &str,
    headers: &[(&str, &str)],
) -> Result<TqWebSocket, String> {
    let mut request = url
        .into_client_request()
        .map_err(|error| error.to_string())?;
    let host = request
        .uri()
        .host()
        .ok_or_else(|| "missing host in WebSocket URL".to_owned())?
        .to_owned();
    let port = request.uri().port_u16().unwrap_or_else(|| {
        if request.uri().scheme_str() == Some("ws") {
            80
        } else {
            443
        }
    });
    for (name, value) in headers {
        let header_name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|error| error.to_string())?;
        let header_value = HeaderValue::from_str(value).map_err(|error| error.to_string())?;
        request.headers_mut().insert(header_name, header_value);
    }

    let addresses = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| error.to_string())?;
    let mut last_error = None;
    for address in addresses.take(4) {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => {
                stream
                    .set_read_timeout(Some(READ_TIMEOUT))
                    .map_err(|error| error.to_string())?;
                stream
                    .set_write_timeout(Some(READ_TIMEOUT))
                    .map_err(|error| error.to_string())?;
                let (socket, response) =
                    tungstenite::client_tls(request, stream).map_err(|error| {
                        if let tungstenite::HandshakeError::Failure(tungstenite::Error::Http(
                            resp,
                        )) = &error
                        {
                            let body = resp
                                .body()
                                .as_deref()
                                .map(|b| String::from_utf8_lossy(b).into_owned())
                                .unwrap_or_default();
                            format!(
                                "{} (url={url}, headers={:?}, body={body})",
                                error,
                                resp.headers()
                            )
                        } else {
                            format!("{error} (url={url})")
                        }
                    })?;
                let deflate = response
                    .headers()
                    .get("sec-websocket-extensions")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.contains("permessage-deflate"));
                return Ok(TqWebSocket { socket, deflate });
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.map_or_else(
        || "no address for TqSdk WebSocket host".to_owned(),
        |error| error.to_string(),
    ))
}

/// Merges a TqSdk DIFF patch object into `target` in place (null values delete keys).
pub fn merge_diff(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(target_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                if value.is_null() {
                    target_map.remove(&key);
                } else if let Some(existing) = target_map.get_mut(&key) {
                    if existing.is_object() && value.is_object() {
                        merge_diff(existing, value);
                    } else {
                        *existing = value;
                    }
                } else {
                    target_map.insert(key, value);
                }
            }
        }
        (target_slot, patch_value) => {
            *target_slot = patch_value;
        }
    }
}

fn send_json(socket: &mut TqWebSocket, payload: &Value) -> Result<(), ProviderError> {
    socket
        .send_text(&payload.to_string())
        .map_err(|error| refused(format!("TqSdk WebSocket send failed: {error}")))
}

fn peek_message(socket: &mut TqWebSocket) -> Result<(), ProviderError> {
    send_json(socket, &json!({ "aid": "peek_message" }))
}

/// Reads the next DIFF `rtn_data` pack and applies its `data` array to `state`.
/// Returns `Ok(true)` when a `rtn_data` pack was merged, `Ok(false)` on another frame.
pub fn read_and_merge_pack(
    socket: &mut TqWebSocket,
    state: &mut Value,
) -> Result<bool, ProviderError> {
    let text = socket
        .read_text()
        .map_err(|error| refused(format!("TqSdk WebSocket read failed: {error}")))?;
    let pack: Value = serde_json::from_str(&text).map_err(|e| ProviderError::malformed(DataSource::TqSdk, e))?;
    if pack.get("aid").and_then(Value::as_str) == Some("rtn_data") {
        if let Some(items) = pack.get("data").and_then(Value::as_array) {
            for diff in items {
                merge_diff(state, diff.clone());
            }
        }
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn chart_klines(
    symbol: &str,
    duration_secs: i64,
    view_width: u32,
) -> Result<Vec<Kline>, ProviderError> {
    let mut socket = connect_md_socket()?;
    let duration_ns = duration_secs * 1_000_000_000;
    let width = view_width.clamp(1, 10_000) as i64;
    let chart_id = format!("DGV_chart_{}", CHART_SEQ.fetch_add(1, Ordering::Relaxed));

    send_json(
        &mut socket,
        &json!({
            "aid": "set_chart",
            "chart_id": chart_id,
            "ins_list": symbol,
            "duration": duration_ns,
            "view_width": width,
        }),
    )?;
    peek_message(&mut socket)?;

    let mut state = json!({});
    let start = Instant::now();
    let duration_key = duration_ns.to_string();

    while start.elapsed() < REQUEST_DEADLINE {
        let merged = match read_and_merge_pack(&mut socket, &mut state) {
            Ok(m) => m,
            Err(err) => {
                let fallback = extract_klines(&state, symbol, &duration_key, duration_secs * 1_000);
                if !fallback.is_empty() {
                    return Ok(fallback);
                }
                return Err(err);
            }
        };
        if !merged {
            continue;
        }
        let more_data = state
            .get("mdhis_more_data")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let chart = state.pointer(&format!("/charts/{chart_id}"));
        let chart_more_data = chart
            .and_then(|c| c.get("more_data"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let state_ready = chart.and_then(|c| c.get("state")).is_some_and(|s| {
            s.get("ins_list").and_then(Value::as_str) == Some(symbol)
                && s.get("duration").and_then(Value::as_i64) == Some(duration_ns)
        });
        let left_id = chart.and_then(|c| c.get("left_id")).and_then(Value::as_i64);
        let right_id = chart
            .and_then(|c| c.get("right_id"))
            .and_then(Value::as_i64);

        if state_ready
            && !more_data
            && !chart_more_data
            && let (Some(left), Some(right)) = (left_id, right_id)
            && left >= 0
            && right >= left
        {
            let expected = (right - left + 1) as usize;
            let klines = extract_klines(&state, symbol, &duration_key, duration_secs * 1_000);
            let full_window = left == 0 || expected >= width as usize;
            if !klines.is_empty() && full_window {
                let _ = send_json(
                    &mut socket,
                    &json!({
                        "aid": "set_chart",
                        "chart_id": chart_id,
                        "ins_list": "",
                        "duration": duration_ns,
                        "view_width": width,
                    }),
                );
                socket.close();
                return Ok(klines);
            }
        }
        peek_message(&mut socket)?;
    }

    let fallback = extract_klines(&state, symbol, &duration_key, duration_secs * 1_000);
    if !fallback.is_empty() {
        return Ok(fallback);
    }
    Err(refused(format!(
        "Timed out fetching TqSdk klines for {symbol}"
    )))
}

pub fn extract_klines(
    state: &Value,
    symbol: &str,
    duration_key: &str,
    duration_ms: i64,
) -> Vec<Kline> {
    let Some(data_map) = state
        .get("klines")
        .and_then(|k| k.get(symbol))
        .and_then(|s| s.get(duration_key))
        .and_then(|d| d.get("data"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut bars: Vec<(i64, Kline)> = data_map
        .iter()
        .filter_map(|(id_str, bar)| {
            let id = id_str.parse::<i64>().ok()?;
            let kline = parse_kline_entry(bar, duration_ms)?;
            Some((id, kline))
        })
        .collect();
    bars.sort_by_key(|(id, kline)| (*id, kline.open_time));
    bars.into_iter().map(|(_, kline)| kline).collect()
}


pub fn md_quotes(symbols: &[String]) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    if symbols.is_empty() {
        return Ok(HashMap::new());
    }
    let mut socket = connect_md_socket()?;
    let ins_list = symbols.iter().map(String::as_str).collect::<Vec<_>>().join(",");

    send_json(
        &mut socket,
        &json!({
            "aid": "subscribe_quote",
            "ins_list": ins_list,
        }),
    )?;
    peek_message(&mut socket)?;

    let mut state = json!({});
    let start = Instant::now();
    let mut out = HashMap::new();

    while start.elapsed() < QUOTE_DEADLINE {
        let merged = read_and_merge_pack(&mut socket, &mut state)?;
        if !merged {
            continue;
        }
        if let Some(quotes_obj) = state.get("quotes").and_then(Value::as_object) {
            for symbol in symbols {
                if let Some(q) = quotes_obj.get(symbol)
                    && let Some(parsed) = parse_quote_entry(q)
                {
                    out.insert(symbol.clone(), parsed);
                }
            }
        }
        if out.len() >= symbols.len() {
            break;
        }
        let _ = peek_message(&mut socket);
    }
    socket.close();
    Ok(out)
}

pub fn ins_query_catalog() -> Result<Vec<FuturesAsset>, ProviderError> {
    let mut socket = connect_md_socket()?;
    send_json(
        &mut socket,
        &json!({
            "aid": "ins_query",
            "query_id": INS_QUERY_ID,
            "query": INS_GRAPHQL_QUERY,
        }),
    )?;
    peek_message(&mut socket)?;

    let mut state = json!({});
    let start = Instant::now();
    while start.elapsed() < REQUEST_DEADLINE {
        let merged = read_and_merge_pack(&mut socket, &mut state)?;
        if merged {
            if let Some(list) = state
                .pointer(&format!("/symbols/{INS_QUERY_ID}/result/multi_symbol_info"))
                .and_then(Value::as_array)
            {
                let assets = parse_catalog_nodes(list);
                let _ = send_json(
                    &mut socket,
                    &json!({
                        "aid": "ins_query",
                        "query_id": INS_QUERY_ID,
                        "query": ""
                    }),
                );
                socket.close();
                return Ok(assets);
            }
            peek_message(&mut socket)?;
        }
    }
    Err(refused("Timed out loading futures contract catalog from TqSdk"))
}

