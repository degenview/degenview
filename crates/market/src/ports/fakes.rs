//! Stand-ins for the ports, so a venue's tests run on recorded answers: no network, no Keychain,
//! no disk (the lookup cache and the archive are in memory), and a clock that stands still.

use super::archive::{CandleArchive, Coverage, Error as ArchiveError, Merge, Series};
use super::cache::{CacheStore, Cached};
use super::clock::Clock;
use super::context::MarketContext;
use super::credentials::Credentials;
use super::diagnostics::Diagnostics;
use super::http::{Answer, Error, Http, Pace, Request, Retry};
use super::ledger::RequestLedger;
use super::legs::Legs;
use super::socket::{Sockets, TextSocket};
use crate::catalog::registry::Registry;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, Span};
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::market::oanda::OandaCredentials;
use degenview_market_core::{DataSource, Kline};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// A request as the venue made it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sent {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub retry: Retry,
    pub max_body_bytes: Option<u64>,
    pub pace: Option<Pace>,
    /// What a POST carried; `None` for a GET.
    pub body: Option<String>,
}

struct Route {
    fragment: String,
    replies: VecDeque<Result<Answer, Error>>,
}

/// Answers by what the address contains. A route is tried in the order it was added, and each
/// reply is given once: a request nothing is left for fails like a dropped connection, and shows
/// in [`Self::urls`].
#[derive(Default)]
pub struct FakeHttp {
    routes: Mutex<Vec<Route>>,
    sent: Mutex<Vec<Sent>>,
}

impl FakeHttp {
    /// The next request whose address contains `fragment` is answered `body`.
    pub fn on(&self, fragment: &str, body: &str) -> &Self {
        self.on_raw(fragment, 200, body, &[])
    }

    /// The next request whose address contains `fragment` is answered with `status`, `body` and
    /// these `Set-Cookie` values. [`Http::get`] reads a status from 400 up as a failure, as the
    /// transport does; [`Http::get_raw`] gives the answer as it is.
    pub fn on_raw(&self, fragment: &str, status: u16, body: &str, set_cookies: &[&str]) -> &Self {
        self.reply(
            fragment,
            Ok(Answer {
                status,
                body: body.to_owned(),
                set_cookies: set_cookies
                    .iter()
                    .map(|&cookie| cookie.to_owned())
                    .collect(),
            }),
        )
    }

    /// The next request whose address contains `fragment` fails with `error`.
    pub fn fail(&self, fragment: &str, error: Error) -> &Self {
        self.reply(fragment, Err(error))
    }

    fn reply(&self, fragment: &str, reply: Result<Answer, Error>) -> &Self {
        let mut routes = lock(&self.routes);
        match routes.iter_mut().find(|route| route.fragment == fragment) {
            Some(route) => route.replies.push_back(reply),
            None => routes.push(Route {
                fragment: fragment.to_owned(),
                replies: VecDeque::from([reply]),
            }),
        }
        self
    }

    pub fn sent(&self) -> Vec<Sent> {
        lock(&self.sent).clone()
    }

    pub fn urls(&self) -> Vec<String> {
        self.sent().into_iter().map(|sent| sent.url).collect()
    }
}

impl FakeHttp {
    fn answer(&self, request: &Request<'_>, body: Option<&str>) -> Result<Answer, Error> {
        lock(&self.sent).push(Sent {
            url: request.url.to_owned(),
            headers: request
                .headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            retry: request.retry,
            max_body_bytes: request.max_body_bytes,
            pace: request.pace,
            body: body.map(str::to_owned),
        });
        lock(&self.routes)
            .iter_mut()
            .filter(|route| request.url.contains(&route.fragment))
            .find_map(|route| route.replies.pop_front())
            .unwrap_or_else(|| {
                Err(Error::Network(format!(
                    "no reply recorded for {}",
                    request.url
                )))
            })
    }
}

impl Http for FakeHttp {
    fn get(&self, request: &Request<'_>) -> Result<String, Error> {
        let answer = self.answer(request, None)?;
        match answer.status {
            400.. => Err(Error::Status(answer.status)),
            _ => Ok(answer.body),
        }
    }

    fn get_raw(&self, request: &Request<'_>) -> Result<Answer, Error> {
        self.answer(request, None)
    }

    fn post_json(&self, request: &Request<'_>, body: &str) -> Result<Answer, Error> {
        self.answer(request, Some(body))
    }
}

/// A clock that stands where it was put.
pub struct FixedClock(AtomicI64);

impl FixedClock {
    pub fn at(now_ms: i64) -> Self {
        Self(AtomicI64::new(now_ms))
    }

    pub fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_millis() as i64, Ordering::SeqCst);
    }
}

impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The keys the user has saved, and how often a venue asked for each.
#[derive(Default)]
pub struct FakeCredentials {
    alpaca: Mutex<Option<(String, String)>>,
    oanda: Mutex<Option<OandaCredentials>>,
    ctrader: Mutex<Option<CTraderCredentials>>,
    cmc: Mutex<Option<String>>,
    tiingo: Mutex<Option<String>>,
    alpaca_lookups: AtomicUsize,
    oanda_lookups: AtomicUsize,
    ctrader_lookups: AtomicUsize,
    renewals: Mutex<Vec<(CTraderCredentials, CTraderCredentials)>>,
    cmc_lookups: AtomicUsize,
}

impl FakeCredentials {
    pub fn save_alpaca(&self, key_id: &str, secret_key: &str) {
        *lock(&self.alpaca) = Some((key_id.to_owned(), secret_key.to_owned()));
    }

    pub fn save_oanda(&self, login: OandaCredentials) {
        *lock(&self.oanda) = Some(login);
    }

    pub fn save_ctrader(&self, login: CTraderCredentials) {
        *lock(&self.ctrader) = Some(login);
    }

    pub fn save_tiingo(&self, token: &str) {
        *lock(&self.tiingo) = Some(token.to_owned());
    }

    pub fn save_cmc(&self, key: &str) {
        *lock(&self.cmc) = Some(key.to_owned());
    }

    pub fn alpaca_lookups(&self) -> usize {
        self.alpaca_lookups.load(Ordering::SeqCst)
    }

    pub fn oanda_lookups(&self) -> usize {
        self.oanda_lookups.load(Ordering::SeqCst)
    }

    pub fn ctrader_lookups(&self) -> usize {
        self.ctrader_lookups.load(Ordering::SeqCst)
    }

    /// Each cTrader login whose tokens were spent, with the one holding their replacements.
    pub fn renewals(&self) -> Vec<(CTraderCredentials, CTraderCredentials)> {
        lock(&self.renewals).clone()
    }

    pub fn cmc_lookups(&self) -> usize {
        self.cmc_lookups.load(Ordering::SeqCst)
    }
}

impl Credentials for FakeCredentials {
    fn alpaca(&self) -> Option<(String, String)> {
        self.alpaca_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.alpaca).clone()
    }

    fn oanda(&self) -> Option<OandaCredentials> {
        self.oanda_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.oanda).clone()
    }

    fn ctrader(&self) -> Option<CTraderCredentials> {
        self.ctrader_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.ctrader).clone()
    }

    fn renew_ctrader(&self, used: &CTraderCredentials, renewed: &CTraderCredentials) {
        lock(&self.renewals).push((used.clone(), renewed.clone()));
        let mut saved = lock(&self.ctrader);
        if saved
            .as_ref()
            .is_some_and(|saved| saved.refresh_token == used.refresh_token)
        {
            *saved = Some(renewed.clone());
        }
    }

    fn cmc(&self) -> Option<String> {
        self.cmc_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.cmc).clone()
    }

    fn tiingo(&self) -> Option<String> {
        lock(&self.tiingo).clone()
    }
}

/// A message as a venue sent it on a socket.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub payload_type: u32,
    pub payload: Value,
}

type Line = mpsc::Sender<Result<String, String>>;

#[derive(Default)]
struct Script {
    /// Answers given once each, in order, before the standing one.
    next: HashMap<u32, VecDeque<(u32, Value)>>,
    always: HashMap<u32, (u32, Value)>,
    sent: Vec<Said>,
    urls: Vec<String>,
    /// The newest connection.
    line: Option<Line>,
}

/// A server on the far side of every socket: it answers a JSON message
/// `{clientMsgId, payloadType, payload}` by its `payloadType`, echoing the id, and says whatever
/// a test pushes. A type with no answer recorded gets none.
#[derive(Clone, Default)]
pub struct FakeSockets {
    script: Arc<Mutex<Script>>,
}

impl FakeSockets {
    /// The next message of type `asked` is answered `payload`.
    pub fn on(&self, asked: u32, answered: u32, payload: Value) -> &Self {
        lock(&self.script)
            .next
            .entry(asked)
            .or_default()
            .push_back((answered, payload));
        self
    }

    /// Every message of type `asked` nothing else is recorded for is answered `payload`.
    pub fn always(&self, asked: u32, answered: u32, payload: Value) -> &Self {
        lock(&self.script).always.insert(asked, (answered, payload));
        self
    }

    /// Says `payload` unasked on the newest connection.
    pub fn push(&self, payload_type: u32, payload: Value) {
        if let Some(line) = &lock(&self.script).line {
            let text = serde_json::json!({ "payloadType": payload_type, "payload": payload });
            let _ = line.send(Ok(text.to_string()));
        }
    }

    /// Drops the newest connection.
    pub fn hang_up(&self) {
        if let Some(line) = lock(&self.script).line.take() {
            let _ = line.send(Err("hung up".to_owned()));
        }
    }

    pub fn sent(&self) -> Vec<Said> {
        lock(&self.script).sent.clone()
    }

    /// The messages of type `payload_type`, in the order they were sent.
    pub fn sent_of(&self, payload_type: u32) -> Vec<Value> {
        self.sent()
            .into_iter()
            .filter(|said| said.payload_type == payload_type)
            .map(|said| said.payload)
            .collect()
    }

    /// The addresses connected to.
    pub fn urls(&self) -> Vec<String> {
        lock(&self.script).urls.clone()
    }
}

struct FakeSocket {
    script: Arc<Mutex<Script>>,
    line: Line,
    heard: mpsc::Receiver<Result<String, String>>,
}

impl TextSocket for FakeSocket {
    fn send(&mut self, text: &str) -> Result<(), String> {
        let message: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let asked = message["payloadType"].as_u64().unwrap_or_default() as u32;
        let mut script = lock(&self.script);
        script.sent.push(Said {
            payload_type: asked,
            payload: message["payload"].clone(),
        });
        let answer = script
            .next
            .get_mut(&asked)
            .and_then(VecDeque::pop_front)
            .or_else(|| script.always.get(&asked).cloned());
        if let Some((payload_type, payload)) = answer {
            let text = serde_json::json!({
                "clientMsgId": message["clientMsgId"],
                "payloadType": payload_type,
                "payload": payload,
            });
            let _ = self.line.send(Ok(text.to_string()));
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<Option<String>, String> {
        match self.heard.recv_timeout(Duration::from_millis(2)) {
            Ok(heard) => heard.map(Some),
            Err(_) => Ok(None),
        }
    }
}

impl Sockets for FakeSockets {
    fn connect(&self, url: &str, _: &str, _: u16) -> Result<Box<dyn TextSocket>, String> {
        let (line, heard) = mpsc::channel();
        let mut script = lock(&self.script);
        script.urls.push(url.to_owned());
        script.line = Some(line.clone());
        Ok(Box::new(FakeSocket {
            script: Arc::clone(&self.script),
            line,
            heard,
        }))
    }
}

/// Lookups kept in memory, aged by the clock they are built with. Two catalogs over one of these
/// are a launch and a relaunch.
pub struct MemoryCache {
    clock: Arc<FixedClock>,
    entries: Mutex<HashMap<(String, String), (i64, Value)>>,
}

impl MemoryCache {
    pub fn new(clock: Arc<FixedClock>) -> Self {
        Self {
            clock,
            entries: Mutex::default(),
        }
    }
}

impl CacheStore for MemoryCache {
    fn get_value(&self, namespace: &str, key: &str, ttl: Duration) -> Option<Cached<Value>> {
        let (at_ms, value) = lock(&self.entries)
            .get(&(namespace.to_owned(), key.to_owned()))?
            .clone();
        let age = Duration::from_millis(
            self.clock
                .now_ms()
                .saturating_sub(at_ms)
                .max(0)
                .unsigned_abs(),
        );
        Some(Cached {
            value,
            age,
            fresh: age < ttl,
        })
    }

    fn put_value(&self, namespace: &str, key: &str, value: Value) {
        lock(&self.entries).insert(
            (namespace.to_owned(), key.to_owned()),
            (self.clock.now_ms(), value),
        );
    }
}

/// The four ports as fakes, and the context a venue is built from.
pub struct Rig {
    pub http: Arc<FakeHttp>,
    pub clock: Arc<FixedClock>,
    pub credentials: Arc<FakeCredentials>,
    pub sockets: Arc<FakeSockets>,
    pub cache: Arc<MemoryCache>,
    pub archive: Arc<MemoryArchive>,
    pub ledger: Arc<MemoryLedger>,
    pub diagnostics: Arc<MemoryDiagnostics>,
    pub catalogs: Arc<Registry>,
    pub legs: Arc<FakeLegs>,
}

impl Default for Rig {
    fn default() -> Self {
        let clock = Arc::new(FixedClock::at(Self::NOON));
        Self {
            http: Arc::default(),
            cache: Arc::new(MemoryCache::new(Arc::clone(&clock))),
            clock,
            credentials: Arc::default(),
            sockets: Arc::default(),
            archive: Arc::default(),
            ledger: Arc::default(),
            diagnostics: Arc::default(),
            catalogs: Arc::default(),
            legs: Arc::default(),
        }
    }
}

impl Rig {
    /// Noon UTC on 2026-11-16.
    pub const NOON: i64 = 1_794_830_400_000;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn context(&self) -> MarketContext {
        MarketContext {
            http: self.http.clone(),
            clock: self.clock.clone(),
            credentials: self.credentials.clone(),
            sockets: self.sockets.clone(),
            cache: self.cache.clone(),
            archive: self.archive.clone(),
            ledger: self.ledger.clone(),
            diagnostics: self.diagnostics.clone(),
            catalogs: self.catalogs.clone(),
            legs: self.legs.clone(),
        }
    }
}

/// An archive in memory: what a venue stored and downloaded, as the app's would keep it.
#[derive(Default)]
pub struct MemoryArchive {
    candles: Mutex<HashMap<Series, BTreeMap<i64, Kline>>>,
    coverage: Mutex<HashMap<Series, Coverage>>,
}

impl MemoryArchive {
    /// Empties it, as deleting the history does.
    pub fn clear(&self) {
        lock(&self.candles).clear();
        lock(&self.coverage).clear();
    }
}

impl CandleArchive for MemoryArchive {
    fn candles(
        &self,
        series: &Series,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ArchiveError> {
        let stored = lock(&self.candles);
        let Some(candles) = stored.get(series) else {
            return Ok(Vec::new());
        };
        let mut newest: Vec<Kline> = candles
            .range(start_ms..end_ms.max(start_ms))
            .rev()
            .take(max)
            .map(|(_, candle)| candle.clone())
            .collect();
        newest.reverse();
        Ok(newest)
    }

    fn store(
        &self,
        series: &Series,
        candles: &[Kline],
        downloaded: Option<Coverage>,
    ) -> Result<(), ArchiveError> {
        let mut stored = lock(&self.candles);
        let held = stored.entry(series.clone()).or_default();
        for candle in candles {
            held.insert(candle.open_time, candle.clone());
        }
        if let Some(span) = downloaded {
            let mut coverage = lock(&self.coverage);
            let joined = coverage.get(series).map_or(span, |held| held.joined(span));
            coverage.insert(series.clone(), joined);
        }
        Ok(())
    }

    fn merge(
        &self,
        series: &Series,
        open_time: i64,
        merge: &mut Merge<'_>,
    ) -> Result<(), ArchiveError> {
        let mut stored = lock(&self.candles);
        let held = stored.entry(series.clone()).or_default();
        let coverage = lock(&self.coverage).get(series).copied();
        if let Some(candle) = merge(held.get(&open_time), coverage) {
            held.insert(open_time, candle);
        }
        Ok(())
    }

    fn coverage(&self, series: &Series) -> Result<Option<Coverage>, ArchiveError> {
        Ok(lock(&self.coverage).get(series).copied())
    }
}

/// A ledger in memory.
#[derive(Default)]
pub struct MemoryLedger {
    downloads: Mutex<Vec<(DataSource, i64, usize)>>,
    requests: Mutex<Vec<(DataSource, i64)>>,
}

impl RequestLedger for MemoryLedger {
    fn record_request(&self, source: DataSource, at_ms: i64) -> Result<(), ArchiveError> {
        lock(&self.requests).push((source, at_ms));
        Ok(())
    }

    fn requests_since(&self, source: DataSource, since_ms: i64) -> Result<u64, ArchiveError> {
        Ok(lock(&self.requests)
            .iter()
            .filter(|(of, at)| *of == source && *at >= since_ms)
            .count() as u64)
    }

    fn record_download(
        &self,
        source: DataSource,
        at_ms: i64,
        candles: usize,
    ) -> Result<(), ArchiveError> {
        lock(&self.downloads).push((source, at_ms, candles));
        Ok(())
    }

    fn downloaded_since(&self, source: DataSource, since_ms: i64) -> Result<u64, ArchiveError> {
        Ok(lock(&self.downloads)
            .iter()
            .filter(|(of, at, _)| *of == source && *at >= since_ms)
            .map(|(_, _, candles)| *candles as u64)
            .sum())
    }
}

/// The lines venues noted, in memory.
#[derive(Default)]
pub struct MemoryDiagnostics {
    lines: Mutex<Vec<String>>,
}

impl MemoryDiagnostics {
    pub fn lines(&self) -> Vec<String> {
        lock(&self.lines).clone()
    }
}

impl Diagnostics for MemoryDiagnostics {
    fn note(&self, source: DataSource, line: &str) {
        lock(&self.lines).push(format!("{}: {line}", source.watchlist_slug()));
    }
}

/// Other venues' candles as a test gives them, by the leg's `SOURCE:SYMBOL`: of what is given,
/// the span asked for.
#[derive(Default)]
pub struct FakeLegs {
    answers: Mutex<HashMap<String, Result<Vec<Kline>, ProviderError>>>,
    asked: Mutex<Vec<String>>,
    ranges_fail: Mutex<HashMap<String, ProviderError>>,
    held_from: Mutex<HashMap<String, i64>>,
}

impl FakeLegs {
    /// Makes every request for a time range of `key` fail; its newest candles are still served.
    pub fn fail_ranges(&self, key: &str, error: ProviderError) {
        lock(&self.ranges_fail).insert(key.to_owned(), error);
    }

    /// The newest candles of `key` start at `start_ms`, as an archive still being downloaded
    /// has them; a time range reaches the rest.
    pub fn hold_from(&self, key: &str, start_ms: i64) {
        lock(&self.held_from).insert(key.to_owned(), start_ms);
    }

    pub fn answer(&self, key: &str, answer: Result<Vec<Kline>, ProviderError>) {
        lock(&self.answers).insert(key.to_owned(), answer);
    }

    /// Each request made, as `SOURCE:SYMBOL interval count`.
    pub fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }
}

impl Legs for FakeLegs {
    fn candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let source = request.symbol.source();
        let key = format!("{}:{}", source.watchlist_slug(), request.symbol.as_str());
        lock(&self.asked).push(format!(
            "{key} {} {}",
            request.timeframe.interval(),
            request.span.count()
        ));
        if matches!(request.span, Span::Between { .. })
            && let Some(error) = lock(&self.ranges_fail).get(&key)
        {
            return Err(error.clone());
        }
        let mut candles = lock(&self.answers)
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Err(ProviderError::new(source, ErrorKind::UnknownSymbol)))?;
        if let Span::Between {
            start_ms, end_ms, ..
        } = request.span
        {
            candles.retain(|candle| (start_ms..end_ms).contains(&candle.open_time));
        } else if let Some(&from) = lock(&self.held_from).get(&key) {
            candles.retain(|candle| candle.open_time >= from);
        }
        let excess = candles.len().saturating_sub(request.span.count());
        candles.drain(..excess);
        Ok(candles)
    }
}
