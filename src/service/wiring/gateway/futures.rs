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
/// How long the months of a product are believed: the exchange lists new ones now and then.
const KEPT: Duration = Duration::from_secs(6 * 3600);

/// The months of one product as the program listed them, each with the id of its contract.
#[derive(Clone)]
pub(super) struct Chain {
    asked: Instant,
    months: Vec<(Listed, i32)>,
}

fn chain(gateway: &TwsGateway, product: &Product) -> Result<Chain, Error> {
    if let Some(held) = lock(&gateway.futures).get(product.root)
        && held.asked.elapsed() < KEPT
    {
        return Ok(held.clone());
    }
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
    let found = gateway.call(|client| client.contract_details(&wanted).fetch())?;
    // A mini can be listed under the same symbol (`E7` under the euro's): the trading class is
    // the product's root. Where the program names none so, the answer is taken whole.
    let own_class = |details: &&ContractDetails| details.contract.trading_class == product.root;
    let classed = found.iter().any(|details| own_class(&details));
    let months: Vec<(Listed, i32)> = found
        .iter()
        .filter(|details| !classed || own_class(details))
        // Two products can share a symbol (`SI` and `SIL`): only this one's size.
        .filter(|details| {
            product
                .ib_multiplier
                .and_then(|text| text.parse::<f64>().ok())
                .is_none_or(|size| details.contract.multiplier == Some(size))
        })
        .filter_map(|details| Some((listed(details)?, details.contract.contract_id)))
        .collect();
    let chain = Chain {
        asked: Instant::now(),
        months,
    };
    lock(&gateway.futures).insert(product.root, chain.clone());
    Ok(chain)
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
    let contract_id = chain(gateway, product)?
        .months
        .iter()
        .find(|(listed, _)| listed.month == month)
        .map(|(_, id)| *id)
        .ok_or_else(|| unknown(ticker))?;
    Ok(Contract {
        contract_id,
        security_type: Some(SecurityType::Future),
        exchange: product.exchange.into(),
        include_expired: true,
        ..Contract::default()
    })
}

fn unknown(name: &str) -> Error {
    Error::Refused {
        code: NO_SECURITY_DEFINITION,
        message: format!("no futures contract {name}"),
    }
}
