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
/// How often the streams are read while they arrive.
const PRICE_POLL: Duration = Duration::from_millis(5);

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

/// The last trade, the close before it, and an option contract's bid and ask: one short stream
/// each, all streams of a round open together under one deadline so a quiet contract cannot hold
/// the rest back. A streamed price is the one a person without a snapshot allowance is not
/// charged for, and the one delayed data answers.
pub(super) fn prices(gateway: &TwsGateway, tickers: &[&str]) -> Result<Vec<Price>, Error> {
    if tickers.is_empty() {
        return Ok(Vec::new());
    }
    let client = gateway.client()?;
    let mut streams: Vec<PriceStream> = Vec::with_capacity(tickers.len());
    let mut first_error = None;
    for ticker in tickers {
        let contract = super::bars::contract(ticker);
        let option = contract.security_type == Some(SecurityType::Option);
        match client.market_data(&contract).subscribe() {
            Ok(subscription) => streams.push(PriceStream {
                ticker: (*ticker).to_owned(),
                option,
                subscription,
                last: None,
                close: None,
                bid: None,
                ask: None,
                saw_bid: false,
                saw_ask: false,
                failed: false,
            }),
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(wire_error(error, || gateway.address()));
                }
            }
        }
    }
    if streams.is_empty() {
        return Err(first_error.unwrap_or(Error::TimedOut));
    }
    let deadline = Instant::now() + PRICE_WITHIN;
    loop {
        for stream in &mut streams {
            if stream.failed || stream.ready() || stream.subscription.is_terminated() {
                continue;
            }
            while let Some(item) = stream.subscription.try_next() {
                match item {
                    Ok(SubscriptionItem::Data(tick)) => stream.apply_tick(tick),
                    Ok(SubscriptionItem::Notice(notice)) => {
                        if notice.is_error() {
                            stream.failed = true;
                            break;
                        }
                    }
                    Ok(SubscriptionItem::Gap(_)) => {}
                    Err(_) => {
                        stream.failed = true;
                        break;
                    }
                }
                if stream.ready() {
                    break;
                }
            }
        }
        if streams
            .iter()
            .all(|stream| stream.ready() || stream.failed || stream.subscription.is_terminated())
            || Instant::now() >= deadline
        {
            break;
        }
        std::thread::sleep(PRICE_POLL);
    }
    let now_ms = now_ms();
    let closed = !degenview_market_core::market::session::is_trading(now_ms);
    let mut prices = Vec::new();
    // The close the program streams is the one of the session before; with no trade yet it is the
    // only price there is, and then it is no "close before" either.
    for stream in streams {
        let Some(last) = stream.last.or(stream.close) else {
            continue;
        };
        prices.push(Price {
            ticker: stream.ticker,
            last,
            previous_close: stream.close.filter(|_| stream.last.is_some()),
            bid: stream.bid,
            ask: stream.ask,
            at_ms: now_ms,
            closed,
        });
    }
    Ok(prices)
}

struct PriceStream {
    ticker: String,
    option: bool,
    subscription: ibapi::client::blocking::Subscription<TickTypes>,
    last: Option<f64>,
    close: Option<f64>,
    bid: Option<f64>,
    ask: Option<f64>,
    saw_bid: bool,
    saw_ask: bool,
    failed: bool,
}

impl PriceStream {
    fn ready(&self) -> bool {
        if self.option {
            self.last.is_some() && self.close.is_some() && self.saw_bid && self.saw_ask
        } else {
            self.last.is_some() && self.close.is_some()
        }
    }

    fn apply_tick(&mut self, tick: TickTypes) {
        use ibapi::contracts::tick_types::TickType;
        // The program sends a last price with the size of the trade, which the client hands over
        // as one item; the close and the option's quotes come alone.
        let (kind, price) = match tick {
            TickTypes::Price(tick) => (tick.tick_type, tick.price),
            TickTypes::PriceSize(tick) => (tick.price_tick_type, tick.price),
            _ => return,
        };
        match kind {
            TickType::Bid | TickType::DelayedBid if price.is_finite() && price > 0.0 => {
                self.bid = Some(price);
                self.saw_bid = true;
            }
            TickType::Ask | TickType::DelayedAsk if price.is_finite() && price > 0.0 => {
                self.ask = Some(price);
                self.saw_ask = true;
            }
            TickType::Last | TickType::DelayedLast if price.is_finite() && price > 0.0 => {
                self.last = Some(price);
            }
            TickType::Close | TickType::DelayedClose if price.is_finite() && price > 0.0 => {
                self.close = Some(price);
            }
            _ => {}
        }
    }
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}
