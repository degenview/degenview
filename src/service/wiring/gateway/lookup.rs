//! Searching shares and the latest prices.

use super::{TwsGateway, wire_error};
use degenview_market::ports::gateway::{Error, Price, Share};
use degenview_market_core::lock::lock;
use ibapi::contracts::{Contract, SecurityType};
use ibapi::market_data::realtime::TickTypes;
use ibapi::subscriptions::SubscriptionItem;
use std::time::{Duration, Instant};

/// The most shares of a search whose names are asked for.
const LISTED: usize = 12;
/// How long a price may take to arrive.
const PRICE_WITHIN: Duration = Duration::from_secs(3);

/// What the program says of a share besides where it trades.
#[derive(Clone)]
pub(super) struct Details {
    pub name: String,
    pub fund: bool,
}

pub(super) fn search(gateway: &TwsGateway, query: &str) -> Result<Vec<Share>, Error> {
    let found = gateway.call(|client| client.matching_symbols(query))?;
    let mut shares = Vec::new();
    for description in found {
        let contract = description.contract;
        if contract.security_type != Some(SecurityType::Stock) || contract.currency != "USD" {
            continue;
        }
        let ticker = contract.symbol.to_string();
        let details = details(gateway, &ticker, &contract);
        shares.push(Share {
            name: details
                .as_ref()
                .map(|details| details.name.clone())
                .unwrap_or_else(|| ticker.clone()),
            fund: details.as_ref().is_some_and(|details| details.fund),
            ticker,
            exchange: contract.primary_exchange.to_string(),
            currency: contract.currency.to_string(),
        });
        if shares.len() >= LISTED {
            break;
        }
    }
    Ok(shares)
}

/// The name and kind of a share, asked once and kept for the session.
fn details(gateway: &TwsGateway, ticker: &str, contract: &Contract) -> Option<Details> {
    let key = format!("{ticker}:{}", contract.primary_exchange);
    if let Some(held) = lock(&gateway.details).get(&key) {
        return Some(held.clone());
    }
    let found = gateway
        .call(|client| client.contract_details(contract).fetch())
        .ok()?;
    let first = found.first()?;
    let details = Details {
        name: first.long_name.clone(),
        fund: first.stock_type.eq_ignore_ascii_case("ETF"),
    };
    lock(&gateway.details).insert(key, details.clone());
    Some(details)
}

/// The last trade and the close before it of each share, one short stream each: a streamed price
/// is the one a person without a snapshot allowance is not charged for, and the one delayed data
/// answers.
pub(super) fn prices(gateway: &TwsGateway, tickers: &[&str]) -> Result<Vec<Price>, Error> {
    let client = gateway.client()?;
    let mut prices = Vec::new();
    // Start a bounded group before waiting for any one share. The round
    // otherwise takes one gateway round-trip (or timeout) per watchlist row.
    for batch in tickers.chunks(16) {
        let mut streams = Vec::with_capacity(batch.len());
        let mut failure = None;
        for &ticker in batch {
            match client
                .market_data(&super::bars::contract(ticker))
                .subscribe()
            {
                Ok(subscription) => streams.push((ticker, subscription)),
                Err(error) => {
                    failure = Some(wire_error(error, || gateway.address()));
                    break;
                }
            }
        }
        let asked = Instant::now();
        for (ticker, subscription) in streams {
            if let Some(price) = read_price(ticker, &subscription, asked) {
                prices.push(price);
            }
        }
        if let Some(error) = failure {
            if prices.is_empty() {
                return Err(error);
            }
            break;
        }
    }
    Ok(prices)
}

fn read_price(
    ticker: &str,
    subscription: &ibapi::client::blocking::Subscription<TickTypes>,
    asked: Instant,
) -> Option<Price> {
    let (mut last, mut close, mut at_ms) = (None, None, None);
    let mut delayed = false;
    loop {
        // The timestamp may follow both prices. A missing optional tick must
        // not cost the full timeout on every row of a watchlist.
        let mut wait = PRICE_WITHIN.saturating_sub(asked.elapsed());
        if last.is_some() && close.is_some() {
            if at_ms.is_some() {
                break;
            }
            wait = wait.min(Duration::from_millis(50));
        }
        // A quiet ticker may have used the whole deadline. Still read
        // the responses already queued for the remaining tickers.
        let item = subscription.try_next().or_else(|| {
            if wait.is_zero() {
                None
            } else {
                subscription.next_timeout(wait)
            }
        });
        match item {
            Some(Ok(SubscriptionItem::Data(tick))) => {
                use ibapi::contracts::tick_types::TickType;
                // The program sends a last price with the size of the trade, which the
                // client hands over as one item; the close comes alone.
                let (kind, price) = match tick {
                    TickTypes::MarketDataType(mode) => {
                        use ibapi::market_data::MarketDataType;
                        delayed = matches!(
                            mode,
                            MarketDataType::Delayed | MarketDataType::DelayedFrozen
                        );
                        continue;
                    }
                    TickTypes::Price(tick) => (tick.tick_type, tick.price),
                    TickTypes::PriceSize(tick) => (tick.price_tick_type, tick.price),
                    TickTypes::String(tick)
                        if matches!(
                            tick.tick_type,
                            TickType::LastTimestamp | TickType::DelayedLastTimestamp
                        ) =>
                    {
                        delayed |= tick.tick_type == TickType::DelayedLastTimestamp;
                        at_ms = tick
                            .value
                            .parse::<i64>()
                            .ok()
                            .and_then(|seconds| seconds.checked_mul(1000))
                            .filter(|&at| at > 0);
                        continue;
                    }
                    _ => continue,
                };
                if price > 0.0 {
                    delayed |= matches!(kind, TickType::DelayedLast | TickType::DelayedClose);
                    match kind {
                        TickType::Last | TickType::DelayedLast => last = Some(price),
                        TickType::Close | TickType::DelayedClose => close = Some(price),
                        _ => {}
                    }
                }
            }
            Some(Ok(SubscriptionItem::Notice(notice))) if notice.is_error() => {
                // No subscription or no such share: this one has no price.
                break;
            }
            Some(Ok(_)) => {}
            Some(Err(_)) | None => break,
        }
    }
    let now_ms = now_ms();
    // The close the program streams is the one of the session before; with no trade yet it is
    // the only price there is, and then it is no "close before" either.
    last.or(close).map(|price| Price {
        ticker: ticker.to_owned(),
        last: price,
        previous_close: close.filter(|_| last.is_some()),
        at_ms: at_ms.filter(|_| last.is_some()),
        delayed,
        closed: !degenview_market_core::market::session::is_trading(now_ms),
    })
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}
