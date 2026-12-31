//! Paper-trading data model: accounts, orders, fills, positions, quotes and the
//! snapshot that persists them. Mirrors `PaperTradingModels.swift` with `Decimal` mapped
//! to `f64`, `UUID` to `u64` and `Date` to epoch milliseconds.

pub mod engine;
pub mod export;
pub mod format;
pub mod integrity;
pub mod note;
pub mod prefs;
pub mod ticket;

#[cfg(test)]
mod currency_tests;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use degenview_market_core::DataSource;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::currency::is_dollar_quote;
use degenview_market_core::market::schedule::Schedule;
use degenview_market_core::market::session;
pub use note::PaperNote;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperCurrency {
    #[default]
    Usd,
    Eur,
    Gbp,
    Jpy,
    Vnd,
    Usdt,
    Usdc,
}

impl PaperCurrency {
    /// The account currency that trades a market quoted in `quote`: US dollars for a dollar or a
    /// dollar coin, else the currency of that code. `None` where paper has no such account.
    pub fn for_quote(quote: &str) -> Option<Self> {
        if is_dollar_quote(quote) {
            return Some(Self::Usd);
        }
        Self::ALL
            .into_iter()
            .find(|currency| currency.code().eq_ignore_ascii_case(quote))
    }

    /// Whether an account in this currency can book a price quoted in `quote` as it stands.
    /// Paper converts nothing, so this is the same money: dollars and dollar coins count as one.
    pub fn books(self, quote: &str) -> bool {
        match Self::for_quote(quote) {
            Some(Self::Usd) => matches!(self, Self::Usd | Self::Usdt | Self::Usdc),
            needed => needed == Some(self),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperAssetClass {
    #[default]
    Stock,
    Crypto,
    Forex,
    Futures,
    Prediction,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperOrderSide {
    #[default]
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperOrderType {
    #[default]
    Market,
    Limit,
    Stop,
    StopLimit,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperTimeInForce {
    Day,
    #[default]
    GoodTilCanceled,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperOrderStatus {
    #[default]
    PendingSubmission,
    Working,
    PartiallyFilled,
    Filled,
    PendingCancel,
    Canceled,
    Rejected,
    Expired,
}

impl PaperOrderStatus {
    pub fn is_working(self) -> bool {
        matches!(self, Self::Working | Self::PartiallyFilled)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperOrderRole {
    #[default]
    Entry,
    TakeProfit,
    StopLoss,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperPositionSide {
    #[default]
    Long,
    Short,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperFillPriceSource {
    #[default]
    BidAsk,
    LastPriceFallback,
    BarFallback,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaperCommissionConfiguration {
    #[default]
    None,
    FixedPerOrder {
        value: f64,
    },
    Percentage {
        value: f64,
    },
    PerContract {
        value: f64,
    },
}

impl PaperCommissionConfiguration {
    /// What an order at `price` pays for each unit of its quantity, and what it pays once.
    pub fn rates(self, price: f64, instrument: &PaperInstrument) -> (f64, f64) {
        match self {
            Self::None => (0.0, 0.0),
            Self::FixedPerOrder { value } => (0.0, value),
            Self::Percentage { value } => {
                (price * instrument.contract_multiplier * value / 100.0, 0.0)
            }
            Self::PerContract { value } => (value, 0.0),
        }
    }

    /// The commission of `quantity` at `price`.
    pub fn of(self, quantity: f64, price: f64, instrument: &PaperInstrument) -> f64 {
        let (each, once) = self.rates(price, instrument);
        quantity * each + once
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperLeverageConfiguration {
    #[serde(default = "one")]
    pub stocks: f64,
    #[serde(default = "one")]
    pub crypto: f64,
    #[serde(default = "one")]
    pub forex: f64,
    #[serde(default = "one")]
    pub futures: f64,
    #[serde(default = "one")]
    pub prediction: f64,
}

fn one() -> f64 {
    1.0
}

impl Default for PaperLeverageConfiguration {
    fn default() -> Self {
        Self {
            stocks: 1.0,
            crypto: 1.0,
            forex: 1.0,
            futures: 1.0,
            prediction: 1.0,
        }
    }
}

impl PaperLeverageConfiguration {
    pub fn leverage(self, asset_class: PaperAssetClass) -> f64 {
        match asset_class {
            PaperAssetClass::Stock => self.stocks,
            PaperAssetClass::Crypto => self.crypto,
            PaperAssetClass::Forex => self.forex,
            PaperAssetClass::Futures => self.futures,
            PaperAssetClass::Prediction => self.prediction,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperAccountSettings {
    #[serde(default)]
    pub commission: PaperCommissionConfiguration,
    #[serde(default)]
    pub leverage: PaperLeverageConfiguration,
    #[serde(default)]
    pub slippage_ticks: f64,
    #[serde(default = "truth")]
    pub show_positions_on_chart: bool,
    #[serde(default = "truth")]
    pub show_orders_on_chart: bool,
    #[serde(default = "truth")]
    pub show_executions_on_chart: bool,
    #[serde(default)]
    pub instant_order_placement: bool,
}

fn truth() -> bool {
    true
}

impl Default for PaperAccountSettings {
    fn default() -> Self {
        Self {
            commission: PaperCommissionConfiguration::None,
            leverage: PaperLeverageConfiguration::default(),
            slippage_ticks: 0.0,
            show_positions_on_chart: true,
            show_orders_on_chart: true,
            show_executions_on_chart: true,
            instant_order_placement: false,
        }
    }
}

/// A tradable instrument, keyed by a source-qualified identity.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperInstrument {
    /// Stable identity: `"<source>:<symbol>"`.
    pub key: String,
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub display_name: String,
    pub source: DataSource,
    #[serde(default)]
    pub asset_class: PaperAssetClass,
    #[serde(default)]
    pub tick_size: f64,
    #[serde(default)]
    pub minimum_quantity: f64,
    #[serde(default)]
    pub quantity_increment: f64,
    #[serde(default = "one")]
    pub contract_multiplier: f64,
    #[serde(default = "one")]
    pub point_value: f64,
    /// Epoch milliseconds; None for instruments that never expire.
    #[serde(default)]
    pub expiration: Option<i64>,
}

impl PaperInstrument {
    /// An instrument for a charted market, with per-source tick/quantity defaults.
    pub fn chart(
        symbol: impl Into<String>,
        display_name: impl Into<String>,
        source: DataSource,
    ) -> Self {
        let symbol = symbol.into();
        // Shares and contracts are whole; a currency pair is traded in any amount.
        let kind = source.contract_kind(&symbol);
        let whole_units = kind.map_or(source.trades_whole_units(&symbol), |kind| {
            kind == ContractKind::Future
        });
        let asset_class = match kind {
            Some(ContractKind::Future) => PaperAssetClass::Futures,
            Some(ContractKind::Currency) => PaperAssetClass::Forex,
            None if whole_units => PaperAssetClass::Stock,
            None if source.is_prediction_market() => PaperAssetClass::Prediction,
            None => PaperAssetClass::Crypto,
        };
        // A market whose tick is known is counted in it, one whose quoted places are known in
        // them; any other has no tick of its own here, and is counted finely enough for any price.
        // A premium is quoted for one share of the hundred a contract is on, and the contract ends
        // with the session of its expiry date.
        let option = source.option(&symbol);
        let multiplier = source.money_point_value(&symbol);
        let expiration = option.map(|option| session::close_ms(option.expiry_day));
        let tick_size = match source {
            DataSource::Polymarket => 0.001,
            DataSource::Kalshi => 0.01,
            _ => source
                .min_tick(&symbol)
                .or_else(|| {
                    source
                        .quoted_decimals(&symbol)
                        .map(|places| 1.0 / 10f64.powi(i32::from(places)))
                })
                .unwrap_or(0.000_000_01),
        };
        let (minimum_quantity, quantity_increment) = if whole_units {
            (1.0, 1.0)
        } else {
            (0.000_000_01, 0.000_000_01)
        };
        Self {
            key: format!("{}:{}", source.display_name(), symbol),
            symbol,
            display_name: display_name.into(),
            source,
            asset_class,
            tick_size,
            minimum_quantity,
            quantity_increment,
            contract_multiplier: multiplier,
            point_value: multiplier,
            expiration,
        }
    }

    /// `quantity` on the market's quantity grid. Sums of fills drift off it in binary floating
    /// point (0.1 + 0.1 + 0.1 - 0.3 is not 0), and a position must still come out flat, or
    /// closed rather than reversed, when its fills add up to nothing.
    pub fn snap_quantity(&self, quantity: f64) -> f64 {
        ticket::rounded_to_increment(quantity, self.quantity_increment)
    }

    /// `price` after `ticks` of slippage against an order of `side`.
    pub fn slipped_price(&self, price: f64, side: PaperOrderSide, ticks: f64) -> f64 {
        let slip = ticks * self.tick_size;
        if side.is_buy() {
            price + slip
        } else {
            price - slip
        }
    }

    /// The price an order entering at `entry` is held to its funds at: with the slippage of a
    /// type that fills at the market, where that makes it dearer. A limit never fills past its
    /// price.
    pub fn funding_price(
        &self,
        entry: f64,
        side: PaperOrderSide,
        kind: PaperOrderType,
        slippage_ticks: f64,
    ) -> f64 {
        match kind {
            PaperOrderType::Market | PaperOrderType::Stop => {
                entry.max(self.slipped_price(entry, side, slippage_ticks))
            }
            PaperOrderType::Limit | PaperOrderType::StopLimit => entry,
        }
    }

    /// When a day order placed at `placed_ms` expires: at the last close of the first date that
    /// has one after it, where the exchange's hours are known ([`DataSource::schedule`], and the
    /// session of a US or Toronto listing); at the 17:00 New York rollover for a currency pair or
    /// a US future; else at the end of its day on the clock the market's bars are cut on
    /// ([`DataSource::market_grid`]), the next weekday's where the market rests at weekends.
    pub fn day_order_end(&self, placed_ms: i64) -> i64 {
        if let Some(close) = self
            .source
            .schedule(&self.symbol)
            .and_then(|schedule| next_final_close_ms(schedule, placed_ms))
        {
            return close;
        }
        let grid = self.source.market_grid(&self.symbol);
        if matches!(grid, Grid::UsEquities | Grid::CboeFull | Grid::Toronto) {
            let exchange = grid.exchanges();
            let mut day = session::local_day(placed_ms);
            while !exchange.is_trading_day(day) || placed_ms >= exchange.close_ms(day) {
                day += 1;
            }
            return exchange.close_ms(day);
        }
        // dxFeed's futures are cut on the UTC clock, and trade on New York's like any other.
        if grid.is_forex_day()
            || matches!(
                self.asset_class,
                PaperAssetClass::Forex | PaperAssetClass::Futures
            )
        {
            let mut day = session::forex::trading_day(placed_ms);
            while !session::forex::is_trading_day(day) {
                day += 1;
            }
            return session::forex::day_open_ms(day + 1);
        }
        // Midnight of the clock the market keeps: no zone is offset by less than a quarter hour.
        const STEP_MS: i64 = 900_000;
        let rests_at_weekends = self.source.open_week(&self.symbol, grid).days <= 5;
        let mut day = grid.trading_day(placed_ms);
        while rests_at_weekends && !session::is_weekday(day) {
            day += 1;
        }
        let mut end = (placed_ms.div_euclid(STEP_MS) + 1) * STEP_MS;
        while grid.trading_day(end) <= day {
            end += STEP_MS;
        }
        end
    }

    /// Whether a stored copy values a point as the market does. An earlier build booked every
    /// future at one.
    pub fn point_value_is_current(&self) -> bool {
        let value = self.source.money_point_value(&self.symbol);
        self.contract_multiplier == value && self.point_value == value
    }

    /// The market's name as it is shown: `EURUSD` for the `eurusd` Tiingo files it under. The
    /// raw `symbol` is the id, which is not always how a name is written, and where it says
    /// nothing at all the market goes by [`Self::display_name`].
    pub fn written(&self) -> String {
        match self.given_name() {
            Some(name) if self.source.is_opaque(&self.symbol) => name.to_owned(),
            _ => self.source.readable_symbol(&self.symbol),
        }
    }

    /// [`Self::display_name`], where it is more than the id over again.
    pub fn given_name(&self) -> Option<&str> {
        Some(self.display_name.as_str()).filter(|name| !name.is_empty() && *name != self.symbol)
    }

    /// What the market's prices are written in. Read from the market every time and never
    /// stored: rows written by earlier builds say dollars for every market.
    pub fn price_unit(&self) -> String {
        self.source.price_currency(&self.symbol)
    }

    /// What its value, profit and margin are counted in; not [`Self::price_unit`] for a price
    /// in cents.
    pub fn money_currency(&self) -> String {
        self.source.money_currency(&self.symbol)
    }

    /// The price a given one means. A step written in fewer places than it has (a Treasury's,
    /// [`Contract::typed`]) is that step, so a price can be given as the app shows it.
    ///
    /// [`Contract::typed`]: degenview_market_core::market::contract::Contract::typed
    pub fn typed_price(&self, value: f64) -> f64 {
        self.source
            .contract(&self.symbol)
            .map_or(value, |contract| contract.typed(value))
    }
}

/// The last session close of the first date that has one after `from_ms`.
fn next_final_close_ms(schedule: &Schedule, from_ms: i64) -> Option<i64> {
    const DAY_MS: i64 = 86_400_000;
    const HOUR_MS: i64 = 3_600_000;
    let close =
        (0..=7).find_map(|days| schedule.last_close_ms(from_ms, from_ms + days * DAY_MS + 1))?;
    // That is counted on the clock's reading at `from_ms`, an hour off when the clocks change in
    // between. Asked again from the same day, it is exact.
    let near = close - 2 * HOUR_MS;
    schedule.last_close_ms(near, near + 1).or(Some(close))
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperAccount {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub base_currency: PaperCurrency,
    #[serde(default)]
    pub initial_balance: f64,
    #[serde(default)]
    pub cash_balance: f64,
    #[serde(default)]
    pub realized_pnl: f64,
    #[serde(default)]
    pub settings: PaperAccountSettings,
    #[serde(default)]
    pub created_at: i64,
}

impl PaperAccount {
    /// Refuses a market this account cannot book: see [`PaperCurrency::books`].
    pub fn check_currency(&self, instrument: &PaperInstrument) -> Result<(), PaperTradingError> {
        let quote = instrument.money_currency();
        if self.base_currency.books(&quote) {
            Ok(())
        } else {
            Err(PaperTradingError::CurrencyMismatch {
                quote,
                account: self.base_currency,
            })
        }
    }

    #[cfg(test)]
    pub fn new(id: u64, name: impl Into<String>, created_at: i64) -> Self {
        Self {
            id,
            name: name.into(),
            base_currency: PaperCurrency::Usd,
            initial_balance: 100_000.0,
            cash_balance: 100_000.0,
            realized_pnl: 0.0,
            settings: PaperAccountSettings::default(),
            created_at,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperOrderRequest {
    pub account_id: u64,
    pub instrument: PaperInstrument,
    pub side: PaperOrderSide,
    #[serde(default)]
    pub kind: PaperOrderType,
    pub quantity: f64,
    #[serde(default)]
    pub limit_price: Option<f64>,
    #[serde(default)]
    pub stop_price: Option<f64>,
    #[serde(default)]
    pub time_in_force: PaperTimeInForce,
    #[serde(default)]
    pub take_profit: Option<f64>,
    #[serde(default)]
    pub stop_loss: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PaperOrderChanges {
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub limit_price: Option<f64>,
    #[serde(default)]
    pub stop_price: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperOrder {
    pub id: u64,
    pub account_id: u64,
    pub instrument: PaperInstrument,
    #[serde(default)]
    pub side: PaperOrderSide,
    #[serde(default)]
    pub kind: PaperOrderType,
    pub original_quantity: f64,
    #[serde(default)]
    pub filled_quantity: f64,
    #[serde(default)]
    pub average_fill_price: Option<f64>,
    #[serde(default)]
    pub limit_price: Option<f64>,
    #[serde(default)]
    pub stop_price: Option<f64>,
    #[serde(default)]
    pub time_in_force: PaperTimeInForce,
    #[serde(default)]
    pub status: PaperOrderStatus,
    #[serde(default)]
    pub role: PaperOrderRole,
    #[serde(default)]
    pub parent_order_id: Option<u64>,
    #[serde(default)]
    pub oco_group_id: Option<u64>,
    #[serde(default)]
    pub stop_triggered: bool,
    #[serde(default)]
    pub reserved_margin: f64,
    #[serde(default)]
    pub rejection_reason: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// The take profit and stop loss an entry arms when it fills, kept on the order so an entry
    /// that waits for its price still gets them.
    #[serde(default)]
    pub take_profit: Option<f64>,
    #[serde(default)]
    pub stop_loss: Option<f64>,
}

impl PaperOrder {
    pub fn remaining_quantity(&self) -> f64 {
        (self.original_quantity - self.filled_quantity).max(0.0)
    }

    /// Whether this is a day order whose trading day is over at `now_ms`.
    pub fn day_is_over(&self, now_ms: i64) -> bool {
        self.time_in_force == PaperTimeInForce::Day
            && now_ms >= self.instrument.day_order_end(self.created_at)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperFill {
    pub id: u64,
    pub order_id: u64,
    pub account_id: u64,
    pub instrument: PaperInstrument,
    #[serde(default)]
    pub side: PaperOrderSide,
    pub quantity: f64,
    pub price: f64,
    #[serde(default)]
    pub commission: f64,
    #[serde(default)]
    pub price_source: PaperFillPriceSource,
    /// Epoch milliseconds.
    pub timestamp: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperPosition {
    pub account_id: u64,
    pub instrument: PaperInstrument,
    #[serde(default)]
    pub signed_quantity: f64,
    #[serde(default)]
    pub average_entry_price: f64,
    #[serde(default)]
    pub realized_gross_pnl: f64,
    #[serde(default)]
    pub commissions: f64,
    #[serde(default)]
    pub opened_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl PaperPosition {
    pub fn side(&self) -> PaperPositionSide {
        if self.signed_quantity >= 0.0 {
            PaperPositionSide::Long
        } else {
            PaperPositionSide::Short
        }
    }

    pub fn quantity(&self) -> f64 {
        self.signed_quantity.abs()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperQuote {
    pub instrument_key: String,
    #[serde(default)]
    pub bid: Option<f64>,
    #[serde(default)]
    pub ask: Option<f64>,
    #[serde(default)]
    pub last: Option<f64>,
    /// Epoch milliseconds.
    pub timestamp: i64,
    #[serde(default = "truth")]
    pub is_market_open: bool,
}

impl PaperQuote {
    /// The price a side would execute at, and which source produced it.
    pub fn executable_price(&self, side: PaperOrderSide) -> Option<(f64, PaperFillPriceSource)> {
        match side {
            PaperOrderSide::Buy => {
                if let Some(ask) = self.ask {
                    return Some((ask, PaperFillPriceSource::BidAsk));
                }
            }
            PaperOrderSide::Sell => {
                if let Some(bid) = self.bid {
                    return Some((bid, PaperFillPriceSource::BidAsk));
                }
            }
        }
        self.last
            .map(|last| (last, PaperFillPriceSource::LastPriceFallback))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperOrderEventKind {
    #[default]
    Placed,
    Accepted,
    PartiallyFilled,
    Filled,
    Modified,
    Canceled,
    Rejected,
    Expired,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperOrderEvent {
    pub id: u64,
    pub order_id: u64,
    pub account_id: u64,
    #[serde(default)]
    pub kind: PaperOrderEventKind,
    /// Epoch milliseconds.
    pub timestamp: i64,
    /// The sentence as written when it happened, in English: for the exports and MCP.
    #[serde(default)]
    pub message: String,
    /// What happened, for the table to write in the language in use. A line written before notes
    /// existed has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<PaperNote>,
    pub order: PaperOrder,
}

impl PaperOrderEvent {
    /// What the history says, in the language in use.
    pub fn text(&self) -> String {
        self.note
            .as_ref()
            .map_or_else(|| self.message.clone(), PaperNote::text)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperClosedTrade {
    pub id: u64,
    pub account_id: u64,
    pub instrument: PaperInstrument,
    #[serde(default)]
    pub side: PaperPositionSide,
    /// Epoch milliseconds.
    pub entry_timestamp: i64,
    #[serde(default)]
    pub exit_timestamp: i64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub quantity: f64,
    pub gross_pnl: f64,
    #[serde(default)]
    pub commission: f64,
}

impl PaperClosedTrade {
    pub fn net_pnl(&self) -> f64 {
        self.gross_pnl - self.commission
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperJournalEntry {
    pub id: u64,
    pub account_id: u64,
    /// Epoch milliseconds.
    pub timestamp: i64,
    /// The sentence as written when it happened, in English.
    pub message: String,
    /// What happened; see [`PaperOrderEvent::note`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<PaperNote>,
}

impl PaperJournalEntry {
    /// What the journal says, in the language in use.
    pub fn text(&self) -> String {
        self.note
            .as_ref()
            .map_or_else(|| self.message.clone(), PaperNote::text)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PaperAccountMetrics {
    #[serde(default)]
    pub balance: f64,
    #[serde(default)]
    pub equity: f64,
    #[serde(default)]
    pub realized_pnl: f64,
    #[serde(default)]
    pub unrealized_pnl: f64,
    #[serde(default)]
    pub position_margin: f64,
    #[serde(default)]
    pub orders_margin: f64,
    #[serde(default)]
    pub available_funds: f64,
    #[serde(default)]
    pub margin_buffer: f64,
}

/// The persisted paper-trading store contents, one document per collection.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PaperTradingSnapshot {
    #[serde(default)]
    pub accounts: Vec<PaperAccount>,
    #[serde(default)]
    pub selected_account_id: Option<u64>,
    #[serde(default)]
    pub orders: Vec<PaperOrder>,
    #[serde(default)]
    pub fills: Vec<PaperFill>,
    #[serde(default)]
    pub positions: Vec<PaperPosition>,
    #[serde(default)]
    pub order_events: Vec<PaperOrderEvent>,
    #[serde(default)]
    pub closed_trades: Vec<PaperClosedTrade>,
    #[serde(default)]
    pub journal: Vec<PaperJournalEntry>,
    #[serde(default)]
    pub quotes: HashMap<String, PaperQuote>,
}

impl PaperTradingSnapshot {
    /// How much working entry orders of `side` on the instrument already count as closing its
    /// position: those older than `before`, or all of them for an order not placed yet.
    pub fn claimed_quantity(
        &self,
        account_id: u64,
        instrument_key: &str,
        side: PaperOrderSide,
        before: Option<&PaperOrder>,
    ) -> f64 {
        self.orders
            .iter()
            .filter(|other| {
                other.account_id == account_id
                    && other.instrument.key == instrument_key
                    && other.side == side
                    && other.role == PaperOrderRole::Entry
                    && other.status.is_working()
                    && before.is_none_or(|order| {
                        (other.created_at, other.id) < (order.created_at, order.id)
                    })
            })
            .map(PaperOrder::remaining_quantity)
            .sum()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "error", content = "detail", rename_all = "snake_case")]
pub enum PaperTradingError {
    AccountNotFound,
    OrderNotFound,
    InvalidTransition,
    InvalidQuantity(String),
    InvalidPrice(String),
    StaleMarketData,
    NoMarketData,
    /// The market is priced in money the account does not hold, and paper converts nothing.
    CurrencyMismatch {
        quote: String,
        account: PaperCurrency,
    },
    InsufficientFunds {
        required: f64,
        available: f64,
    },
    UnsupportedSymbol,
}

impl PaperTradingError {
    /// The reason in English, as stored with an order and given to MCP.
    pub fn message(&self) -> String {
        match self {
            Self::AccountNotFound => "Paper account not found.".to_owned(),
            Self::OrderNotFound => "Paper order not found.".to_owned(),
            Self::InvalidTransition => "The order can no longer be changed.".to_owned(),
            Self::InvalidQuantity(message) | Self::InvalidPrice(message) => message.clone(),
            Self::StaleMarketData => {
                "Order cannot be simulated reliably because market data is stale.".to_owned()
            }
            Self::NoMarketData => "No executable market price is available.".to_owned(),
            Self::CurrencyMismatch { quote, account } => match PaperCurrency::for_quote(quote) {
                Some(needed) => format!(
                    "This market is priced in {quote} and the paper account is in {}. Use a {} paper account to trade it.",
                    account.code(),
                    needed.code()
                ),
                None => format!(
                    "This market is priced in {quote}. There is no {quote} paper account, so it cannot be traded."
                ),
            },
            Self::InsufficientFunds {
                required,
                available,
            } => format!(
                "Order rejected: insufficient available funds. Required margin: {required:.2}; available funds: {available:.2}."
            ),
            Self::UnsupportedSymbol => "This symbol is not supported by Paper Trading.".to_owned(),
        }
    }

    /// The reason in the language in use, for what the person reads. A message a check wrote
    /// itself (a quantity or price that is not allowed) stays as it was written.
    pub fn text(&self) -> String {
        match self {
            Self::AccountNotFound => tr!("Paper account not found.").to_owned(),
            Self::OrderNotFound => tr!("Paper order not found.").to_owned(),
            Self::InvalidTransition => tr!("The order can no longer be changed.").to_owned(),
            Self::InvalidQuantity(message) | Self::InvalidPrice(message) => message.clone(),
            Self::StaleMarketData => {
                tr!("Order cannot be simulated reliably because market data is stale.").to_owned()
            }
            Self::NoMarketData => tr!("No executable market price is available.").to_owned(),
            Self::CurrencyMismatch { quote, account } => match PaperCurrency::for_quote(quote) {
                Some(needed) => tr!(
                    "This market is priced in {quote} and the paper account is in {account}. Use a {needed} paper account to trade it.",
                    quote = quote,
                    account = account.code(),
                    needed = needed.code()
                ),
                None => tr!(
                    "This market is priced in {quote}. There is no {quote} paper account, so it cannot be traded.",
                    quote = quote
                ),
            },
            Self::InsufficientFunds {
                required,
                available,
            } => tr!(
                "Order rejected: insufficient available funds. Required margin: {required}; available funds: {available}.",
                required = format!("{required:.2}"),
                available = format!("{available:.2}")
            ),
            Self::UnsupportedSymbol => {
                tr!("This symbol is not supported by Paper Trading.").to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::market::price_step;

    fn instrument(source: DataSource) -> PaperInstrument {
        PaperInstrument::chart("BTCUSDT", "Bitcoin", source)
    }

    #[test]
    fn a_market_is_counted_in_the_tick_its_exchange_publishes() {
        let chart =
            || PaperInstrument::chart("PAPERSTEPUSDT", "PAPERSTEPUSDT", DataSource::Binance);
        assert_eq!(chart().tick_size, 0.000_000_01);
        price_step::publish(DataSource::Binance, "PAPERSTEPUSDT", 0.5);
        assert_eq!(chart().tick_size, 0.5);
    }

    #[test]
    fn instrument_asset_class_and_defaults() {
        let stock = instrument(DataSource::Alpaca);
        assert_eq!(stock.asset_class, PaperAssetClass::Stock);
        assert_eq!(stock.tick_size, 0.000_000_01);
        assert_eq!(stock.minimum_quantity, 1.0);

        let crypto = instrument(DataSource::Binance);
        assert_eq!(crypto.asset_class, PaperAssetClass::Crypto);

        let prediction = instrument(DataSource::Polymarket);
        assert_eq!(prediction.asset_class, PaperAssetClass::Prediction);
        assert_eq!(prediction.tick_size, 0.001);
    }

    #[test]
    fn a_yahoo_future_is_counted_in_whole_contracts_and_a_currency_pair_in_any_amount() {
        let chart = |symbol| PaperInstrument::chart(symbol, symbol, DataSource::Yahoo);
        let gold = chart("GC=F");
        assert_eq!(gold.asset_class, PaperAssetClass::Futures);
        assert_eq!((gold.tick_size, gold.minimum_quantity), (0.1, 1.0));
        assert_eq!(chart("ES=F").tick_size, 0.25);
        assert_eq!(chart("ZN=F").tick_size, 1.0 / 64.0);
        let euro = chart("EURUSD=X");
        assert_eq!(euro.asset_class, PaperAssetClass::Forex);
        assert_eq!(
            (euro.tick_size, euro.minimum_quantity),
            (0.000_01, 0.000_000_01)
        );
        assert_eq!(chart("AAPL").asset_class, PaperAssetClass::Stock);
    }

    #[test]
    fn a_day_order_lasts_until_its_market_s_trading_day_ends() {
        // Friday 18 December 2026; New York is five hours behind UTC.
        let utc = |day: i64, hour: i64| 1_797_552_000_000 + day * 86_400_000 + hour * 3_600_000;
        let share = PaperInstrument::chart("AAPL", "AAPL", DataSource::Yahoo);
        // Placed in the session: its 16:00 close. After the close: Monday's.
        assert_eq!(share.day_order_end(utc(0, 20)), utc(0, 21));
        assert_eq!(share.day_order_end(utc(0, 22)), utc(3, 21));

        let euro = PaperInstrument::chart("EURUSD=X", "EURUSD", DataSource::Yahoo);
        // Wednesday morning: Wednesday's 17:00 rollover. Friday evening: Monday's.
        assert_eq!(euro.day_order_end(utc(-2, 15)), utc(-2, 22));
        assert_eq!(euro.day_order_end(utc(0, 23)), utc(3, 22));

        let coin = instrument(DataSource::Binance);
        assert_eq!(coin.day_order_end(utc(0, 20)), utc(1, 0));

        // A CME future's day ends at 17:00 New York, not at midnight UTC.
        let future = PaperInstrument::chart("ES=F", "ES=F", DataSource::Yahoo);
        assert_eq!(future.day_order_end(utc(-2, 15)), utc(-2, 22));
        assert_eq!(future.day_order_end(utc(-2, 23)), utc(-1, 22));

        // dxFeed's bars are cut on the UTC clock; its futures still trade on New York's.
        let dxfeed = PaperInstrument::chart("/ES", "/ES", DataSource::DxFeed);
        assert_eq!(dxfeed.day_order_end(utc(-2, 15)), utc(-2, 22));

        // Placed on Saturday in Paris: until Monday's 17:30 close, not ending before it opens.
        let half_hour = 1_800_000;
        let paris = PaperInstrument::chart("DCAM.PA", "DCAM.PA", DataSource::Yahoo);
        assert_eq!(paris.day_order_end(utc(1, 12)), utc(3, 16) + half_hour);
        // Over a weekend the clocks change on (28 March 2027), still 17:30 there.
        assert_eq!(paris.day_order_end(utc(98, 18)), utc(101, 15) + half_hour);

        // Hanoi, in the morning session: that day's 14:45 close. On Friday after it: Monday's.
        let quarter = 900_000;
        let hanoi = PaperInstrument::chart("FPT", "FPT", DataSource::Vci);
        assert_eq!(hanoi.day_order_end(utc(0, 3)), utc(0, 7) + 3 * quarter);
        assert_eq!(hanoi.day_order_end(utc(0, 9)), utc(3, 7) + 3 * quarter);
    }

    #[test]
    fn a_yahoo_future_is_worth_its_contract_size_a_point() {
        // Dollars a whole point, from each exchange's contract unit. Corn, wheat, soybeans and
        // soybean oil are quoted in cents: 5,000 bushels and 60,000 pounds of a cent.
        for (symbol, value) in [
            ("ES=F", 50.0),
            ("NQ=F", 20.0),
            ("YM=F", 5.0),
            ("RTY=F", 50.0),
            ("GC=F", 100.0),
            ("SI=F", 5_000.0),
            ("CL=F", 1_000.0),
            ("BZ=F", 1_000.0),
            ("NG=F", 10_000.0),
            ("HG=F", 25_000.0),
            ("PL=F", 50.0),
            ("PA=F", 100.0),
            ("ZT=F", 2_000.0),
            ("ZF=F", 1_000.0),
            ("ZN=F", 1_000.0),
            ("ZB=F", 1_000.0),
            ("ZC=F", 50.0),
            ("ZW=F", 50.0),
            ("KE=F", 50.0),
            ("ZS=F", 50.0),
            ("ZM=F", 100.0),
            ("ZL=F", 600.0),
        ] {
            let future = PaperInstrument::chart(symbol, symbol, DataSource::Yahoo);
            assert_eq!(
                (future.contract_multiplier, future.point_value),
                (value, value),
                "{symbol}"
            );
            assert_eq!(future.money_currency(), "USD", "{symbol}");
        }
        let corn = PaperInstrument::chart("ZC=F", "Corn", DataSource::Yahoo);
        assert_eq!(corn.price_unit(), "USX");
    }

    #[test]
    fn a_dxfeed_future_is_whole_contracts_of_its_size() {
        let chart = |symbol| PaperInstrument::chart(symbol, symbol, DataSource::DxFeed);
        let micro = chart("/MNQH27:XCME");
        assert_eq!(micro.asset_class, PaperAssetClass::Futures);
        assert_eq!((micro.tick_size, micro.minimum_quantity), (0.25, 1.0));
        assert_eq!((micro.contract_multiplier, micro.point_value), (2.0, 2.0));
        let corn = chart("/ZCH27:XCBT");
        assert_eq!(
            (corn.point_value, corn.money_currency().as_str()),
            (50.0, "USD")
        );
    }

    #[test]
    fn a_vietnamese_future_is_whole_contracts_of_100_000_dong_a_point() {
        let future = PaperInstrument::chart("VN30F1M", "VN30F1M", DataSource::Vci);
        assert_eq!(future.asset_class, PaperAssetClass::Futures);
        assert_eq!((future.tick_size, future.minimum_quantity), (0.1, 1.0));
        assert_eq!(
            (future.contract_multiplier, future.point_value),
            (100_000.0, 100_000.0)
        );
        assert_eq!(future.expiration, None);
    }

    #[test]
    fn an_option_is_whole_contracts_of_a_hundred_that_expire() {
        let call = PaperInstrument::chart(
            "AAPL261218C00200000",
            "AAPL261218C00200000",
            DataSource::Yahoo,
        );
        assert_eq!(call.asset_class, PaperAssetClass::Stock);
        assert_eq!((call.tick_size, call.minimum_quantity), (0.01, 1.0));
        assert_eq!((call.contract_multiplier, call.point_value), (100.0, 100.0));
        // 16:00 in New York on 2026-12-18, which is 21:00 UTC.
        assert_eq!(call.expiration, Some(1_797_627_600_000));
        let share = PaperInstrument::chart("AAPL", "AAPL", DataSource::Yahoo);
        assert_eq!((share.contract_multiplier, share.expiration), (1.0, None));
    }

    #[test]
    fn a_biquote_share_trades_in_whole_shares_and_its_other_markets_do_not() {
        let rules = |symbol| {
            let market = PaperInstrument::chart(symbol, symbol, DataSource::Biquote);
            (market.asset_class, market.quantity_increment)
        };
        assert_eq!(rules("AAPL"), (PaperAssetClass::Stock, 1.0));
        for symbol in ["EURUSD", "BTCUSD", "AAPLUSDT", "US500"] {
            assert_eq!(rules(symbol).0, PaperAssetClass::Crypto, "{symbol}");
            assert!(rules(symbol).1 < 1.0, "{symbol}");
        }
    }

    #[test]
    fn order_status_working() {
        assert!(PaperOrderStatus::Working.is_working());
        assert!(PaperOrderStatus::PartiallyFilled.is_working());
        assert!(!PaperOrderStatus::Filled.is_working());
    }

    #[test]
    fn order_remaining_quantity() {
        let order = PaperOrder {
            id: 1,
            account_id: 1,
            instrument: instrument(DataSource::Binance),
            side: PaperOrderSide::Buy,
            kind: PaperOrderType::Market,
            original_quantity: 10.0,
            filled_quantity: 4.0,
            average_fill_price: None,
            limit_price: None,
            stop_price: None,
            time_in_force: PaperTimeInForce::GoodTilCanceled,
            status: PaperOrderStatus::PartiallyFilled,
            role: PaperOrderRole::Entry,
            parent_order_id: None,
            oco_group_id: None,
            stop_triggered: false,
            reserved_margin: 0.0,
            rejection_reason: None,
            created_at: 0,
            updated_at: 0,
            take_profit: None,
            stop_loss: None,
        };
        assert_eq!(order.remaining_quantity(), 6.0);
    }

    #[test]
    fn position_side_and_quantity() {
        let long = PaperPosition {
            account_id: 1,
            instrument: instrument(DataSource::Binance),
            signed_quantity: 2.0,
            average_entry_price: 100.0,
            realized_gross_pnl: 0.0,
            commissions: 0.0,
            opened_at: 0,
            updated_at: 0,
        };
        assert_eq!(long.side(), PaperPositionSide::Long);
        assert_eq!(long.quantity(), 2.0);

        let mut short = long;
        short.signed_quantity = -2.0;
        assert_eq!(short.side(), PaperPositionSide::Short);
        assert_eq!(short.quantity(), 2.0);
    }

    #[test]
    fn quote_executable_price_prefers_bid_ask() {
        let quote = PaperQuote {
            instrument_key: "binance:btc".into(),
            bid: Some(99.0),
            ask: Some(101.0),
            last: Some(100.0),
            timestamp: 0,
            is_market_open: true,
        };
        assert_eq!(
            quote.executable_price(PaperOrderSide::Buy),
            Some((101.0, PaperFillPriceSource::BidAsk))
        );
        assert_eq!(
            quote.executable_price(PaperOrderSide::Sell),
            Some((99.0, PaperFillPriceSource::BidAsk))
        );
        let last_only = PaperQuote {
            bid: None,
            ask: None,
            ..quote.clone()
        };
        assert_eq!(
            last_only.executable_price(PaperOrderSide::Buy),
            Some((100.0, PaperFillPriceSource::LastPriceFallback))
        );
        assert_eq!(
            PaperQuote {
                bid: None,
                ask: None,
                last: None,
                ..quote.clone()
            }
            .executable_price(PaperOrderSide::Buy),
            None
        );
    }

    #[test]
    fn stocks_trade_without_leverage_by_default() {
        let leverage = PaperLeverageConfiguration::default();
        assert_eq!(leverage.leverage(PaperAssetClass::Stock), 1.0);
    }

    #[test]
    fn snapshot_decodes_old_rows() {
        let snapshot: PaperTradingSnapshot = serde_json::from_str("{}").unwrap();
        assert!(snapshot.accounts.is_empty());
        assert_eq!(snapshot.selected_account_id, None);

        let commission: PaperCommissionConfiguration =
            serde_json::from_str(r#"{"kind":"percentage","value":0.5}"#).unwrap();
        assert_eq!(
            commission,
            PaperCommissionConfiguration::Percentage { value: 0.5 }
        );
    }
}
