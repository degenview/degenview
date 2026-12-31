//! `ports::gateway` on the real program: Trader Workstation or IB Gateway, on this computer or
//! another the person names, through its API socket (`ibapi`, the blocking client).
//!
//! The program is the one signed in to Interactive Brokers; the app holds no key or password and
//! only needs to be let in (the program's API setting, and its trusted address). Everything the
//! program does in its own words (pacing violations, no market data subscription) comes back as
//! `gateway::Error` for the venue to word.
//!
//! One connection serves every chart. The newest bars of a chart are kept current from one
//! `keepUpToDate` request per chart (`bars::Live`) instead of asked again every few seconds, which
//! the program would refuse as identical requests inside fifteen seconds.

mod bars;
mod config;
#[cfg(test)]
mod fake_tests;
#[cfg(test)]
mod fake_tws;
mod futures;
mod lookup;
mod options;

pub use config::{Connection, KEY as CONNECTION_KEY};

use degenview_market::ports::gateway::{
    Bar, BarsRequest, Error, Gateway, OptionMark, Price, Share,
};
use degenview_market_core::lock::lock;
use degenview_market_core::market::cme::Listed;
use ibapi::client::blocking::Client;
use ibapi::contracts::{Contract, ContractDetails};
use ibapi::market_data::MarketDataType;
use ibapi::subscriptions::SubscriptionItem;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The ids this app connects as, one per window of the program it may be sharing it with. The
/// program refuses an id another connection holds, so the next is tried.
const CLIENT_IDS: std::ops::Range<i32> = 4300..4310;

/// How long a failed connection is believed before another is tried.
const RETRY_AFTER: Duration = Duration::from_secs(4);

/// The least time between two history requests: the program allows six an instant for one
/// contract and sixty in ten minutes for the smallest bars, and the venue pages in bursts.
const HISTORY_SPACING: Duration = Duration::from_millis(450);

/// How often a wait for an answer looks whether the program is still there.
const LOOKED_FOR: Duration = Duration::from_secs(2);

/// Makes `connection` the one the gateway reaches the program by. Returns whether it changed.
pub fn configure(connection: Connection) -> bool {
    config::set(connection)
}

enum Link {
    Idle,
    Up {
        client: Arc<Client>,
        address: String,
        wanted: Connection,
    },
    Down {
        since: Instant,
        why: Error,
        wanted: Connection,
    },
}

#[derive(Default)]
pub struct TwsGateway {
    /// A connection fixed for this gateway, which the setting does not change (tests).
    pinned: Option<Connection>,
    link: Mutex<Option<Link>>,
    last_history: Mutex<Option<Instant>>,
    live: Mutex<HashMap<bars::LiveKey, Arc<bars::Live>>>,
    patience: bars::Patience,
    details: Mutex<HashMap<String, lookup::Details>>,
    futures: Mutex<HashMap<&'static str, futures::Chain>>,
}

impl TwsGateway {
    /// A gateway that reaches the program by `connection` whatever the setting says.
    #[cfg(test)]
    fn at(connection: Connection) -> Self {
        Self {
            pinned: Some(connection),
            ..Self::default()
        }
    }

    fn wanted(&self) -> Connection {
        self.pinned.clone().unwrap_or_else(config::current)
    }

    /// The connection, made if there is none or the setting changed.
    fn client(&self) -> Result<Arc<Client>, Error> {
        let wanted = self.wanted();
        let mut link = lock(&self.link);
        match link.as_ref() {
            Some(Link::Up {
                client,
                wanted: held,
                ..
            }) if *held == wanted => return Ok(client.clone()),
            Some(Link::Down {
                since,
                why,
                wanted: held,
            }) if *held == wanted && since.elapsed() < RETRY_AFTER => return Err(why.clone()),
            _ => {}
        }
        match connect(&wanted) {
            Ok((client, address)) => {
                let client = Arc::new(client);
                *link = Some(Link::Up {
                    client: client.clone(),
                    address,
                    wanted,
                });
                Ok(client)
            }
            Err(why) => {
                *link = Some(Link::Down {
                    since: Instant::now(),
                    why: why.clone(),
                    wanted,
                });
                Err(why)
            }
        }
    }

    /// Forgets a connection that is gone for good, so that the next call makes another.
    fn lost(&self, client: &Arc<Client>) {
        let mut link = lock(&self.link);
        if matches!(link.as_ref(), Some(Link::Up { client: held, .. }) if Arc::ptr_eq(held, client))
        {
            *link = Some(Link::Idle);
        }
        lock(&self.live).clear();
    }

    /// Runs `ask` on the connection, and reads its failure the way the venue does.
    fn call<T>(
        &self,
        ask: impl FnOnce(&Arc<Client>) -> Result<T, ibapi::Error>,
    ) -> Result<T, Error> {
        let mut client = self.client()?;
        // The library reconnects a lost connection by itself, up to twenty times with growing
        // pauses, and a request made meanwhile waits for it: minutes in which the chart only
        // spins. A connection that is not up is dropped, which ends that reconnecting, and made
        // again here: at once if the program is back, else an answer that it is not running.
        if !client.is_connected() {
            self.lost(&client);
            client = self.client()?;
        }
        ask(&client).map_err(|error| {
            if matches!(
                error,
                ibapi::Error::ConnectionFailed | ibapi::Error::Shutdown
            ) {
                self.lost(&client);
            }
            wire_error(error, || self.address())
        })
    }

    /// Whether there is a connection and it is up: what a wait for an answer checks, to stop
    /// waiting for a program that is gone.
    fn is_up(&self) -> bool {
        matches!(lock(&self.link).as_ref(), Some(Link::Up { client, .. }) if client.is_connected())
    }

    fn address(&self) -> String {
        match lock(&self.link).as_ref() {
            Some(Link::Up { address, .. }) => address.clone(),
            _ => self.wanted().addresses().join(", "),
        }
    }

    /// Hands `take` what the program answers to one question, until it says it has what it wants
    /// or the answer ends. The library's own waits have no bound, or one of half an hour, which
    /// a chart would spin for: so this gives up on a program that has gone or says nothing.
    fn answer<T>(
        &self,
        next: impl Fn(Duration) -> Option<Result<SubscriptionItem<T>, ibapi::Error>>,
        ended: impl Fn() -> bool,
        mut take: impl FnMut(T) -> bool,
    ) -> Result<(), Error> {
        let address = self.address();
        let asked = Instant::now();
        let within = self.patience.answer;
        loop {
            match next(LOOKED_FOR.min(within)) {
                Some(Ok(SubscriptionItem::Data(item))) => {
                    if take(item) {
                        return Ok(());
                    }
                }
                Some(Ok(SubscriptionItem::Notice(notice))) if notice.is_error() => {
                    return Err(Error::Refused {
                        code: notice.code,
                        message: notice.message,
                    });
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(wire_error(error, || address.clone())),
                None if ended() => return Ok(()),
                None if !self.is_up() => return Err(Error::NotRunning(address)),
                None if asked.elapsed() >= within => return Err(Error::TimedOut),
                None => {}
            }
        }
    }

    /// Every contract the program knows that fits `wanted`.
    fn contract_details(&self, wanted: &Contract) -> Result<Vec<ContractDetails>, Error> {
        let subscription = self.call(|client| client.contract_details(wanted).subscribe())?;
        let mut found = Vec::new();
        self.answer(
            |wait| subscription.next_timeout(wait),
            || subscription.is_terminated(),
            |details| {
                found.push(details);
                false
            },
        )?;
        Ok(found)
    }

    /// Waits until a history request may be sent.
    fn wait_for_history_turn(&self) {
        let mut last = lock(&self.last_history);
        if let Some(at) = *last {
            let wait = HISTORY_SPACING.saturating_sub(at.elapsed());
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
        }
        *last = Some(Instant::now());
    }
}

impl Gateway for TwsGateway {
    fn check(&self) -> Result<(), Error> {
        self.client().map(|_| ())
    }

    fn bars(&self, request: &BarsRequest<'_>) -> Result<Vec<Bar>, Error> {
        bars::bars(self, request)
    }

    fn search(&self, query: &str) -> Result<Vec<Share>, Error> {
        lookup::search(self, query)
    }

    fn futures(&self, root: &str) -> Result<Vec<Listed>, Error> {
        futures::months(self, root)
    }

    fn prices(&self, tickers: &[&str]) -> Result<Vec<Price>, Error> {
        lookup::prices(self, tickers)
    }

    fn option_expiries(&self, ticker: &str) -> Result<Vec<i64>, Error> {
        options::expiries(self, ticker)
    }

    fn option_contracts(&self, ticker: &str, expiry_day: i64) -> Result<Vec<String>, Error> {
        options::contracts(self, ticker, expiry_day)
    }

    fn option_marks(&self, symbols: &[&str]) -> Result<Vec<OptionMark>, Error> {
        options::marks(self, symbols)
    }
}

/// Connects to the first address that answers.
fn connect(wanted: &Connection) -> Result<(Client, String), Error> {
    let mut failure = None;
    for address in wanted.addresses() {
        for id in CLIENT_IDS {
            match Client::connect(&address, id) {
                Ok(client) => {
                    // Real-time prices where the account has them, delayed where it has not.
                    let _ = client.switch_market_data_type(MarketDataType::DelayedFrozen);
                    return Ok((client, address));
                }
                Err(ibapi::Error::ClientIdInUse { .. }) => continue,
                Err(error) => {
                    failure.get_or_insert_with(|| wire_error(error, || address.clone()));
                    break;
                }
            }
        }
    }
    Err(failure.unwrap_or_else(|| Error::NotRunning(wanted.addresses().join(", "))))
}

/// What the program's failure is to the venue.
fn wire_error(error: ibapi::Error, address: impl FnOnce() -> String) -> Error {
    use ibapi::Error as E;
    match error {
        E::Notice(notice) => Error::Refused {
            code: notice.code,
            message: notice.message,
        },
        E::Timeout | E::ConnectionReset | E::Reconnecting => Error::TimedOut,
        E::TwsLinkLost => Error::Disconnected,
        E::Io(_) | E::ConnectionFailed | E::Shutdown => Error::NotRunning(address()),
        E::ConnectionRejected(reason) => Error::NotRunning(format!("{} ({reason})", address())),
        E::ClientIdInUse { .. } => Error::NotRunning(address()),
        other => Error::Malformed(other.to_string()),
    }
}
