//! CME Group futures: the contract months of a product, kept for a while, and the contract of one.

use super::TwsGateway;
use super::options::day_of;
use degenview_market::ports::gateway::Error;
use degenview_market_core::lock::lock;
use degenview_market_core::market::cme::{self, Listed, Month, Product, Term};
use ibapi::contracts::{Contract, ContractDetails, SecurityType};
use std::time::{Duration, Instant};

/// The program's error code for a security it has no definition of.
const NO_SECURITY_DEFINITION: i32 = 200;
const DAY_MS: i64 = 86_400_000;
/// How long the months of a product are believed: the exchange lists new ones now and then.
pub(super) const KEPT: Duration = Duration::from_secs(6 * 3600);
/// How long the old list stands after the program would not send a new one.
const ASKED_AGAIN_AFTER: Duration = Duration::from_secs(60);

/// The months of one product as the program listed them, each with the id of its contract.
#[derive(Clone)]
pub(super) struct Chain {
    until: Instant,
    months: Vec<(Listed, i32)>,
    /// What a price of the program's is multiplied by to be in the product's unit.
    scale: f64,
}

fn chain(gateway: &TwsGateway, product: &Product) -> Result<Chain, Error> {
    let held = lock(&gateway.futures).get(product.root).cloned();
    if let Some(held) = &held
        && Instant::now() < held.until
    {
        return Ok(held.clone());
    }
    let chain = match (listing(gateway, product), held) {
        (Ok(chain), _) => chain,
        // A chart that works keeps working on the months it had.
        (Err(Error::Refused { .. } | Error::TimedOut), Some(held)) => Chain {
            until: Instant::now() + ASKED_AGAIN_AFTER,
            ..held
        },
        (Err(error), _) => return Err(error),
    };
    if !chain.months.is_empty() {
        lock(&gateway.futures).insert(product.root, chain.clone());
    }
    Ok(chain)
}

fn listing(gateway: &TwsGateway, product: &Product) -> Result<Chain, Error> {
    let wanted = Contract {
        symbol: product.ib_symbol.into(),
        security_type: Some(SecurityType::Future),
        exchange: product.exchange.into(),
        currency: "USD".into(),
        multiplier: product.ib_multiplier.and_then(|text| text.parse().ok()),
        // Expired months hold the older history of the front month.
        include_expired: true,
        ..Contract::default()
    };
    let found = gateway.contract_details(&wanted)?;
    // A mini can be listed under the same symbol (`E7` under the euro's): the trading class is
    // the product's root. Where the program names none so, the answer is taken whole.
    let own_class = |details: &&ContractDetails| details.contract.trading_class == product.root;
    let classed = found.iter().any(|details| own_class(&details));
    let own: Vec<&ContractDetails> = found
        .iter()
        .filter(|details| !classed || own_class(details))
        // Two products can share a symbol (`SI` and `SIL`): only this one's size.
        .filter(|details| {
            product
                .ib_multiplier
                .and_then(|text| text.parse::<f64>().ok())
                .is_none_or(|size| details.contract.multiplier == Some(size))
        })
        .collect();
    let scale = own
        .first()
        .map_or(1.0, |details| scale_of(product, details.price_magnifier));
    let months: Vec<(Listed, i32)> = own
        .iter()
        .filter_map(|details| Some((listed(details)?, details.contract.contract_id)))
        .collect();
    Ok(Chain {
        until: Instant::now() + gateway.patience.chain_kept,
        months,
        scale,
    })
}

/// The program says how many of its price units make one of the currency (100 where it quotes
/// cents, as it does corn); the product says whether the app shows cents. Where it says nothing,
/// its prices are taken as they come.
fn scale_of(product: &Product, magnifier: i32) -> f64 {
    let shown = if product.contract.currency == "USX" {
        100.0
    } else {
        1.0
    };
    if magnifier > 0 {
        shown / f64::from(magnifier)
    } else {
        1.0
    }
}

/// [`scale_of`] the market `ticker` names: one for a share or an option.
pub(super) fn scale(gateway: &TwsGateway, ticker: &str) -> Result<f64, Error> {
    match cme::parse(ticker) {
        Some((product, _)) => Ok(chain(gateway, product)?.scale),
        None => Ok(1.0),
    }
}

fn listed(details: &ContractDetails) -> Option<Listed> {
    let last = details
        .real_expiration_date
        .as_ref()
        .and_then(|expiry| expiry.date())
        .or_else(|| {
            details
                .contract
                .last_trade_date_or_contract_month
                .as_ref()
                .and_then(|expiry| expiry.date())
        })?;
    let month = details.contract_month.as_ref()?.month()?;
    Some(Listed {
        month: Month {
            year: month.year(),
            month: month.month(),
        },
        last_trade_day: day_of(&last.to_string())?,
    })
}

pub(super) fn months(gateway: &TwsGateway, root: &str) -> Result<Vec<Listed>, Error> {
    let product = match cme::parse(&format!("{root}1!")) {
        Some((product, _)) => product,
        None => return Err(unknown(root)),
    };
    Ok(chain(gateway, product)?
        .months
        .iter()
        .map(|(listed, _)| *listed)
        .collect())
}

/// What `ticker` names to the program: a futures month by the id of its contract, else a share or
/// an option (`bars::contract`).
pub(super) fn contract(gateway: &TwsGateway, ticker: &str) -> Result<Contract, Error> {
    let Some((product, Term::Month(month))) = cme::parse(ticker) else {
        return Ok(super::bars::contract(ticker));
    };
    let (listed, contract_id) = chain(gateway, product)?
        .months
        .iter()
        .find(|(listed, _)| listed.month == month)
        .copied()
        .ok_or_else(|| unknown(ticker))?;
    let today = (gateway.patience.now_ms)().div_euclid(DAY_MS);
    Ok(Contract {
        contract_id,
        security_type: Some(SecurityType::Future),
        exchange: product.exchange.into(),
        // Only for a month that is over: a live one is asked as any contract is.
        include_expired: listed.last_trade_day <= today,
        ..Contract::default()
    })
}

fn unknown(name: &str) -> Error {
    Error::Refused {
        code: NO_SECURITY_DEFINITION,
        message: format!("no futures contract {name}"),
    }
}
