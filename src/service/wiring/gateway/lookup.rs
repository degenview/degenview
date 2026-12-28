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
    for ticker in tickers {
        // A month the program no longer lists has no price.
        let Ok(contract) = super::futures::contract(gateway, ticker) else {
            continue;
        };
        let subscription = match client.market_data(&contract).subscribe() {
            Ok(subscription) => subscription,
            Err(error) => {
                let error = wire_error(error, || gateway.address());
                if prices.is_empty() {
                    return Err(error);
                }
                break;
            }
        };
        let (mut last, mut close) = (None, None);
        let asked = Instant::now();
        while asked.elapsed() < PRICE_WITHIN && !(last.is_some() && close.is_some()) {
            match subscription.next_timeout(PRICE_WITHIN.saturating_sub(asked.elapsed())) {
                Some(Ok(SubscriptionItem::Data(tick))) => {
                    use ibapi::contracts::tick_types::TickType;
                    // The program sends a last price with the size of the trade, which the
                    // client hands over as one item; the close comes alone.
                    let (kind, price) = match tick {
                        TickTypes::Price(tick) => (tick.tick_type, tick.price),
                        TickTypes::PriceSize(tick) => (tick.price_tick_type, tick.price),
                        _ => continue,
                    };
                    if price > 0.0 {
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
        let now_ms = (gateway.patience.now_ms)();
        // Known already: the contract above came from the same list.
        let scale = super::futures::scale(gateway, ticker).unwrap_or(1.0);
        // The close the program streams is the one of the session before; with no trade yet it is
        // the only price there is, and then it is no "close before" either.
        if let Some(price) = last.or(close) {
            prices.push(Price {
                ticker: (*ticker).to_owned(),
                last: price * scale,
                previous_close: close.filter(|_| last.is_some()).map(|close| close * scale),
                at_ms: now_ms,
                closed: !super::bars::is_open(ticker, now_ms),
            });
        }
    }
    Ok(prices)
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}
