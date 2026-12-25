//! The options of a share: the dates, the contracts of one, and their marks.

use super::bars::contract;
use super::{TwsGateway, wire_error};
use degenview_market::ports::gateway::{Error, OptionMark};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_market_core::market::option::{self, Right};
use ibapi::contracts::tick_types::TickType;
use ibapi::contracts::{Contract, SecurityType};
use ibapi::market_data::realtime::{GenericTick, TickTypes};
use ibapi::subscriptions::SubscriptionItem;
use std::time::{Duration, Instant};

/// How long the marks of a chain may take to arrive.
const MARKS_WITHIN: Duration = Duration::from_secs(4);
/// How often the streams are read while they arrive.
const READ_EVERY: Duration = Duration::from_millis(100);
/// The program's sizes of a standard contract.
const STANDARD_MULTIPLIER: &str = "100";

pub(super) fn expiries(gateway: &TwsGateway, ticker: &str) -> Result<Vec<i64>, Error> {
    let share = contract(ticker);
    let found = gateway.call(|client| client.contract_details(&share).fetch())?;
    let Some(id) = found.first().map(|details| details.contract.contract_id) else {
        return Ok(Vec::new());
    };
    let chains =
        gateway.call(|client| client.option_chain(ticker, SecurityType::Stock, id).fetch())?;
    let mut days: Vec<i64> = chains
        .iter()
        .filter(|chain| chain.multiplier == STANDARD_MULTIPLIER)
        .flat_map(|chain| &chain.expirations)
        .filter_map(|expiry| expiry.date())
        .filter_map(|date| day_of(&date.to_string()))
        .collect();
    days.sort_unstable();
    days.dedup();
    Ok(days)
}

/// The day of the program's `YYYYMMDD`.
pub(super) fn day_of(date: &str) -> Option<i64> {
    let number: i64 = date.parse().ok().filter(|_| date.len() == 8)?;
    Some(days_from_civil(
        number / 10_000,
        number / 100 % 100,
        number % 100,
    ))
}

pub(super) fn contracts(
    gateway: &TwsGateway,
    ticker: &str,
    expiry_day: i64,
) -> Result<Vec<String>, Error> {
    let (year, month, day) = civil_from_days(expiry_day);
    let wanted = Contract {
        symbol: ticker.into(),
        security_type: Some(SecurityType::Option),
        last_trade_date_or_contract_month: format!("{year}{month:02}{day:02}").parse().ok(),
        exchange: "SMART".into(),
        currency: "USD".into(),
        ..Contract::default()
    };
    let found = gateway.call(|client| client.contract_details(&wanted).fetch())?;
    // A contract adjusted for a split or a merger has a root of its own (`AAPL1`) and is not on a
    // hundred shares of this one.
    let root = ticker.replace(' ', "");
    let mut symbols: Vec<String> = found
        .iter()
        .map(|details| details.contract.local_symbol.to_string().replace(' ', ""))
        .filter(|symbol| option::parse(symbol).is_some_and(|contract| contract.root == root))
        .collect();
    symbols.sort_unstable();
    symbols.dedup();
    Ok(symbols)
}

/// One short stream a contract, all open at once, read until each has its figures or time is up.
pub(super) fn marks(gateway: &TwsGateway, symbols: &[&str]) -> Result<Vec<OptionMark>, Error> {
    if symbols.is_empty() {
        return Ok(Vec::new());
    }
    let client = gateway.client()?;
    let mut streams = Vec::new();
    for symbol in symbols {
        let Some(right) = option::parse(symbol).map(|contract| contract.right) else {
            continue;
        };
        let subscription = client
            .market_data(&contract(symbol))
            .generic_ticks([GenericTick::OPTION_OPEN_INTEREST])
            .subscribe()
            .map_err(|error| wire_error(error, || gateway.address()))?;
        let mark = OptionMark {
            symbol: (*symbol).to_owned(),
            ..OptionMark::default()
        };
        streams.push((subscription, right, mark, false));
    }
    let asked = Instant::now();
    while asked.elapsed() < MARKS_WITHIN
        && streams.iter().any(|(.., mark, done)| !done && !whole(mark))
    {
        std::thread::sleep(READ_EVERY);
        for (subscription, right, mark, done) in &mut streams {
            while let Some(item) = subscription.try_next() {
                match item {
                    Ok(SubscriptionItem::Data(tick)) => take(mark, *right, tick),
                    Ok(SubscriptionItem::Notice(notice)) if !notice.is_error() => {}
                    // Refused (no subscription): this one has no mark.
                    _ => {
                        *done = true;
                        break;
                    }
                }
            }
        }
    }
    Ok(streams.into_iter().map(|(_, _, mark, _)| mark).collect())
}

fn whole(mark: &OptionMark) -> bool {
    mark.bid.is_some()
        && mark.ask.is_some()
        && mark.last.is_some()
        && mark.volume.is_some()
        && mark.open_interest.is_some()
}

fn take(mark: &mut OptionMark, right: Right, tick: TickTypes) {
    let price = |mark: &mut OptionMark, kind: TickType, price: f64| {
        if price > 0.0 {
            match kind {
                TickType::Bid | TickType::DelayedBid => mark.bid = Some(price),
                TickType::Ask | TickType::DelayedAsk => mark.ask = Some(price),
                TickType::Last | TickType::DelayedLast => mark.last = Some(price),
                _ => {}
            }
        }
    };
    match tick {
        TickTypes::Price(tick) => price(mark, tick.tick_type, tick.price),
        TickTypes::PriceSize(tick) => price(mark, tick.price_tick_type, tick.price),
        TickTypes::Size(tick) if tick.size >= 0.0 => {
            let size = Some(tick.size as u64);
            match (tick.tick_type, right) {
                (TickType::Volume | TickType::DelayedVolume, _) => mark.volume = size,
                (TickType::OptionCallOpenInterest, Right::Call)
                | (TickType::OptionPutOpenInterest, Right::Put) => mark.open_interest = size,
                _ => {}
            }
        }
        _ => {}
    }
}
