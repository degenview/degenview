//! Three Macs doing random things at random moments: editing and deleting, offline and back,
//! quitting mid-sync, with every fetch, upload and apply left in flight for as long as chance has
//! it, and now and then failing.
//!
//! What must hold: they end up alike and with nothing queued; a Mac that then fetches everything
//! anew sees the same; and no delete destroys a version of the item that another Mac had uploaded
//! before the delete was made and that the deleting Mac had not seen.

use super::apply::{layout_of, put, put_layouts, rows, watchlist};
use super::core::{Mac, Raw, mac};
use crate::model::encoding::sha256_hex;
use crate::model::portfolio::{
    Portfolio, PortfolioAsset, PortfolioCurrency, PortfolioLedgerSnapshot, PortfolioSource,
    PortfolioTransaction, PortfolioTransactionType,
};
use crate::model::{Anchor, Drawing, DrawingStyle, Tool};
use crate::store::sync::Load;
use crate::sync::engine::core::Effect;
use crate::sync::record::RecordName;
use crate::sync::transport::mock::{Fault, MockCloud};
use crate::sync::transport::{ErrorKind, TransportEvent};
use degenview_market_core::DataSource;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % sides
    }
}

const NAMES: [&str; 3] = ["Mac A", "Mac B", "Mac C"];

/// What the Macs edit, besides watchlists.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Lists,
    Layouts,
    Portfolios,
}

/// The version of a record the cloud holds, as the sync engine names versions.
fn version(cloud: &MockCloud, name: &str) -> Option<String> {
    let (record, _) = cloud.record(name)?.into_record().ok()?;
    Some(sha256_hex(&record.payload))
}

/// A delete a user made: the records it took away here, each with the version the cloud held
/// then if this Mac had not seen it.
struct Deleted {
    by: usize,
    unseen: BTreeMap<String, String>,
    took: Vec<String>,
    /// The layout or portfolio a drawing or transaction deleted on its own belonged to.
    within: Option<String>,
}

/// What a Mac holds of what syncs, in terms every Mac shares.
#[derive(Debug, PartialEq)]
struct Holds {
    lists: Vec<(u64, String)>,
    /// A layout's name and its drawings `(id, price)`.
    layouts: Vec<(String, Vec<(u64, String)>)>,
    /// A portfolio's name and its transactions `(note, quantity)`.
    portfolios: Vec<(String, Vec<(String, String)>)>,
}

fn trend(id: u64, price: f64) -> Drawing {
    let at = |time_ms| Anchor { time_ms, price };
    Drawing::build(
        Tool::TrendLine,
        id,
        &[at(1), at(2)],
        DrawingStyle::default(),
    )
    .unwrap()
}

/// A trend line's price, however its row is shaped; a row this cannot read fails the test.
fn price_of(value: &Value) -> String {
    let drawing: Drawing = serde_json::from_value(value.clone()).unwrap();
    let row = serde_json::to_value(drawing).unwrap();
    row.pointer("/Shape/geometry/trend_line/a/price")
        .expect("a trend line")
        .to_string()
}

fn drawing_id(value: &Value) -> u64 {
    value.as_object().unwrap().values().next().unwrap()["id"]
        .as_u64()
        .unwrap()
}

/// A purchase. Only purchases are made, so no merged ledger can be impossible.
fn purchase(id: u64, portfolio: u64, quantity: f64) -> PortfolioTransaction {
    PortfolioTransaction {
        id,
        portfolio_id: portfolio,
        asset: PortfolioAsset {
            key: "binance:BTCUSDT".into(),
            symbol: "BTC".into(),
            name: "Bitcoin".into(),
            source: DataSource::Binance,
            quote_currency: PortfolioCurrency::Usd,
            metadata: HashMap::new(),
        },
        kind: PortfolioTransactionType::Buy,
        quantity,
        price: Some(100.0),
        price_currency: PortfolioCurrency::Usd,
        fee: 0.0,
        fee_currency: PortfolioCurrency::Usd,
        timestamp: 1_000,
        notes: format!("t{}", id % 1_000),
        source: PortfolioSource::Manual,
        external_transaction_id: None,
        created_at: 1_000,
        updated_at: 1_000,
    }
}

fn ledger(mac: &Mac) -> PortfolioLedgerSnapshot {
    mac.store.lock().unwrap().portfolio_ledger().unwrap()
}

fn save_ledger(mac: &Mac, snapshot: &PortfolioLedgerSnapshot) {
    let store = mac.store.lock().unwrap();
    store.save_portfolio_ledger(snapshot).unwrap();
}

/// The first transaction id, large enough to be shared between Macs as it is.
const NANO: u64 = 1_700_000_000_000_000_000;

struct World {
    cloud: MockCloud,
    macs: Vec<Mac>,
    offline: Vec<bool>,
    /// The version each Mac last uploaded of each record, so its own is not "unseen".
    own: Vec<HashMap<String, String>>,
    /// Every version each Mac has had on screen. One it held and then changed itself is one its
    /// user has seen.
    shown: Vec<HashSet<(String, String)>>,
    deletes: Vec<Deleted>,
    /// The first delete that destroyed something unseen.
    destroyed: Option<String>,
    next_id: u64,
    kind: Kind,
    trace: Vec<String>,
}

impl World {
    fn new(kind: Kind) -> Self {
        let cloud = MockCloud::new();
        let macs: Vec<Mac> = NAMES
            .iter()
            .map(|name| {
                let mut mac = mac(&cloud, name, "acct", Some("acct"));
                mac.apply = true;
                mac.core.start();
                mac
            })
            .collect();
        let mut world = Self {
            cloud,
            macs,
            offline: vec![false; 3],
            own: vec![HashMap::new(); 3],
            shown: vec![HashSet::new(); 3],
            deletes: Vec::new(),
            destroyed: None,
            next_id: 100,
            kind,
            trace: Vec::new(),
        };
        let lists: Vec<Raw> = (10..13)
            .map(|id| watchlist(id, &format!("List {id}"), &[(1, "AAA")], false))
            .collect();
        put(&world.macs[0], &lists);
        match kind {
            Kind::Lists => {}
            Kind::Layouts => {
                let drawings = [trend(1, 1.0), trend(2, 2.0), trend(3, 3.0)];
                put_layouts(&world.macs[0], &[layout_of(10, "Main", &drawings)]);
            }
            Kind::Portfolios => save_ledger(
                &world.macs[0],
                &PortfolioLedgerSnapshot {
                    portfolios: vec![
                        Portfolio::new(1, "One", 1_000),
                        Portfolio::new(2, "Two", 1_000),
                    ],
                    transactions: vec![purchase(NANO + 1, 1, 1.0), purchase(NANO + 2, 2, 2.0)],
                    ..Default::default()
                },
            ),
        }
        world.quiet();
        world
    }

    /// The version a Mac last agreed on with the cloud.
    fn seen(&self, who: usize, name: &str) -> Option<String> {
        let parsed = RecordName::parse(name)?;
        let store = self.macs[who].store.lock().unwrap();
        let meta = store.entity_meta(parsed.kind, &parsed.id).ok()??;
        meta.synced_hash
    }

    /// `took` are the records the delete removes; `item` the one whose unseen version it must not
    /// destroy. A drawing or transaction edit alone does not bring back a deleted layout or
    /// portfolio, so for those only the layout or portfolio itself counts, and one deleted on its
    /// own counts no longer once its Mac has deleted what it was in (`within`).
    fn note_delete(&mut self, who: usize, took: Vec<String>, item: &str, within: Option<String>) {
        let mut unseen = BTreeMap::new();
        if let Some(held) = version(&self.cloud, item) {
            let parsed = RecordName::parse(item).unwrap();
            // Seen too when the row being deleted already reads as the cloud's does.
            let shows = matches!(
                self.macs[who]
                    .store
                    .lock()
                    .unwrap()
                    .load_projected(parsed.kind, &parsed.id),
                Ok(Load::Found(row)) if row.hash == held
            );
            let known = shows
                || self.shown[who].contains(&(item.to_string(), held.clone()))
                || self.seen(who, item).as_ref() == Some(&held)
                || self.own[who].get(item) == Some(&held);
            if !known {
                unseen.insert(item.to_string(), held);
            }
        }
        self.deletes.push(Deleted {
            by: who,
            unseen,
            took,
            within,
        });
    }

    fn user_edit(&mut self, who: usize, dice: &mut Dice) {
        let number = (dice.roll(50) + 10) as f64;
        match (dice.roll(7), self.kind) {
            (0 | 1, _) | (_, Kind::Lists) => self.edit_list(who, dice, number),
            (choice, Kind::Layouts) => self.edit_layout(who, dice, number, choice),
            (choice, Kind::Portfolios) => self.edit_portfolio(who, dice, number, choice),
        }
    }

    fn edit_list(&mut self, who: usize, dice: &mut Dice, number: f64) {
        let mut lists = rows(&self.macs[who], "watchlist");
        if lists.is_empty() {
            return;
        }
        let at = dice.roll(lists.len());
        let id = lists[at]["id"].as_u64().unwrap();
        if dice.roll(2) == 0 {
            lists[at]["name"] = json!(format!("List {number}"));
            self.trace.push(format!("{who} renames list {id}"));
        } else {
            lists.remove(at);
            let name = format!("watchlist.{id}");
            self.note_delete(who, vec![name.clone()], &name, None);
            self.trace.push(format!("{who} deletes list {id}"));
        }
        let lists: Vec<Raw> = lists.into_iter().map(Raw).collect();
        put(&self.macs[who], &lists);
    }

    /// An id no Mac has a drawing under, as the app's random ones are ([`own::new_id`]), but the
    /// same on every run. Builds before that gave the next one above what a Mac held, so two Macs
    /// could draw under one id and an id could come back: `SYNC_FUZZ_REUSE_IDS` does the same
    /// here, where the Macs can still end up showing different drawings.
    ///
    /// [`own::new_id`]: crate::model::drawings::own::new_id
    fn new_drawing_id(&mut self, who: usize) -> u64 {
        let reuse = std::env::var_os("SYNC_FUZZ_REUSE_IDS").is_some();
        let macs = if reuse { who..who + 1 } else { 0..3 };
        let highest = self.macs[macs]
            .iter()
            .flat_map(|mac| rows(mac, "saved_view"))
            .flat_map(|row| row["charts"].as_array().cloned().unwrap_or_default())
            .flat_map(|chart| chart["drawings"].as_array().cloned().unwrap_or_default())
            .map(|drawing| drawing_id(&drawing))
            .max()
            .unwrap_or(0);
        self.next_id = if reuse {
            highest
        } else {
            self.next_id.max(highest)
        } + 1;
        self.next_id
    }

    fn edit_layout(&mut self, who: usize, dice: &mut Dice, price: f64, choice: usize) {
        let mut layouts = rows(&self.macs[who], "saved_view");
        if layouts.is_empty() {
            return;
        }
        let at = dice.roll(layouts.len());
        let id = layouts[at]["id"].as_u64().unwrap();
        let chart = layouts[at]["charts"][0]["id"].as_u64().unwrap();
        let part = |drawing: u64| format!("layoutdrawing.{id}.{chart}.{drawing}");
        let count = layouts[at]["charts"][0]["drawings"]
            .as_array()
            .map_or(0, Vec::len);
        match choice {
            2 => {
                layouts[at]["name"] = json!(format!("Layout {price}"));
                self.trace.push(format!("{who} renames layout {id}"));
            }
            3 if count > 0 => {
                let which = dice.roll(count);
                let list = &mut layouts[at]["charts"][0]["drawings"];
                let drawn = drawing_id(&list[which]);
                list[which] = serde_json::to_value(trend(drawn, price)).unwrap();
                self.trace.push(format!("{who} moves drawing {drawn}"));
            }
            4 if count > 0 => {
                let which = dice.roll(count);
                let list = layouts[at]["charts"][0]["drawings"].as_array_mut().unwrap();
                let drawn = drawing_id(&list.remove(which));
                let layout = Some(format!("layout.{id}"));
                self.note_delete(who, vec![part(drawn)], &part(drawn), layout);
                self.trace.push(format!("{who} deletes drawing {drawn}"));
            }
            5 => {
                let drawn = self.new_drawing_id(who);
                let value = serde_json::to_value(trend(drawn, price)).unwrap();
                match layouts[at]["charts"][0]["drawings"].as_array_mut() {
                    Some(list) => list.push(value),
                    None => layouts[at]["charts"][0]["drawings"] = json!([value]),
                }
                self.trace.push(format!("{who} adds drawing {drawn}"));
            }
            6 if dice.roll(3) == 0 => {
                let name = format!("layout.{id}");
                let mut took: Vec<String> = layouts[at]["charts"][0]["drawings"]
                    .as_array()
                    .map_or_else(Vec::new, |list| {
                        list.iter().map(|value| part(drawing_id(value))).collect()
                    });
                took.push(name.clone());
                layouts.remove(at);
                self.note_delete(who, took, &name, None);
                self.trace.push(format!("{who} deletes layout {id}"));
            }
            _ => return,
        }
        let layouts: Vec<Raw> = layouts.into_iter().map(Raw).collect();
        put_layouts(&self.macs[who], &layouts);
    }

    fn edit_portfolio(&mut self, who: usize, dice: &mut Dice, quantity: f64, choice: usize) {
        let mut snapshot = ledger(&self.macs[who]);
        if snapshot.portfolios.is_empty() {
            return;
        }
        let ids = self.macs[who].store.lock().unwrap().id_space();
        let at = dice.roll(snapshot.portfolios.len());
        let portfolio = snapshot.portfolios[at].id;
        let held: Vec<usize> = (0..snapshot.transactions.len())
            .filter(|&n| snapshot.transactions[n].portfolio_id == portfolio)
            .collect();
        let portfolio_record = format!("portfolio.{}", ids.to_global(portfolio));
        let record = |id: u64| format!("portfoliotx.{}", ids.to_global(id));
        match choice {
            2 => {
                snapshot.portfolios[at].name = format!("Portfolio {quantity}");
                self.trace
                    .push(format!("{who} renames portfolio {portfolio}"));
            }
            3 if !held.is_empty() => {
                let which = held[dice.roll(held.len())];
                let tx = &mut snapshot.transactions[which];
                tx.quantity = quantity;
                let note = tx.notes.clone();
                self.trace.push(format!("{who} changes transaction {note}"));
            }
            4 if !held.is_empty() => {
                let tx = snapshot.transactions.remove(held[dice.roll(held.len())]);
                let within = Some(portfolio_record.clone());
                self.note_delete(who, vec![record(tx.id)], &record(tx.id), within);
                self.trace
                    .push(format!("{who} deletes transaction {}", tx.notes));
            }
            5 => {
                self.next_id += 1;
                let tx = purchase(NANO + self.next_id, portfolio, quantity);
                self.trace.push(format!(
                    "{who} adds transaction {} to {portfolio}",
                    tx.notes
                ));
                snapshot.transactions.push(tx);
            }
            6 if dice.roll(3) == 0 => {
                let mut took: Vec<String> = held
                    .iter()
                    .map(|&n| record(snapshot.transactions[n].id))
                    .collect();
                took.push(portfolio_record.clone());
                snapshot
                    .transactions
                    .retain(|tx| tx.portfolio_id != portfolio);
                snapshot.portfolios.remove(at);
                self.note_delete(who, took, &portfolio_record, None);
                self.trace
                    .push(format!("{who} deletes portfolio {portfolio}"));
            }
            _ => return,
        }
        save_ledger(&self.macs[who], &snapshot);
    }

    /// Carries out one waiting command of a Mac, watching what it does to the cloud.
    fn command(&mut self, who: usize) {
        let before: BTreeMap<String, String> = self
            .cloud
            .names()
            .into_iter()
            .filter_map(|name| version(&self.cloud, &name).map(|v| (name, v)))
            .collect();
        if !self.macs[who].core.transport_mut().run_command() {
            return;
        }
        for name in self.cloud.names() {
            if let Some(now) = version(&self.cloud, &name)
                && before.get(&name) != Some(&now)
            {
                self.own[who].insert(name, now);
            }
        }
        for (name, held) in &before {
            if self.cloud.record(name).is_some() {
                continue;
            }
            self.trace
                .push(format!("{who}'s delete of {name} reaches the cloud"));
            // The newest delete this Mac's user made that took it.
            let Some(made) = self
                .deletes
                .iter()
                .rev()
                .find(|delete| delete.by == who && delete.took.contains(name))
            else {
                continue;
            };
            let went_with_its_parent = made.within.as_ref().is_some_and(|parent| {
                self.deletes
                    .iter()
                    .any(|delete| delete.by == who && delete.took.contains(parent))
            });
            if made.unseen.get(name) == Some(held)
                && !went_with_its_parent
                && self.destroyed.is_none()
            {
                self.destroyed = Some(format!("{who} destroyed an unseen upload of {name}"));
            }
        }
    }

    fn event(&mut self, who: usize) {
        if let Some(event) = self.macs[who].core.transport_mut().take_event() {
            self.macs[who].deliver(event);
        }
    }

    /// The app gets round to the oldest batch it was handed.
    /// Notes which of iCloud's versions the Mac now has on screen.
    fn note_shown(&mut self, who: usize) {
        let store = self.macs[who].store.lock().unwrap();
        for name in self.cloud.names() {
            let Some(current) = version(&self.cloud, &name) else {
                continue;
            };
            let key = (name, current);
            if self.shown[who].contains(&key) {
                continue;
            }
            let parsed = RecordName::parse(&key.0).unwrap();
            if let Ok(Load::Found(row)) = store.load_projected(parsed.kind, &parsed.id)
                && row.hash == key.1
            {
                self.shown[who].insert(key);
            }
        }
    }

    fn apply(&mut self, who: usize) {
        if self.macs[who].unapplied.is_empty() {
            return;
        }
        let id = self.macs[who].unapplied.remove(0);
        let batch = self.macs[who]
            .batches
            .iter()
            .find(|batch| batch.id == id)
            .cloned()
            .unwrap();
        self.macs[who].apply_to_store(&batch);
        self.macs[who].core.remote_applied(id);
        for effect in self.macs[who].core.take_effects() {
            if let Effect::RemoteChanges(batch) = effect {
                self.macs[who].unapplied.push(batch.id);
                self.macs[who].batches.push(batch);
            }
        }
    }

    /// The app is quit with whatever was in flight, and launched again.
    fn restart(&mut self, who: usize) {
        let offline = self.offline[who];
        let mac = &mut self.macs[who];
        mac.relaunch(&self.cloud, NAMES[who]);
        mac.core.transport_mut().manual = true;
        mac.core.transport_mut().offline = offline;
        mac.unapplied.clear();
        mac.batches.clear();
        mac.core.start();
        if offline {
            mac.deliver(TransportEvent::Network { available: false });
        }
    }

    fn set_offline(&mut self, who: usize, offline: bool) {
        self.offline[who] = offline;
        self.macs[who].core.transport_mut().offline = offline;
        self.trace.push(format!("{who} offline: {offline}"));
        self.macs[who].deliver(TransportEvent::Network {
            available: !offline,
        });
    }

    fn step(&mut self, dice: &mut Dice) {
        let who = dice.roll(3);
        match dice.roll(25) {
            0..=3 => self.user_edit(who, dice),
            4..=9 => self.command(who),
            10..=15 => self.event(who),
            17 => self.macs[who].core.tick(),
            18 => self.macs[who].core.poll(),
            19 => self.macs[who].core.request_sync(),
            20 => self.macs[who].advance((dice.roll(30) as i64) * 1000),
            21 if dice.roll(2) == 0 => self.set_offline(who, !self.offline[who]),
            22 if dice.roll(3) == 0 => {
                self.trace.push(format!("{who} restarts"));
                self.restart(who);
            }
            23 if dice.roll(4) == 0 => {
                let fault = match dice.roll(3) {
                    0 => Fault::Send(ErrorKind::Network, None),
                    1 => Fault::SendThrows(ErrorKind::Unknown),
                    _ => Fault::Fetch(ErrorKind::Network),
                };
                self.trace.push(format!("fault: {fault:?}"));
                self.cloud.inject(fault);
            }
            _ => self.apply(who),
        }
        self.note_shown(who);
    }

    /// Everyone online with nothing held back, until nothing moves.
    fn quiet(&mut self) {
        for who in 0..3 {
            self.macs[who].hold_applies = false;
            if self.offline[who] {
                self.set_offline(who, false);
            }
            while !self.macs[who].unapplied.is_empty() {
                self.apply(who);
            }
        }
        for _ in 0..12 {
            for who in 0..3 {
                // Past any retry back-off a run of failures has built up.
                self.macs[who].advance(3_600_000);
                self.macs[who].core.request_sync();
                for turn in 0.. {
                    assert!(turn < 400, "{who} never settles");
                    while self.macs[who].core.transport_mut().has_queued() {
                        self.command(who);
                    }
                    let events = self.macs[who].core.transport_mut().take_events();
                    if events.is_empty() && !self.macs[who].core.transport_mut().has_queued() {
                        break;
                    }
                    for event in events {
                        self.macs[who].deliver(event);
                    }
                }
                self.macs[who].run();
            }
        }
    }

    fn check_end(&self) -> Result<(), String> {
        if let Some(why) = &self.destroyed {
            return Err(why.clone());
        }
        for (who, mac) in self.macs.iter().enumerate() {
            let queued = mac.outbox();
            if !queued.is_empty() {
                return Err(format!("{who} still queues {queued:?}"));
            }
        }
        let first = holds(&self.macs[0]);
        for (who, mac) in self.macs.iter().enumerate().skip(1) {
            let theirs = holds(mac);
            if theirs != first {
                return Err(format!(
                    "0 and {who} differ:\n  {first:?}\n  {theirs:?}\n  cloud {:?}",
                    self.cloud.names()
                ));
            }
        }
        // A Mac with nothing, handed everything the cloud holds.
        let mut fresh = mac(&self.cloud, "Mac D", "acct", Some("acct"));
        fresh.apply = true;
        fresh.core.start();
        fresh.run();
        let theirs = holds(&fresh);
        if theirs != first {
            return Err(format!(
                "a Mac fetching everything differs:\n  {first:?}\n  {theirs:?}\n  cloud {:?}",
                self.cloud.names()
            ));
        }
        Ok(())
    }
}

fn holds(mac: &Mac) -> Holds {
    let mut lists: Vec<(u64, String)> = rows(mac, "watchlist")
        .iter()
        .map(|row| (row["id"].as_u64().unwrap(), row["name"].to_string()))
        .collect();
    lists.sort();
    let mut layouts: Vec<(String, Vec<(u64, String)>)> = rows(mac, "saved_view")
        .iter()
        .map(|row| {
            let mut drawings: Vec<(u64, String)> = row["charts"][0]["drawings"]
                .as_array()
                .map(|list| list.iter().map(|d| (drawing_id(d), price_of(d))).collect())
                .unwrap_or_default();
            drawings.sort();
            (row["name"].to_string(), drawings)
        })
        .collect();
    layouts.sort();
    let snapshot = ledger(mac);
    let mut portfolios: Vec<(String, Vec<(String, String)>)> = snapshot
        .portfolios
        .iter()
        .map(|portfolio| {
            let mut transactions: Vec<(String, String)> = snapshot
                .transactions
                .iter()
                .filter(|tx| tx.portfolio_id == portfolio.id)
                .map(|tx| (tx.notes.clone(), tx.quantity.to_string()))
                .collect();
            transactions.sort();
            (portfolio.name.clone(), transactions)
        })
        // Every Mac starts with a portfolio of its own, empty unless something was put in it.
        .filter(|(_, transactions)| !transactions.is_empty())
        .collect();
    portfolios.sort();
    Holds {
        lists,
        layouts,
        portfolios,
    }
}

fn run(seed: u64, steps: usize, kind: Kind) -> Result<(), String> {
    let mut dice = Dice(seed.wrapping_mul(7919) + 1);
    let mut world = World::new(kind);
    for mac in &mut world.macs {
        mac.hold_applies = true;
        mac.core.transport_mut().manual = true;
    }
    for _ in 0..steps {
        world.step(&mut dice);
    }
    world.quiet();
    world.check_end().map_err(|why| {
        let keep = std::env::var("SYNC_FUZZ_TRACE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(40);
        let from = world.trace.len().saturating_sub(keep);
        format!("seed {seed}: {why}\n{}", world.trace[from..].join("\n"))
    })
}

/// One seed at a time: each is three databases, and many at once can exhaust a small machine.
fn seeds(range: std::ops::Range<u64>, steps: usize, kind: Kind) {
    let count = range.end - range.start;
    let failures: Vec<String> = range
        .filter_map(|seed| {
            std::panic::catch_unwind(|| run(seed, steps, kind))
                .unwrap_or_else(|_| Err(format!("seed {seed}: panicked")))
                .err()
        })
        .collect();
    let summary: Vec<&str> = failures
        .iter()
        .filter_map(|why| why.lines().next())
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {count} seeds failed\n{}\n\n{}",
        failures.len(),
        summary.join("\n"),
        failures[0]
    );
}

#[test]
fn three_macs_doing_random_things_to_lists_agree_and_lose_nothing_unseen() {
    seeds(0..10, 600, Kind::Lists);
}

#[test]
fn three_macs_doing_random_things_to_layouts_agree_and_lose_nothing_unseen() {
    seeds(0..10, 600, Kind::Layouts);
}

#[test]
fn three_macs_doing_random_things_to_portfolios_agree_and_lose_nothing_unseen() {
    seeds(0..10, 600, Kind::Portfolios);
}

/// Far longer, by hand. `SYNC_FUZZ_FROM` and `SYNC_FUZZ_SEEDS` choose which seeds,
/// `SYNC_FUZZ_KIND` is `lists`, `portfolios` or (by default) layouts, and `SYNC_FUZZ_TRACE` is how
/// much of a failing seed's history to print:
/// `SYNC_FUZZ_REUSE_IDS=1` numbers drawings by counting, as older builds do.
/// `cargo test -p degenview --lib long_random_sync -- --ignored`
#[test]
#[ignore]
fn long_random_sync() {
    let number = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let from = number("SYNC_FUZZ_FROM", 0);
    let kind = match std::env::var("SYNC_FUZZ_KIND").as_deref() {
        Ok("lists") => Kind::Lists,
        Ok("portfolios") => Kind::Portfolios,
        _ => Kind::Layouts,
    };
    seeds(from..from + number("SYNC_FUZZ_SEEDS", 200), 900, kind);
}
