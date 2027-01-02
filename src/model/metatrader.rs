//! What the user chose about MetaTrader 5 (Settings ▸ MetaTrader 5).

use degenview_brokers::{Decimal, Side};
use degenview_data::metatrader::ServerClock;
use degenview_market_core::market::metatrader;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PriceSpec {
    pub step: Option<Decimal>,
    pub point: Option<Decimal>,
    digits: Option<u32>,
}

impl PriceSpec {
    pub fn for_symbol(symbol: &str) -> Self {
        metatrader::find(symbol).map_or_else(Self::default, |market| Self::from(&*market))
    }

    pub fn format(self, price: Decimal) -> String {
        crate::format::group_thousands(&self.edit_text(price))
    }

    pub fn edit_text(self, price: Decimal) -> String {
        let digits = self.digits.unwrap_or_else(|| price.scale());
        let price = price.round_dp(digits);
        format!("{price:.digits$}", digits = digits as usize)
    }
}

impl From<&metatrader::TerminalMarket> for PriceSpec {
    fn from(market: &metatrader::TerminalMarket) -> Self {
        let read = |value: f64| {
            value
                .to_string()
                .parse::<Decimal>()
                .ok()
                .filter(|value| *value > Decimal::ZERO)
        };
        let step = market.tick_size.and_then(read);
        let digits = u32::from(market.digits).max(step.map_or(0, |step| step.normalize().scale()));
        Self {
            step,
            point: market.point.and_then(read),
            digits: Some(digits),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Protection {
    StopLoss,
    TakeProfit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PositionAction {
    Protection {
        kind: Protection,
        price: Option<Decimal>,
    },
    Close,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PendingKind {
    BuyLimit,
    SellLimit,
    BuyStop,
    SellStop,
}

impl PendingKind {
    pub const ALL: [Self; 4] = [
        Self::BuyLimit,
        Self::SellLimit,
        Self::BuyStop,
        Self::SellStop,
    ];

    pub fn label(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Self::BuyLimit => tr!("Buy Limit"),
            Self::SellLimit => tr!("Sell Limit"),
            Self::BuyStop => tr!("Buy Stop"),
            Self::SellStop => tr!("Sell Stop"),
        }
    }

    pub fn side(self) -> Side {
        match self {
            Self::BuyLimit | Self::BuyStop => Side::Buy,
            Self::SellLimit | Self::SellStop => Side::Sell,
        }
    }

    pub fn is_limit(self) -> bool {
        matches!(self, Self::BuyLimit | Self::SellLimit)
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PendingDraft {
    pub symbol: String,
    pub kind: PendingKind,
    pub lots: Decimal,
    pub price: Decimal,
    pub sl: Option<Decimal>,
    pub tp: Option<Decimal>,
}

impl PendingDraft {
    pub fn level(&self, kind: Protection) -> Option<Decimal> {
        match kind {
            Protection::StopLoss => self.sl,
            Protection::TakeProfit => self.tp,
        }
    }

    pub fn reward_to_risk(&self, kind: Protection, price: Decimal) -> Option<Decimal> {
        let (sl, tp) = match kind {
            Protection::StopLoss => (Some(price), self.tp),
            Protection::TakeProfit => (self.sl, Some(price)),
        };
        reward_to_risk(self.kind.side(), self.price, sl, tp)
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WorkingOrder {
    pub ticket: u64,
    pub draft: PendingDraft,
    pub time: u32,
    pub expiration: i64,
    pub state: u32,
}

impl WorkingOrder {
    pub fn editable(&self) -> bool {
        matches!(self.state, 1 | 3)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingAmendment {
    Entry(Decimal),
    Level(Protection, Option<Decimal>),
}

impl PendingAmendment {
    fn apply(self, draft: &mut PendingDraft) {
        match self {
            Self::Entry(price) => draft.price = price,
            Self::Level(Protection::StopLoss, price) => draft.sl = price,
            Self::Level(Protection::TakeProfit, price) => draft.tp = price,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PendingAction {
    Place(PendingDraft),
    Amend {
        order: WorkingOrder,
        edit: PendingAmendment,
    },
    Cancel(WorkingOrder),
}

impl PendingAction {
    pub fn draft(&self) -> &PendingDraft {
        match self {
            Self::Place(draft) => draft,
            Self::Amend { order, .. } | Self::Cancel(order) => &order.draft,
        }
    }

    pub fn target(&self) -> Option<&WorkingOrder> {
        match self {
            Self::Place(_) => None,
            Self::Amend { order, .. } | Self::Cancel(order) => Some(order),
        }
    }

    pub fn requested(&self) -> std::borrow::Cow<'_, PendingDraft> {
        if let Self::Amend { order, edit } = self {
            let mut draft = order.draft.clone();
            edit.apply(&mut draft);
            std::borrow::Cow::Owned(draft)
        } else {
            std::borrow::Cow::Borrowed(self.draft())
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AccountCurrency {
    pub code: String,
    pub digits: u32,
}

impl AccountCurrency {
    pub fn signed(&self, value: Decimal) -> Option<String> {
        self.money(value, true)
    }

    pub fn money(&self, value: Decimal, show_plus: bool) -> Option<String> {
        if self.code.is_empty() {
            return None;
        }
        let digits = self.digits.min(12);
        let value = value.round_dp(digits);
        let sign = if value < Decimal::ZERO {
            "−"
        } else if show_plus && value > Decimal::ZERO {
            "+"
        } else {
            ""
        };
        let amount =
            crate::format::group_thousands(&format!("{:.*}", digits as usize, value.abs()));
        Some(format!("{sign}{amount} {}", self.code))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountTotals {
    pub balance: Option<Decimal>,
    pub equity: Option<Decimal>,
    pub floating: Option<Decimal>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExecutionPoint {
    pub time_ms: i64,
    pub price: f64,
    pub side: Side,
}

#[derive(Default)]
pub struct TradeMarkers {
    pub fills: Vec<ExecutionPoint>,
    pub links: Vec<(ExecutionPoint, ExecutionPoint)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PositionProfit {
    pub floating: Option<Decimal>,
    pub sl: Option<Decimal>,
    pub tp: Option<Decimal>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Position {
    pub ticket: u64,
    pub identifier: u64,
    pub symbol: String,
    pub side: Side,
    pub lots: Decimal,
    pub entry: Decimal,
    pub sl: Option<Decimal>,
    pub tp: Option<Decimal>,
}

impl Position {
    pub fn level(&self, kind: Protection) -> Option<Decimal> {
        match kind {
            Protection::StopLoss => self.sl,
            Protection::TakeProfit => self.tp,
        }
    }

    pub fn changed_levels(
        &self,
        kind: Protection,
        price: Option<Decimal>,
    ) -> (Option<Decimal>, Option<Decimal>) {
        match kind {
            Protection::StopLoss => (price, self.tp),
            Protection::TakeProfit => (self.sl, price),
        }
    }

    pub fn reward_to_risk(&self, kind: Protection, price: Decimal) -> Option<Decimal> {
        let (sl, tp) = self.changed_levels(kind, Some(price));
        reward_to_risk(self.side, self.entry, sl, tp)
    }
}

fn reward_to_risk(
    side: Side,
    entry: Decimal,
    sl: Option<Decimal>,
    tp: Option<Decimal>,
) -> Option<Decimal> {
    let (sl, tp) = (sl?, tp?);
    let (risk, reward) = match side {
        Side::Buy => (entry.checked_sub(sl)?, tp.checked_sub(entry)?),
        Side::Sell => (sl.checked_sub(entry)?, entry.checked_sub(tp)?),
    };
    if risk <= Decimal::ZERO || reward <= Decimal::ZERO {
        return None;
    }
    reward.checked_div(risk)
}

/// What the user chose (Settings ▸ MetaTrader 5).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    /// Whether the terminal is read at all.
    pub enabled: bool,
    /// Whether chart tickets may submit to the terminal's signed-in account.
    pub trading: bool,
    /// Require a final confirmation for market orders and open-position changes.
    pub confirm_position_actions: bool,
    /// Show entry and exit executions from the terminal on charts.
    pub show_trade_history: bool,
    /// The path of the `terminal64.exe` to read; empty for the only one running.
    pub terminal: String,
    /// The broker's server clock; found from the history when absent.
    pub clock: Option<ServerClock>,
    /// Show traded volume where the terminal has it, not the number of price changes.
    pub real_volume: bool,
    /// A chart shows its newest candles before the rest of its history has loaded.
    pub newest_first: bool,
    /// Keep charts' candles on this computer, to show before the terminal answers.
    pub keep_candles: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            trading: false,
            confirm_position_actions: true,
            show_trade_history: false,
            terminal: String::new(),
            clock: None,
            real_volume: false,
            newest_first: true,
            keep_candles: false,
        }
    }
}

/// A positive decimal volume or price entered in a MetaTrader order control.
pub fn parse_positive_decimal(text: &str) -> Option<Decimal> {
    Decimal::from_str_exact(text.trim())
        .ok()
        .filter(|value| *value > Decimal::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_metatrader_settings_require_confirmation() {
        let mut settings: super::Settings =
            serde_json::from_str(r#"{"enabled":true,"trading":true}"#).unwrap();
        assert!(settings.confirm_position_actions);
        settings.confirm_position_actions = false;
        let saved = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<super::Settings>(&saved).unwrap(),
            settings
        );
    }

    #[test]
    fn metatrader_profit_uses_account_units_and_precision() {
        let currency = AccountCurrency {
            code: "IDC".into(),
            digits: 2,
        };
        assert_eq!(
            currency.signed(Decimal::new(123456, 2)).as_deref(),
            Some("+1,234.56 IDC")
        );
        assert_eq!(
            currency.signed(Decimal::new(-987654, 2)).as_deref(),
            Some("−9,876.54 IDC")
        );
        assert_eq!(
            currency.signed(Decimal::new(-1, 3)).as_deref(),
            Some("0.00 IDC")
        );
        assert_eq!(AccountCurrency::default().signed(Decimal::ONE), None);
    }
}
