//! What is typed into the order sheet, for any venue.
//!
//! The text is kept as typed: nothing is rounded to make an order acceptable. Each venue's adapter
//! reads it with its own rules (a broker's validation, the paper engine's) and answers with
//! [`DraftCheck`]: what is wrong, field by field, and what the order would cost.

use crate::i18n::tr_c;
use degenview_brokers::{Decimal, Side};

use super::exits::{ExitKind, Exits};
use super::model::{OrderClass, TicketCaps, TimeInForce};
use super::sizing::{Basis, SizeEntry, SizeMode};
use degenview_brokers::model::ticket::parse_decimal;

/// Which input a problem belongs to.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DraftField {
    Size,
    Price,
    StopPrice,
    /// How much the exit level with this index closes.
    ExitSize(usize),
    /// An exit of the level with this index.
    Exit(usize, ExitKind),
    TimeInForce,
    /// The order as a whole (its type, the market).
    Order,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftIssue {
    pub field: DraftField,
    pub text: String,
}

impl DraftIssue {
    pub fn new(field: DraftField, text: impl Into<String>) -> Self {
        Self {
            field,
            text: text.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TradeDraft {
    pub side: Side,
    pub class: OrderClass,
    /// The size the order is sent with, in units: typed, or worked out from `size`.
    pub size_text: String,
    /// How the size is typed.
    pub size: SizeEntry,
    /// A market buy states an amount to spend (in the quote asset) rather than a size to buy.
    pub spend_in_quote: bool,
    /// The limit price (a limit, or the limit of a stop-limit).
    pub price_text: String,
    pub stop_text: String,
    pub tif: TimeInForce,
    pub post_only: bool,
    pub reduce_only: bool,
    /// Take profit and stop loss.
    pub exits: Exits,
}

impl TradeDraft {
    pub fn new(side: Side) -> Self {
        Self {
            side,
            class: OrderClass::Limit,
            size_text: String::new(),
            size: SizeEntry::default(),
            spend_in_quote: false,
            price_text: String::new(),
            stop_text: String::new(),
            tif: TimeInForce::GoodTilCancelled,
            post_only: false,
            reduce_only: false,
            exits: Exits::default(),
        }
    }

    /// An order of `class` at a price clicked on the chart.
    pub fn at_price(side: Side, class: OrderClass, price: Decimal) -> Self {
        let mut draft = Self::new(side);
        draft.class = class;
        let text = price.normalize().to_string();
        match class {
            OrderClass::Market => {}
            OrderClass::Limit => draft.price_text = text,
            OrderClass::Stop => draft.stop_text = text,
            OrderClass::StopLimit => {
                draft.stop_text = text.clone();
                draft.price_text = text;
            }
        }
        draft
    }

    pub fn side_label(&self) -> &'static str {
        match self.side {
            Side::Buy => tr_c!("side", "Buy"),
            Side::Sell => tr_c!("side", "Sell"),
        }
    }

    pub fn uses_limit_price(&self) -> bool {
        matches!(self.class, OrderClass::Limit | OrderClass::StopLimit)
    }

    pub fn uses_stop_price(&self) -> bool {
        matches!(self.class, OrderClass::Stop | OrderClass::StopLimit)
    }

    /// Puts back what a venue cannot do, so a choice made for one venue never travels to another
    /// that has no such control: an order type it lacks, a time in force it lacks, a flag it lacks.
    pub fn fit_to(&mut self, caps: &TicketCaps) {
        if !caps.allows(self.class)
            && let Some(first) = caps.order_classes.first()
        {
            self.class = *first;
        }
        let lasting = caps.time_in_force_for(self.class);
        if !lasting.contains(&self.tif)
            && let Some(first) = lasting.first()
        {
            self.tif = *first;
        }
        if !caps.post_only {
            self.post_only = false;
        }
        if !caps.reduce_only {
            self.reduce_only = false;
        }
        if !caps.brackets {
            self.exits.clear();
        }
        if !caps.quote_sized_market || self.side == Side::Sell || self.class != OrderClass::Market {
            self.spend_in_quote = false;
        }
    }

    /// The fields this order type needs that are still empty.
    pub fn missing(&self) -> Vec<DraftField> {
        let mut missing = Vec::new();
        if self.size_text.trim().is_empty() {
            missing.push(DraftField::Size);
        }
        if self.uses_limit_price() && self.price_text.trim().is_empty() {
            missing.push(DraftField::Price);
        }
        if self.uses_stop_price() && self.stop_text.trim().is_empty() {
            missing.push(DraftField::StopPrice);
        }
        for (index, level) in self.exits.levels().iter().enumerate() {
            if !level.is_on() {
                continue;
            }
            if self.exits.is_split() && level.size.units_text.trim().is_empty() {
                missing.push(DraftField::ExitSize(index));
            }
            for kind in ExitKind::BOTH {
                let entry = level.entry(kind);
                if entry.on && entry.price_text.trim().is_empty() {
                    missing.push(DraftField::Exit(index, kind));
                }
            }
        }
        missing
    }

    /// The price the order itself names: what a resting order is expected to fill at.
    pub fn entry_price(&self) -> Option<Decimal> {
        let text = if self.uses_limit_price() {
            &self.price_text
        } else if self.uses_stop_price() {
            &self.stop_text
        } else {
            return None;
        };
        parse_decimal(text)
            .ok()
            .flatten()
            .filter(|price| *price > Decimal::ZERO)
    }

    /// The size in units, where it is a number.
    pub fn units(&self) -> Option<Decimal> {
        parse_decimal(&self.size_text).ok().flatten()
    }

    /// Works out what is typed as something else than units and prices, against the account and the
    /// market as they are now. Without a `basis` (a venue that does not say its balance) sizes are
    /// in units only.
    pub fn resolve(&mut self, basis: Option<&Basis>) {
        let Some(basis) = basis else {
            self.size.mode = SizeMode::Units;
            return;
        };
        // In this order: a size by risk needs the stops, and an exit by amount needs the size.
        self.exits.resolve_prices(basis, self.units(), false);
        if self.size.mode != SizeMode::Units {
            let risk = self.exits.risk_per_unit(basis, None);
            self.size_text = match parse_decimal(&self.size.typed) {
                // Not a number: left as typed, for the check to say so.
                Err(_) => self.size.typed.clone(),
                Ok(None) => String::new(),
                Ok(Some(value)) => self
                    .size
                    .mode
                    .units(value, basis, risk)
                    .map_or_else(String::new, |units| units.normalize().to_string()),
            };
        }
        let units = self.units();
        self.exits.resolve_sizes(units, basis.size_increment);
        self.exits.resolve_prices(basis, units, true);
    }

    /// Sets the size to `units`, written the way it is typed. A mode that cannot say it (a risk,
    /// with no stop) becomes plain units.
    pub fn set_units(&mut self, units: Decimal, basis: Option<&Basis>) {
        self.size_text = units.normalize().to_string();
        if self.size.mode == SizeMode::Units {
            return;
        }
        let value = basis.and_then(|basis| {
            let risk = self.exits.risk_per_unit(basis, Some(units));
            self.size.mode.value(units, basis, risk)
        });
        match value {
            Some(value) => self.size.typed = self.size.mode.typed(value),
            None => self.size.mode = SizeMode::Units,
        }
    }

    /// Changes how the size is typed; the size stays. A size by risk is worked out from the stops,
    /// so a stop typed as an amount (worked out from the size) becomes a price and the levels
    /// become parts of the order.
    pub fn set_size_mode(&mut self, mode: SizeMode, basis: &Basis) {
        let units = self.units();
        if self.size.shown == mode {
            self.size.shown = self.size.mode;
        }
        if mode.is_risk() {
            self.exits.free_from_size(basis, units);
        }
        self.size.mode = mode;
        self.size.typed.clear();
        let risk = self.exits.risk_per_unit(basis, units);
        if let Some(value) = units.and_then(|units| mode.value(units, basis, risk)) {
            self.size.typed = mode.typed(value);
        } else if mode != SizeMode::Units {
            self.size_text.clear();
        }
    }

    /// The size is typed as a risk, but stops do not cover the whole order.
    pub fn needs_stop_for_size(&self, basis: &Basis) -> bool {
        self.size.mode.is_risk() && self.exits.risk_per_unit(basis, None).is_none()
    }

    /// Empties the size and the exits; how they are typed stays.
    pub fn clear_amounts(&mut self) {
        self.size_text.clear();
        self.size.typed.clear();
        self.exits.clear();
    }

    /// Takes over how the sizes and exits of `other` are typed, with nothing typed.
    pub fn type_like(&mut self, other: &Self) {
        self.size = other.size.clone();
        self.size.typed.clear();
        self.exits = other.exits.clone();
        self.exits.clear();
    }

    /// What is typed, as it decides whether a fresh answer from the venue is needed: any change
    /// to it makes an earlier preview about a different order.
    pub fn key(&self) -> String {
        format!("{self:?}")
    }
}

/// `value` rounded down to a whole number of `increment`s (a size that can be sent).
pub fn floor_to_increment(value: Decimal, increment: Decimal) -> Decimal {
    if increment <= Decimal::ZERO {
        return value;
    }
    value
        .checked_div(increment)
        .and_then(|steps| steps.floor().checked_mul(increment))
        .unwrap_or(value)
}

/// What an order would cost, as far as it can be known before the venue's own preview.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Estimate {
    /// The price the figures assume.
    pub reference: Option<Decimal>,
    /// The order's value in the quote asset.
    pub notional: Option<Decimal>,
    pub fee: Option<Decimal>,
    /// Margin the order would hold, for a venue with leverage.
    pub margin: Option<Decimal>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DraftCheck {
    /// What is wrong with what was typed. A field left empty is `missing`, not an issue, so a fresh
    /// sheet does not open covered in red.
    pub issues: Vec<DraftIssue>,
    /// Required fields still empty.
    pub missing: Vec<DraftField>,
    pub estimate: Estimate,
}

impl DraftCheck {
    /// Nothing is wrong and nothing is missing: the venue may be asked about the order.
    pub fn is_complete(&self) -> bool {
        self.issues.is_empty() && self.missing.is_empty()
    }

    pub fn issue_for(&self, field: DraftField) -> Option<&str> {
        self.issues
            .iter()
            .find(|issue| issue.field == field)
            .map(|issue| issue.text.as_str())
    }
}

/// The venue's answer to "what would this order do".
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PreviewResult {
    /// The venue would take the order.
    pub accepted: bool,
    /// The total including fees.
    pub total: Option<Decimal>,
    pub fee: Option<Decimal>,
    pub average_price: Option<Decimal>,
    /// Said when the order would be refused.
    pub problems: Vec<String>,
    /// Said when it would be taken but the user should know.
    pub warnings: Vec<String>,
}

/// An order the venue took.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Submitted {
    pub id: String,
}

/// What the venue said about sending an order: it took it, or the user-facing reason it did not.
pub type SubmitResult = Result<Submitted, String>;

/// What the venue said about a cancel.
pub type CancelResult = Result<(), String>;

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(classes: &[OrderClass]) -> TicketCaps {
        TicketCaps {
            order_classes: classes.to_vec(),
            time_in_force: vec![TimeInForce::GoodTilCancelled],
            stop_limit_time_in_force: vec![TimeInForce::GoodTilCancelled],
            post_only: false,
            reduce_only: false,
            brackets: false,
            quote_sized_market: false,
            shorting: false,
            edit_in_place: false,
        }
    }

    #[test]
    fn a_stop_limit_takes_its_own_times_in_force() {
        let venue = TicketCaps {
            time_in_force: vec![
                TimeInForce::GoodTilCancelled,
                TimeInForce::ImmediateOrCancel,
            ],
            stop_limit_time_in_force: vec![TimeInForce::GoodTilCancelled, TimeInForce::Day],
            ..caps(&[OrderClass::Limit, OrderClass::StopLimit])
        };
        let mut draft = TradeDraft::new(Side::Buy);
        draft.class = OrderClass::StopLimit;
        draft.tif = TimeInForce::Day;
        draft.fit_to(&venue);
        assert_eq!(draft.tif, TimeInForce::Day, "offered for a stop-limit");
        draft.class = OrderClass::Limit;
        draft.tif = TimeInForce::ImmediateOrCancel;
        draft.fit_to(&venue);
        assert_eq!(draft.tif, TimeInForce::ImmediateOrCancel);
        // A choice the limit order had does not travel to a stop-limit that lacks it.
        draft.class = OrderClass::StopLimit;
        draft.fit_to(&venue);
        assert_eq!(draft.tif, TimeInForce::GoodTilCancelled);
    }

    #[test]
    fn a_choice_made_for_one_venue_is_put_back_where_another_cannot_do_it() {
        let mut draft = TradeDraft::new(Side::Buy);
        draft.class = OrderClass::Stop;
        draft.tif = TimeInForce::Day;
        draft.post_only = true;
        draft.reduce_only = true;
        draft.exits.level_mut(0).unwrap().stop_loss.on = true;
        draft.fit_to(&caps(&[OrderClass::Limit, OrderClass::Market]));
        assert_eq!(draft.class, OrderClass::Limit);
        assert_eq!(draft.tif, TimeInForce::GoodTilCancelled);
        assert!(!draft.post_only && !draft.reduce_only && !draft.exits.any_on());
        // What it can do is left alone.
        let mut kept = TradeDraft::new(Side::Sell);
        kept.class = OrderClass::Market;
        kept.fit_to(&caps(&[OrderClass::Limit, OrderClass::Market]));
        assert_eq!(kept.class, OrderClass::Market);
    }

    #[test]
    fn spending_an_amount_is_only_for_a_market_buy_where_the_venue_allows_it() {
        let mut allowed = caps(&[OrderClass::Market, OrderClass::Limit]);
        allowed.quote_sized_market = true;
        let mut buy = TradeDraft::new(Side::Buy);
        buy.class = OrderClass::Market;
        buy.spend_in_quote = true;
        buy.fit_to(&allowed);
        assert!(buy.spend_in_quote);
        buy.side = Side::Sell;
        buy.fit_to(&allowed);
        assert!(!buy.spend_in_quote, "a sell has no amount to spend");
        buy.side = Side::Buy;
        buy.spend_in_quote = true;
        buy.class = OrderClass::Limit;
        buy.fit_to(&allowed);
        assert!(!buy.spend_in_quote, "a limit order is sized");
    }

    #[test]
    fn an_order_at_a_clicked_price_fills_the_fields_its_type_uses() {
        let price = Decimal::new(9_000_050, 2);
        let limit = TradeDraft::at_price(Side::Buy, OrderClass::Limit, price);
        assert_eq!(limit.price_text, "90000.5");
        let stop_limit = TradeDraft::at_price(Side::Sell, OrderClass::StopLimit, price);
        assert_eq!(stop_limit.stop_text, "90000.5");
        assert_eq!(stop_limit.price_text, "90000.5");
        let stop = TradeDraft::at_price(Side::Sell, OrderClass::Stop, price);
        assert_eq!(
            (stop.stop_text.as_str(), stop.price_text.as_str()),
            ("90000.5", "")
        );
        assert!(
            TradeDraft::at_price(Side::Buy, OrderClass::Market, price)
                .price_text
                .is_empty()
        );
    }

    #[test]
    fn a_size_that_can_be_sent_is_a_whole_number_of_increments() {
        let inc = Decimal::new(1, 3);
        assert_eq!(
            floor_to_increment(Decimal::new(12_349, 4), inc),
            Decimal::new(1_234, 3)
        );
        assert_eq!(floor_to_increment(Decimal::new(5, 4), inc), Decimal::ZERO);
        assert_eq!(
            floor_to_increment(Decimal::new(7, 0), Decimal::ZERO),
            Decimal::new(7, 0)
        );
    }

    #[test]
    fn what_an_order_type_needs_is_missing_until_typed() {
        let mut draft = TradeDraft::new(Side::Buy);
        assert_eq!(draft.missing(), vec![DraftField::Size, DraftField::Price]);
        draft.class = OrderClass::StopLimit;
        assert_eq!(
            draft.missing(),
            vec![DraftField::Size, DraftField::Price, DraftField::StopPrice]
        );
        draft.class = OrderClass::Market;
        assert_eq!(draft.missing(), vec![DraftField::Size]);
        draft.size_text = " 0.1 ".to_owned();
        assert!(draft.missing().is_empty());
    }

    #[test]
    fn a_size_by_risk_follows_its_stop_and_needs_one() {
        use crate::trading::sizing::tests::{basis, d};
        let basis = basis();
        let mut draft = TradeDraft::new(Side::Buy);
        draft.class = OrderClass::Market;
        draft.set_size_mode(SizeMode::Risk, &basis);
        draft.size.typed = "50".to_owned();
        draft.resolve(Some(&basis));
        assert!(draft.needs_stop_for_size(&basis));
        assert_eq!(draft.missing(), vec![DraftField::Size]);

        let stop = &mut draft.exits.level_mut(0).unwrap().stop_loss;
        stop.on = true;
        stop.price_text = "50630.75".to_owned();
        draft.resolve(Some(&basis));
        assert_eq!(draft.units(), Some(d("0.1")));
        // Half the distance is twice the size, for the same money at risk.
        draft.exits.level_mut(0).unwrap().stop_loss.price_text = "50880.75".to_owned();
        draft.resolve(Some(&basis));
        assert_eq!(draft.units(), Some(d("0.2")));
    }

    #[test]
    fn a_stop_by_amount_becomes_a_price_when_the_size_is_worked_out_from_it() {
        use crate::trading::exits::ExitMode;
        use crate::trading::sizing::tests::{basis, d};
        let basis = basis();
        let mut draft = TradeDraft::new(Side::Buy);
        draft.size_text = "0.1".to_owned();
        let stop = &mut draft.exits.level_mut(0).unwrap().stop_loss;
        stop.on = true;
        stop.mode = ExitMode::Amount;
        stop.typed = "50".to_owned();
        draft.resolve(Some(&basis));
        draft.set_size_mode(SizeMode::Risk, &basis);
        let stop = &draft.exits.levels()[0].stop_loss;
        assert_eq!(
            (stop.mode, stop.price()),
            (ExitMode::Price, Some(d("50630.75")))
        );
        assert_eq!(draft.size.typed, "50");
        draft.resolve(Some(&basis));
        assert_eq!(draft.units(), Some(d("0.1")));
    }

    #[test]
    fn a_size_in_percent_follows_the_price_and_a_word_is_left_for_the_check() {
        use crate::trading::sizing::tests::{basis, d};
        let mut basis = basis();
        let mut draft = TradeDraft::new(Side::Buy);
        draft.size_text = "0.088".to_owned();
        draft.set_size_mode(SizeMode::BalancePercent, &basis);
        assert_eq!(draft.size.typed, "8.992");
        draft.size.typed = "9".to_owned();
        draft.resolve(Some(&basis));
        assert_eq!(draft.units(), Some(d("0.088")));
        basis.entry = Some(d("102261.5"));
        draft.resolve(Some(&basis));
        assert_eq!(draft.units(), Some(d("0.044")));
        draft.size.typed = "nine".to_owned();
        draft.resolve(Some(&basis));
        assert_eq!(draft.size_text, "nine");
        // Another venue may say nothing of its balance: units, and nothing left to guess.
        draft.resolve(None);
        assert_eq!(draft.size.mode, SizeMode::Units);
    }

    #[test]
    fn a_change_to_what_is_typed_changes_its_key() {
        let mut draft = TradeDraft::new(Side::Buy);
        let before = draft.key();
        assert_eq!(before, draft.key());
        draft.size_text = "1".to_owned();
        assert_ne!(before, draft.key());
    }
}
