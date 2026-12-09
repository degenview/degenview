//! Live candle and watchlist spot streaming over cTrader Open API's persistent multiplexed
//! connection (`ProtoOASubscribeSpotsReq` + `ProtoOASubscribeLiveTrendbarReq` -> `ProtoOASpotEvent`).

use super::wire::{decode_live_trendbar, period_name, scale_unsigned_price};
use super::{CTrader, CachedSpot};
use crate::ports::ctrader::CTraderSubscription;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{
    CandleRunner, CandleSockets, CandleStream, CustomQuoteStream, QuoteStream, StreamTick,
    TickParser,
};
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::CTrader)];

#[derive(Clone)]
struct SubscribedSymbol {
    name: String,
    digits: Option<u8>,
}

impl CTrader {
    fn resolve_many(
        &self,
        login: &degenview_market_core::market::ctrader::CTraderCredentials,
        symbols: &[VenueSymbol],
    ) -> HashMap<i64, SubscribedSymbol> {
        let mut by_id = HashMap::new();
        let Ok(account_id) = self.resolve_account(login) else {
            return by_id;
        };
        let Ok(list) = self.symbols(login) else {
            return by_id;
        };
        let mut ids = Vec::new();
        let mut names = HashMap::new();
        for sym in symbols {
            let target = sym.as_str();
            if let Some(entry) = list.iter().find(|e| e.name.eq_ignore_ascii_case(target)) {
                ids.push(entry.symbol_id);
                names.insert(entry.symbol_id, entry.name.clone());
            }
        }
        let digits_map = self
            .ensure_digits(login, account_id, &ids)
            .unwrap_or_default();
        for (id, name) in names {
            by_id.insert(
                id,
                SubscribedSymbol {
                    name,
                    digits: digits_map.get(&id).copied(),
                },
            );
        }
        by_id
    }
}

impl CandleStream for CTrader {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, _: &[VenueSymbol], _: Timeframe) -> Option<CandleSockets> {
        // cTrader uses `custom_feed` via `CTraderPort` so AppAuth -> AccountAuth -> Subscribe runs
        // sequentially on the shared persistent connection.
        None
    }

    fn custom_feed(
        &self,
        _: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleRunner> {
        let period = period_name(base)?;
        let login = self.login().ok()?;
        let by_id = self.resolve_many(&login, symbols);
        if by_id.is_empty() {
            return None;
        }
        let specs: Vec<CTraderSubscription> = by_id
            .keys()
            .map(|&symbol_id| CTraderSubscription::Trendbars { symbol_id, period })
            .collect();
        let port = self.port.clone();
        let live_bars = self.live_bars.clone();
        let clock = self.clock.clone();
        let env = login.environment;
        Some(Box::new(move |shutdown, mut emit| {
            let (run, _retarget) = port.open_stream(&login, specs);
            let mut last_bid: HashMap<i64, u64> = HashMap::new();
            run(
                shutdown,
                Box::new(move |event| {
                    let Some(meta) = by_id.get(&event.symbol_id) else {
                        return true;
                    };
                    if let Some(bid) = event.bid {
                        last_bid.insert(event.symbol_id, bid);
                    }
                    let spot_price_raw = event
                        .bid
                        .or_else(|| last_bid.get(&event.symbol_id).copied())
                        .or(event.ask);
                    let cached_at_ms = clock.now_ms();
                    for raw_bar in &event.trendbars {
                        if let Some(kline) =
                            decode_live_trendbar(raw_bar, spot_price_raw, base, meta.digits)
                        {
                            live_bars.put(env, event.symbol_id, base, kline.clone(), cached_at_ms);
                            emit(meta.name.clone(), kline);
                        }
                    }
                    true
                }),
            );
        }))
    }
}

fn empty_ticks(_: &str) -> Vec<StreamTick> {
    Vec::new()
}

impl QuoteStream for CTrader {
    fn open(&self, _: &[VenueSymbol]) -> (Session, TickParser) {
        (
            Session {
                url: String::new(),
                host: String::new(),
                port: 0,
                subscribe: Vec::new(),
                max_data_silence: Duration::from_secs(60),
                keepalive: Keepalive::Frame,
            },
            empty_ticks,
        )
    }

    fn custom(&self, products: &[VenueSymbol]) -> Option<CustomQuoteStream> {
        let login = self.login().ok()?;
        let initial_map = self.resolve_many(&login, products);
        let initial_specs: Vec<CTraderSubscription> = initial_map
            .keys()
            .map(|&symbol_id| CTraderSubscription::Spots { symbol_id })
            .collect();
        let map = Arc::new(Mutex::new(initial_map));
        let (run_port, port_retarget) = self.port.open_stream(&login, initial_specs);

        let spots_cache = self.spots.clone();
        let clock = self.clock.clone();
        let env = login.environment;
        let map_for_stream = Arc::clone(&map);

        let run = Box::new(
            move |shutdown: &std::sync::atomic::AtomicBool,
                  mut emit: Box<dyn FnMut(StreamTick) -> bool + Send>| {
                run_port(
                    shutdown,
                    Box::new(move |event| {
                        let meta = { lock(&map_for_stream).get(&event.symbol_id).cloned() };
                        let Some(meta) = meta else {
                            return true;
                        };
                        let Some(raw_price) = event.bid.or(event.ask) else {
                            return true;
                        };
                        let price = scale_unsigned_price(raw_price, meta.digits);
                        if price <= 0.0 {
                            return true;
                        }
                        let previous_day_price = event
                            .session_close
                            .filter(|raw| *raw > 0)
                            .map(|raw| scale_unsigned_price(raw, meta.digits));
                        let now_ms = clock.now_ms();
                        let timestamp_ms = event.timestamp_ms.or(Some(now_ms));
                        spots_cache.put(
                            env,
                            &meta.name,
                            CachedSpot {
                                price,
                                previous_day_price,
                                timestamp_ms,
                                cached_at_ms: now_ms,
                            },
                        );
                        emit(StreamTick {
                            source: DataSource::CTrader,
                            product_id: meta.name,
                            quote: SourceQuote {
                                price,
                                previous_day_price,
                                volume_24h: None,
                                volume_kind: None,
                                timestamp_ms,
                                extended: None,
                                market_closed: false,
                                trade_time_unknown: false,
                            },
                        })
                    }),
                );
            },
        );

        let catalog = self.catalog.clone();
        let accounts = self.accounts.clone();
        let spots = self.spots.clone();
        let port = self.port.clone();
        let retarget_login = login.clone();
        let retarget = Box::new(move |next: &[VenueSymbol]| {
            let Some(list) = catalog.snapshot(&super::catalog::catalog_key(&retarget_login)) else {
                return false;
            };
            let mut next_map = HashMap::new();
            let mut specs = Vec::new();
            let mut missing_digits = Vec::new();
            for sym in next {
                if let Some(entry) = list
                    .iter()
                    .find(|e| e.name.eq_ignore_ascii_case(sym.as_str()))
                {
                    let digits = spots.digits(env, entry.symbol_id);
                    if digits.is_none() {
                        missing_digits.push(entry.symbol_id);
                    }
                    next_map.insert(
                        entry.symbol_id,
                        SubscribedSymbol {
                            name: entry.name.clone(),
                            digits,
                        },
                    );
                    specs.push(CTraderSubscription::Spots {
                        symbol_id: entry.symbol_id,
                    });
                }
            }
            if !missing_digits.is_empty()
                && let Some(account_id) = accounts.get(&retarget_login)
                && let Ok((res_type, payload)) = port.request(
                    &retarget_login,
                    super::wire::payload_type::SYMBOL_BY_ID_REQ,
                    serde_json::json!({
                        "ctidTraderAccountId": account_id,
                        "symbolId": missing_digits,
                    }),
                )
                && !super::wire::is_error_payload(res_type)
                && let Some(items) = payload.get("symbol").and_then(serde_json::Value::as_array)
            {
                for item in items {
                    if let (Some(id), Some(d)) = (
                        item.get("symbolId").and_then(super::wire::json_i64),
                        item.get("digits").and_then(super::wire::json_u64),
                    ) {
                        let d = d.min(8) as u8;
                        spots.set_digits(env, id, d);
                        if let Some(meta) = next_map.get_mut(&id) {
                            meta.digits = Some(d);
                        }
                    }
                }
            }
            *lock(&map) = next_map;
            port_retarget(specs)
        });

        Some(CustomQuoteStream { run, retarget })
    }
}
