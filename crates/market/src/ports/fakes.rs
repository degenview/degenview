//! Stand-ins for the ports, so a venue's tests run on recorded answers: no network, no Keychain,
//! no disk (the lookup cache and the archive are in memory), and a clock that stands still.

use super::archive::{CandleArchive, Coverage, Error as ArchiveError, Merge, Series};
use super::cache::{CacheStore, Cached};
use super::clock::Clock;
use super::context::MarketContext;
use super::credentials::{AlpacaAuth, Credentials};
use super::diagnostics::Diagnostics;
use super::dxlink::{self, Connection, DxLink};
use super::gateway::{self, Bar, BarsRequest, Gateway, OptionMark, Price, Share};
use super::http::{Answer, Error, Http, Pace, Request, Retry};
use super::ledger::RequestLedger;
use super::legs::Legs;
use super::series::SeriesLibrary;
use super::socket::{Question, Socket};
use super::terminal::{self, Terminal, TerminalSymbol, Tick};
use crate::catalog::registry::Registry;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, Span};
use crate::venue::socket::Session;
use degenview_data_core::{MemoryStore, ObservationStore, StoreError, SymbolDefinition};
use degenview_market_core::VenueSymbol;
use degenview_market_core::lock::lock;
use degenview_market_core::market::oanda::OandaCredentials;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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
    /// How many threads ran what [`Http::inherit`] gave them.
    inherited: Arc<AtomicUsize>,
    /// The files [`Http::get_bytes`] finds, by a fragment of their address.
    files: Mutex<Vec<(String, Vec<u8>)>>,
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

    /// Drops every reply still recorded, so that each later request goes unanswered.
    pub fn forget(&self) {
        lock(&self.routes).clear();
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

    /// Every file whose address ends in `name` is `bytes`; any other is not there.
    pub fn file(&self, name: &str, bytes: Vec<u8>) -> &Self {
        lock(&self.files).push((name.to_owned(), bytes));
        self
    }

    pub fn sent(&self) -> Vec<Sent> {
        lock(&self.sent).clone()
    }

    pub fn urls(&self) -> Vec<String> {
        self.sent().into_iter().map(|sent| sent.url).collect()
    }

    pub fn inherited(&self) -> usize {
        self.inherited.load(Ordering::SeqCst)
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

    fn get_bytes(&self, request: &Request<'_>) -> Result<Vec<u8>, Error> {
        lock(&self.sent).push(Sent {
            url: request.url.to_owned(),
            headers: Vec::new(),
            retry: request.retry,
            max_body_bytes: request.max_body_bytes,
            pace: request.pace,
            body: None,
        });
        lock(&self.files)
            .iter()
            .find(|(name, _)| request.url.ends_with(name))
            .map(|(_, bytes)| bytes.clone())
            .ok_or(Error::Status(404))
    }

    fn get_raw(&self, request: &Request<'_>) -> Result<Answer, Error> {
        self.answer(request, None)
    }

    fn post_json(&self, request: &Request<'_>, body: &str) -> Result<Answer, Error> {
        self.answer(request, Some(body))
    }

    fn inherit(&self) -> Box<dyn Fn() + Send + Sync> {
        let inherited = Arc::clone(&self.inherited);
        Box::new(move || {
            inherited.fetch_add(1, Ordering::SeqCst);
        })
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
    alpaca: Mutex<Option<AlpacaAuth>>,
    oanda: Mutex<Option<OandaCredentials>>,
    cmc: Mutex<Option<String>>,
    tiingo: Mutex<Option<String>>,
    twelvedata: Mutex<Option<String>>,
    bitpanda: Mutex<Option<String>>,
    alpaca_lookups: AtomicUsize,
    alpaca_changes: AtomicUsize,
    alpaca_found_by_reading: AtomicBool,
    oanda_lookups: AtomicUsize,
    cmc_lookups: AtomicUsize,
}

impl FakeCredentials {
    pub fn save_alpaca(&self, key_id: &str, secret_key: &str) {
        *lock(&self.alpaca) = Some(AlpacaAuth::keys(key_id, secret_key));
        self.alpaca_changes.fetch_add(1, Ordering::SeqCst);
    }

    /// The saved login moves the stamp when first read, as the app's does.
    pub fn find_alpaca_by_reading(&self) {
        self.alpaca_found_by_reading.store(true, Ordering::SeqCst);
    }

    /// The user signed in with Alpaca instead of saving keys.
    pub fn save_alpaca_token(&self, access_token: &str) {
        *lock(&self.alpaca) = Some(AlpacaAuth::token(access_token));
        self.alpaca_changes.fetch_add(1, Ordering::SeqCst);
    }

    /// The user removed the keys or signed out.
    pub fn forget_alpaca(&self) {
        *lock(&self.alpaca) = None;
        self.alpaca_changes.fetch_add(1, Ordering::SeqCst);
    }

    pub fn save_oanda(&self, login: OandaCredentials) {
        *lock(&self.oanda) = Some(login);
    }

    pub fn save_bitpanda(&self, key: &str) {
        *lock(&self.bitpanda) = Some(key.to_owned());
    }

    pub fn save_twelvedata(&self, key: &str) {
        *lock(&self.twelvedata) = Some(key.to_owned());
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

    pub fn cmc_lookups(&self) -> usize {
        self.cmc_lookups.load(Ordering::SeqCst)
    }
}

impl Credentials for FakeCredentials {
    fn alpaca(&self) -> Option<AlpacaAuth> {
        self.alpaca_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.alpaca).clone()
    }

    /// No counter: this is a cheap question the engine asks when it starts, not a secret read.
    fn alpaca_configured(&self) -> bool {
        lock(&self.alpaca).is_some()
    }

    fn alpaca_login_stamp(&self) -> u64 {
        let found = self.alpaca_found_by_reading.load(Ordering::SeqCst)
            && self.alpaca_lookups.load(Ordering::SeqCst) > 0;
        self.alpaca_changes.load(Ordering::SeqCst) as u64 + u64::from(found)
    }

    fn oanda(&self) -> Option<OandaCredentials> {
        self.oanda_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.oanda).clone()
    }

    fn cmc(&self) -> Option<String> {
        self.cmc_lookups.fetch_add(1, Ordering::SeqCst);
        lock(&self.cmc).clone()
    }

    fn bitpanda(&self) -> Option<String> {
        lock(&self.bitpanda).clone()
    }

    fn tiingo(&self) -> Option<String> {
        lock(&self.tiingo).clone()
    }

    fn twelvedata(&self) -> Option<String> {
        lock(&self.twelvedata).clone()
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

/// A question as the venue put it to a socket.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub url: String,
    pub message: Value,
    pub pace: Option<Pace>,
}

/// Answers questions in the order the answers were given. A question nothing is left for fails
/// like a dropped connection.
#[derive(Default)]
pub struct FakeSocket {
    replies: Mutex<VecDeque<Result<String, Error>>>,
    asked: Mutex<Vec<Asked>>,
}

impl FakeSocket {
    /// The next question is answered `body`.
    pub fn answer(&self, body: &str) -> &Self {
        lock(&self.replies).push_back(Ok(body.to_owned()));
        self
    }

    /// The next question fails with `error`.
    pub fn fail(&self, error: Error) -> &Self {
        lock(&self.replies).push_back(Err(error));
        self
    }

    pub fn asked(&self) -> Vec<Asked> {
        lock(&self.asked).clone()
    }
}

impl Socket for FakeSocket {
    fn ask(&self, question: &Question<'_>) -> Result<String, Error> {
        lock(&self.asked).push(Asked {
            url: question.url.to_owned(),
            message: serde_json::from_str(question.message).unwrap_or(Value::Null),
            pace: question.pace,
        });
        lock(&self.replies)
            .pop_front()
            .unwrap_or_else(|| Err(Error::Network("no answer left".to_owned())))
    }
}

/// A request as the venue put it to the gateway, in the words of the port.
#[derive(Clone, Debug, PartialEq)]
pub enum GatewayAsked {
    Bars {
        ticker: String,
        length: degenview_market_core::Timeframe,
        before_ms: Option<i64>,
        count: usize,
    },
    Search(String),
    Prices(Vec<String>),
}

/// The options `FakeGateway` lists, the same for every share.
#[derive(Default)]
struct FakeOptions {
    expiries: Vec<i64>,
    contracts: Vec<String>,
    marks: Vec<OptionMark>,
    only: Option<String>,
}

/// What a test makes of one request for bars.
type Serve = Box<dyn Fn(&BarsRequest<'_>) -> Result<Vec<Bar>, gateway::Error> + Send + Sync>;

/// The program on this computer, answering what it was told to in the order it was told, each kind
/// of question from its own list. A question nothing is left for fails like a program that is
/// not running.
#[derive(Default)]
pub struct FakeGateway {
    bars: Mutex<VecDeque<Result<Vec<Bar>, gateway::Error>>>,
    shares: Mutex<VecDeque<Result<Vec<Share>, gateway::Error>>>,
    prices: Mutex<VecDeque<Result<Vec<Price>, gateway::Error>>>,
    asked: Mutex<Vec<GatewayAsked>>,
    /// The option contracts listed and their marks; none until given.
    options: Mutex<FakeOptions>,
    /// The contract months of each futures root; a root not given has none.
    futures:
        Mutex<std::collections::HashMap<String, Vec<degenview_market_core::market::cme::Listed>>>,
    /// Answers every request for bars in place of the queue.
    serve: Mutex<Option<Serve>>,
    /// What the next checks of the connection say; reachable while none is given.
    checks: Mutex<VecDeque<Result<(), gateway::Error>>>,
}

impl FakeGateway {
    /// The next check of the connection fails with `error`.
    pub fn fail_check(&self, error: gateway::Error) -> &Self {
        lock(&self.checks).push_back(Err(error));
        self
    }

    /// The next request for bars is answered `bars`.
    pub fn answer_bars(&self, bars: Vec<Bar>) -> &Self {
        lock(&self.bars).push_back(Ok(bars));
        self
    }

    /// Every request for bars from here on is answered by `serve`.
    pub fn serve_bars(
        &self,
        serve: impl Fn(&BarsRequest<'_>) -> Result<Vec<Bar>, gateway::Error> + Send + Sync + 'static,
    ) -> &Self {
        *lock(&self.serve) = Some(Box::new(serve));
        self
    }

    /// The next request for bars fails with `error`.
    pub fn fail_bars(&self, error: gateway::Error) -> &Self {
        lock(&self.bars).push_back(Err(error));
        self
    }

    /// The next search lists `shares`.
    pub fn answer_shares(&self, shares: Vec<Share>) -> &Self {
        lock(&self.shares).push_back(Ok(shares));
        self
    }

    /// The next search fails with `error`.
    pub fn fail_shares(&self, error: gateway::Error) -> &Self {
        lock(&self.shares).push_back(Err(error));
        self
    }

    /// The next request for prices is answered `prices`.
    pub fn answer_prices(&self, prices: Vec<Price>) -> &Self {
        lock(&self.prices).push_back(Ok(prices));
        self
    }

    /// The next request for prices fails with `error`.
    pub fn fail_prices(&self, error: gateway::Error) -> &Self {
        lock(&self.prices).push_back(Err(error));
        self
    }

    /// The months of the futures `root` from here on.
    pub fn list_futures(
        &self,
        root: &str,
        months: Vec<degenview_market_core::market::cme::Listed>,
    ) -> &Self {
        lock(&self.futures).insert(root.to_owned(), months);
        self
    }

    /// Only `ticker` has options from here on; any other share is one the program does not know.
    pub fn list_options_only_for(&self, ticker: &str) -> &Self {
        lock(&self.options).only = Some(ticker.to_owned());
        self
    }

    /// What every share's options are from here on.
    pub fn list_options(
        &self,
        expiries: Vec<i64>,
        contracts: &[&str],
        marks: Vec<OptionMark>,
    ) -> &Self {
        *lock(&self.options) = FakeOptions {
            expiries,
            contracts: contracts
                .iter()
                .map(|symbol| (*symbol).to_owned())
                .collect(),
            marks,
            only: None,
        };
        self
    }

    pub fn asked(&self) -> Vec<GatewayAsked> {
        lock(&self.asked).clone()
    }

    fn next<T>(queue: &Mutex<VecDeque<Result<T, gateway::Error>>>) -> Result<T, gateway::Error> {
        lock(queue)
            .pop_front()
            .unwrap_or_else(|| Err(gateway::Error::NotRunning("no answer left".to_owned())))
    }
}

impl Gateway for FakeGateway {
    fn check(&self) -> Result<(), gateway::Error> {
        lock(&self.checks).pop_front().unwrap_or(Ok(()))
    }

    fn bars(&self, request: &BarsRequest<'_>) -> Result<Vec<Bar>, gateway::Error> {
        lock(&self.asked).push(GatewayAsked::Bars {
            ticker: request.ticker.to_owned(),
            length: request.length,
            before_ms: request.before_ms,
            count: request.count,
        });
        if let Some(serve) = lock(&self.serve).as_ref() {
            return serve(request);
        }
        Self::next(&self.bars)
    }

    fn search(&self, pattern: &str) -> Result<Vec<Share>, gateway::Error> {
        lock(&self.asked).push(GatewayAsked::Search(pattern.to_owned()));
        Self::next(&self.shares)
    }

    fn futures(
        &self,
        root: &str,
    ) -> Result<Vec<degenview_market_core::market::cme::Listed>, gateway::Error> {
        Ok(lock(&self.futures).get(root).cloned().unwrap_or_default())
    }

    fn prices(&self, tickers: &[&str]) -> Result<Vec<Price>, gateway::Error> {
        lock(&self.asked).push(GatewayAsked::Prices(
            tickers.iter().map(|ticker| (*ticker).to_owned()).collect(),
        ));
        Self::next(&self.prices)
    }

    fn option_expiries(&self, ticker: &str) -> Result<Vec<i64>, gateway::Error> {
        let options = lock(&self.options);
        if options.only.as_deref().is_some_and(|only| only != ticker) {
            return Err(gateway::Error::Refused {
                code: 200,
                message: "No security definition has been found".to_owned(),
            });
        }
        Ok(options.expiries.clone())
    }

    fn option_contracts(
        &self,
        _ticker: &str,
        _expiry_day: i64,
    ) -> Result<Vec<String>, gateway::Error> {
        Ok(lock(&self.options).contracts.clone())
    }

    fn option_marks(&self, symbols: &[&str]) -> Result<Vec<OptionMark>, gateway::Error> {
        Ok(lock(&self.options)
            .marks
            .iter()
            .filter(|mark| symbols.contains(&mark.symbol.as_str()))
            .cloned()
            .collect())
    }
}

/// The ports as fakes, and the context a venue is built from.
pub struct Rig {
    pub http: Arc<FakeHttp>,
    pub socket: Arc<FakeSocket>,
    pub gateway: Arc<FakeGateway>,
    pub clock: Arc<FixedClock>,
    pub credentials: Arc<FakeCredentials>,
    pub cache: Arc<MemoryCache>,
    pub archive: Arc<MemoryArchive>,
    pub ledger: Arc<MemoryLedger>,
    pub diagnostics: Arc<MemoryDiagnostics>,
    pub catalogs: Arc<Registry>,
    pub legs: Arc<FakeLegs>,
    pub series: Arc<MemorySeries>,
    pub terminal: Arc<FakeTerminal>,
    pub dxlink: Arc<FakeDxLink>,
}

impl Default for Rig {
    fn default() -> Self {
        let clock = Arc::new(FixedClock::at(Self::NOON));
        Self {
            http: Arc::default(),
            socket: Arc::default(),
            gateway: Arc::default(),
            cache: Arc::new(MemoryCache::new(Arc::clone(&clock))),
            clock,
            credentials: Arc::default(),
            archive: Arc::default(),
            ledger: Arc::default(),
            diagnostics: Arc::default(),
            catalogs: Arc::default(),
            legs: Arc::default(),
            series: Arc::default(),
            terminal: Arc::default(),
            dxlink: Arc::default(),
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
            socket: self.socket.clone(),
            gateway: self.gateway.clone(),
            clock: self.clock.clone(),
            credentials: self.credentials.clone(),
            cache: self.cache.clone(),
            archive: self.archive.clone(),
            ledger: self.ledger.clone(),
            diagnostics: self.diagnostics.clone(),
            catalogs: self.catalogs.clone(),
            legs: self.legs.clone(),
            series: self.series.clone(),
            terminal: self.terminal.clone(),
            dxlink: self.dxlink.clone(),
        }
    }
}

/// dxFeed answering the messages set by the test, to every conversation; the demo until a
/// connection says otherwise.
#[derive(Default)]
pub struct FakeDxLink {
    pub off: Mutex<bool>,
    pub token: Mutex<Option<String>>,
    pub answers: Mutex<Vec<String>>,
    /// What each conversation sent, its held messages after the others.
    pub sent: Mutex<Vec<Vec<String>>>,
}

impl DxLink for FakeDxLink {
    fn available(&self) -> bool {
        !*lock(&self.off)
    }

    fn stamp(&self) -> u64 {
        0
    }

    fn connection(&self) -> Result<Connection, dxlink::Error> {
        if *lock(&self.off) {
            return Err(dxlink::Error::Off);
        }
        Ok(Connection {
            url: "wss://dxlink.test/ws".to_owned(),
            host: "dxlink.test".to_owned(),
            port: 443,
            token: lock(&self.token).clone(),
        })
    }

    fn converse(
        &self,
        session: &Session,
        _: Duration,
        hear: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), dxlink::Error> {
        let mut sent = session.subscribe.clone();
        sent.extend(session.after.iter().flat_map(|gate| gate.then.clone()));
        lock(&self.sent).push(sent);
        if lock(&self.answers).iter().any(|answer| hear(answer)) {
            Ok(())
        } else {
            Err(dxlink::Error::Silent)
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

/// The user's series in memory.
#[derive(Default)]
pub struct MemorySeries {
    definitions: Mutex<Vec<SymbolDefinition>>,
    store: Arc<MemoryStore>,
}

impl MemorySeries {
    pub fn add(&self, definition: SymbolDefinition) {
        lock(&self.definitions).push(definition);
    }

    /// Where their observations are, for a test to put some in.
    pub fn store(&self) -> &MemoryStore {
        &self.store
    }
}

impl SeriesLibrary for MemorySeries {
    fn definitions(&self) -> Arc<[SymbolDefinition]> {
        lock(&self.definitions).clone().into()
    }

    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError> {
        Ok(self.store.clone())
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
    own: Mutex<HashMap<String, Vec<SourceQuote>>>,
}

impl FakeLegs {
    /// What the user's series `symbol` says it holds newest: each of `quotes` once, the last
    /// from then on.
    pub fn answer_own(&self, symbol: &str, quotes: Vec<SourceQuote>) {
        lock(&self.own).insert(symbol.to_owned(), quotes);
    }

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
    fn own_quote(&self, symbol: &VenueSymbol) -> Result<Option<SourceQuote>, ProviderError> {
        let mut own = lock(&self.own);
        let Some(quotes) = own.get_mut(symbol.as_str()) else {
            return Ok(None);
        };
        Ok(if quotes.len() > 1 {
            Some(quotes.remove(0))
        } else {
            quotes.first().cloned()
        })
    }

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

/// A terminal of bars set by the test, and what was asked of it.
#[derive(Default)]
pub struct FakeTerminal {
    pub symbols: Mutex<Vec<TerminalSymbol>>,
    pub bars: Mutex<HashMap<(String, Timeframe), Vec<Kline>>>,
    pub ticks: Mutex<HashMap<String, Tick>>,
    pub watched: Mutex<HashSet<String>>,
    /// Every read of bars: the symbol, the period and how many were asked for.
    pub asked: Mutex<Vec<(String, Timeframe, usize)>>,
    /// What every call answers instead, while set.
    pub failure: Mutex<Option<terminal::Error>>,
}

impl FakeTerminal {
    pub fn holds(&self, symbol: &str, period: Timeframe, bars: Vec<Kline>) {
        lock(&self.bars).insert((symbol.to_owned(), period), bars);
    }

    fn check(&self) -> Result<(), terminal::Error> {
        lock(&self.failure).clone().map_or(Ok(()), Err)
    }

    fn read(
        &self,
        symbol: &str,
        period: Timeframe,
        before_ms: i64,
        count: usize,
    ) -> Result<Vec<Kline>, terminal::Error> {
        self.check()?;
        lock(&self.asked).push((symbol.to_owned(), period, count));
        let bars = lock(&self.bars);
        let held = bars
            .get(&(symbol.to_owned(), period))
            .map_or(&[][..], Vec::as_slice);
        let end = held.partition_point(|bar| bar.open_time < before_ms);
        Ok(held[end.saturating_sub(count)..end].to_vec())
    }
}

impl Terminal for FakeTerminal {
    fn symbols(&self) -> Result<Arc<Vec<TerminalSymbol>>, terminal::Error> {
        self.check()?;
        Ok(Arc::new(lock(&self.symbols).clone()))
    }

    fn newest(
        &self,
        symbol: &str,
        period: Timeframe,
        count: usize,
    ) -> Result<Vec<Kline>, terminal::Error> {
        self.read(symbol, period, i64::MAX, count)
    }

    fn before(
        &self,
        symbol: &str,
        period: Timeframe,
        before_ms: i64,
        count: usize,
    ) -> Result<Vec<Kline>, terminal::Error> {
        self.read(symbol, period, before_ms, count)
    }

    fn tick(&self, symbol: &str) -> Result<Option<Tick>, terminal::Error> {
        self.check()?;
        lock(&self.ticks)
            .get(symbol)
            .copied()
            .map(Some)
            .ok_or(terminal::Error::UnknownSymbol)
    }

    fn watches(&self, symbol: &str) -> bool {
        lock(&self.watched).contains(symbol)
    }
}
