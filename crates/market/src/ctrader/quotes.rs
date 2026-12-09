//! Watchlist quotes for cTrader: reads cached live ticks from `SpotCache` first, falls back
//! to latest M1 trendbars for unstreamed symbols, and fetches previous-day closes (`D1` / hourly)
//! in the background so quote rounds never stall.

use super::wire::{
    classify_error_payload, decode_trendbar, is_error_payload, payload_type, trendbars_request,
};
use super::{CTrader, CachedSpot};
use crate::error::{Asked, ProviderError};
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{Timeframe, VenueSymbol};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
/// Live spot ticks fresher than this are used directly without an RPC round trip.
const LIVE_SPOT_MAX_AGE_MS: i64 = 15_000;

#[derive(Default)]
pub(super) struct DayAgo {
    references: Arc<Mutex<DayAgoReferences>>,
    refreshing: Arc<AtomicBool>,
}

#[derive(Clone, Copy)]
struct DayAgoReference {
    hour: i64,
    price: Option<f64>,
}

#[derive(Default)]
pub(super) struct DayAgoReferences(HashMap<(CTraderEnvironment, VenueSymbol), DayAgoReference>);

impl DayAgoReferences {
    fn current(
        &self,
        env: CTraderEnvironment,
        instrument: &VenueSymbol,
        now: i64,
    ) -> Option<DayAgoReference> {
        self.0
            .get(&(env, instrument.clone()))
            .copied()
            .filter(|reference| reference.hour == day_ago_hour(now))
    }

    fn stale(
        &self,
        env: CTraderEnvironment,
        requests: &[QuoteRequest],
        now: i64,
    ) -> Vec<VenueSymbol> {
        requests
            .iter()
            .map(|req| req.symbol.clone())
            .filter(|symbol| self.current(env, symbol, now).is_none())
            .collect()
    }

    fn insert(&mut self, env: CTraderEnvironment, instrument: VenueSymbol, r: DayAgoReference) {
        self.0.insert((env, instrument), r);
    }
}

struct Refreshing(Arc<AtomicBool>);

impl Refreshing {
    fn claim(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| Self(Arc::clone(flag)))
    }
}

impl Drop for Refreshing {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn day_ago_hour(now: i64) -> i64 {
    (now - 24 * HOUR_MS).div_euclid(HOUR_MS) * HOUR_MS
}

impl QuoteSource for CTrader {
    fn batch_size(&self, _: Market) -> usize {
        50
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let login = self.login()?;
        let now = self.clock.now_ms();
        let env = login.environment;
        let mut quotes = HashMap::new();
        let mut rejected = HashSet::new();
        let mut need_day_ago = Vec::new();

        for req in requests {
            let sym = req.symbol.as_str();
            if let Some(spot) = self.spots.get(env, sym)
                && now - spot.cached_at_ms <= LIVE_SPOT_MAX_AGE_MS
            {
                quotes.insert(
                    sym.to_owned(),
                    SourceQuote {
                        price: spot.price,
                        previous_day_price: spot.previous_day_price,
                        volume_24h: None,
                        volume_kind: None,
                        timestamp_ms: spot.timestamp_ms,
                        extended: None,
                        market_closed: false,
                        trade_time_unknown: false,
                    },
                );
                if spot.previous_day_price.is_none() {
                    need_day_ago.push(req.symbol.clone());
                }
                continue;
            }

            match self.latest_close_quote(&login, sym, now) {
                Ok(Some(spot)) => {
                    self.spots.put(env, sym, spot);
                    quotes.insert(
                        sym.to_owned(),
                        SourceQuote {
                            price: spot.price,
                            previous_day_price: spot.previous_day_price,
                            volume_24h: None,
                            volume_kind: None,
                            timestamp_ms: spot.timestamp_ms,
                            extended: None,
                            market_closed: false,
                            trade_time_unknown: false,
                        },
                    );
                }
                Ok(None) => {}
                Err(error) if error.kind == crate::error::ErrorKind::UnknownSymbol => {
                    rejected.insert(sym.to_owned());
                }
                Err(error) => return Err(error),
            }
            need_day_ago.push(req.symbol.clone());
        }

        // Attach cached 24h references for any quote missing `previous_day_price`.
        let stale: Vec<VenueSymbol> = {
            let refs = lock(&self.day_ago.references);
            for (symbol, quote) in &mut quotes {
                if quote.previous_day_price.is_none() {
                    let vs = VenueSymbol::new(DataSource::CTrader, symbol);
                    if let Some(found) = refs.current(env, &vs, now) {
                        quote.previous_day_price = found.price;
                    }
                }
            }
            refs.stale(env, requests, now)
                .into_iter()
                .filter(|sym| need_day_ago.contains(sym))
                .collect()
        };

        let background = (!stale.is_empty())
            .then(|| {
                Refreshing::claim(&self.day_ago.refreshing).map(|claim| {
                    let venue_port = self.port.clone();
                    let catalog = self.catalog.clone();
                    let accounts = self.accounts.clone();
                    let spots = self.spots.clone();
                    let references = self.day_ago.references.clone();
                    let login = login.clone();
                    Background::new(move || {
                        let _claim = claim;
                        for symbol in stale {
                            let Some(price) = fetch_day_ago(
                                venue_port.as_ref(),
                                &catalog,
                                &accounts,
                                &spots,
                                &login,
                                symbol.as_str(),
                                now,
                            ) else {
                                continue;
                            };
                            lock(&references).insert(
                                env,
                                symbol,
                                DayAgoReference {
                                    hour: day_ago_hour(now),
                                    price: Some(price),
                                },
                            );
                        }
                    })
                })
            })
            .flatten();

        Ok(Fetched {
            outcome: Outcome {
                quotes,
                rejected,
                failed: Vec::new(),
                complete: true,
            },
            background,
        })
    }
}

impl CTrader {
    fn latest_close_quote(
        &self,
        login: &CTraderCredentials,
        symbol: &str,
        now_ms: i64,
    ) -> Result<Option<CachedSpot>, ProviderError> {
        let (account_id, symbol_id, digits) = self.resolve_symbol(login, symbol)?;
        let req = trendbars_request(
            account_id,
            symbol_id,
            "M1",
            (now_ms - 5 * DAY_MS).max(0),
            now_ms + 60_000,
            1,
        );
        let (res_type, payload) = self
            .port
            .request(login, payload_type::GET_TRENDBARS_REQ, req)?;
        if is_error_payload(res_type) {
            return Err(classify_error_payload(Asked::Markets, &payload));
        }
        let newest = payload
            .get("trendbar")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter()
                    .filter_map(|row| decode_trendbar(row, Timeframe::MINUTE_1, digits))
                    .max_by_key(|bar| bar.open_time)
            });
        Ok(newest.map(|bar| CachedSpot {
            price: bar.close,
            previous_day_price: None,
            timestamp_ms: Some(bar.open_time.min(now_ms)),
            cached_at_ms: now_ms,
        }))
    }
}

fn fetch_day_ago(
    port: &dyn super::super::ports::ctrader::CTraderPort,
    catalog: &super::super::catalog::Catalog<super::catalog::SymbolEntry>,
    accounts: &super::catalog::AccountCache,
    spots: &super::SpotCache,
    login: &CTraderCredentials,
    symbol: &str,
    now_ms: i64,
) -> Option<f64> {
    let account_id = accounts.get(login)?;
    let list = catalog.snapshot(&super::catalog::catalog_key(login))?;
    let target = DataSource::CTrader.display_symbol(symbol);
    let entry = list.iter().find(|e| e.name.eq_ignore_ascii_case(&target))?;
    let digits = spots.digits(login.environment, entry.symbol_id);
    let hour = day_ago_hour(now_ms);
    let req = trendbars_request(
        account_id,
        entry.symbol_id,
        "H1",
        (hour - 2 * DAY_MS).max(0),
        hour + HOUR_MS,
        1,
    );
    let (res_type, payload) = port
        .request(login, payload_type::GET_TRENDBARS_REQ, req)
        .ok()?;
    if is_error_payload(res_type) {
        return None;
    }
    let bar = payload
        .get("trendbar")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|row| decode_trendbar(row, Timeframe::HOUR_1, digits))
        .find(|bar| bar.open_time == hour)?;
    Some(bar.open)
}
