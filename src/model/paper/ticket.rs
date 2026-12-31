//! Everything the order ticket needs to know about what is typed into it: parsed values, the
//! figures in the summary and which fields are wrong. Kept out of the view so it can be tested.
//!
//! The margin and tick rules mirror `paper::engine` (`funds_needed`, `validate_step`): margin is
//! charged only for the part of an order that adds exposure, and quantities and prices must sit on
//! the instrument's increments. The engine stays the authority; this only warns before submitting.

use crate::i18n::{tr, tr_c};
use crate::model::paper::format::{self as fmt, decimal_places};
use crate::model::paper::{
    PaperCommissionConfiguration, PaperInstrument, PaperOrderRequest, PaperOrderSide,
    PaperOrderType, PaperTimeInForce,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TicketField {
    Quantity,
    LimitPrice,
    StopPrice,
    TakeProfit,
    StopLoss,
}

// MARK: Typed numbers

/// Reads a number the way a person types it, in either separator convention.
///
/// Spaces and apostrophes are dropped. A lone `,` or `.` is a decimal point, unless the other
/// separator is this locale's decimal and exactly three digits follow it ("1.234" in a comma
/// locale, "1,234" otherwise, is a thousands group). With both present the last one is the decimal
/// point. "0,500" and ",500" are fractions: a leading zero is never a group.
pub fn parse_decimal(text: &str, comma_locale: bool) -> Option<f64> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\'' && *c != '\u{2019}')
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let normalized = normalize(&cleaned, comma_locale);
    if !is_plain_number(&normalized) {
        return None;
    }
    let padded = if normalized.starts_with('.') {
        format!("0{normalized}")
    } else if normalized.starts_with("-.") {
        format!("-0{}", &normalized[1..])
    } else {
        normalized
    };
    let value: f64 = padded.parse().ok()?;
    value.is_finite().then_some(value)
}

/// A value as it should sit in an input field: the locale's decimal separator, no grouping, so
/// `parse_decimal` reads it back unchanged.
pub fn decimal_text(value: f64, comma_locale: bool) -> String {
    let text = format!("{value}");
    if comma_locale {
        text.replace('.', ",")
    } else {
        text
    }
}

fn normalize(text: &str, comma_locale: bool) -> String {
    let commas = text.matches(',').count();
    let dots = text.matches('.').count();
    match (commas, dots) {
        (0, 0) => text.to_owned(),
        (0, 1) => {
            if comma_locale
                && digits_after_last(text, '.') == 3
                && has_leading_group_digits(text, '.')
            {
                text.replace('.', "")
            } else {
                text.to_owned()
            }
        }
        (1, 0) => {
            if !comma_locale
                && digits_after_last(text, ',') == 3
                && has_leading_group_digits(text, ',')
            {
                text.replace(',', "")
            } else {
                text.replace(',', ".")
            }
        }
        (_, 0) => text.replace(',', ""),
        (0, _) => text.replace('.', ""),
        _ => {
            let last_comma = text.rfind(',').unwrap_or(0);
            let last_dot = text.rfind('.').unwrap_or(0);
            if last_comma > last_dot {
                text.replace('.', "").replace(',', ".")
            } else {
                text.replace(',', "")
            }
        }
    }
}

fn digits_after_last(text: &str, separator: char) -> usize {
    text.rfind(separator).map_or(0, |index| {
        text[index + separator.len_utf8()..].chars().count()
    })
}

/// "1,234" groups; "0,500" and ",500" do not.
fn has_leading_group_digits(text: &str, separator: char) -> bool {
    let Some(index) = text.find(separator) else {
        return false;
    };
    let head = &text[..index];
    (1..=3).contains(&head.chars().count())
        && !head.starts_with('0')
        && head.chars().all(|c| c.is_ascii_digit())
}

fn is_plain_number(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text);
    !body.is_empty()
        && body.matches('.').count() <= 1
        && body.chars().any(|c| c.is_ascii_digit())
        && body.chars().all(|c| c.is_ascii_digit() || c == '.')
}

// MARK: Increments

/// Whether `value` is a whole number of `increment` steps. The ticket and the engine both ask
/// this, so what the ticket lets through the engine accepts.
///
/// It counts steps in integers: `value` and `increment` are scaled by the increment's decimal
/// places, so a price of 83,105.43 on a 0.00000001 tick is 8,310,543,000,000 steps of 1, not a
/// quotient whose float noise (about 0.001 at that size) would read as a fraction. The tolerance
/// grows with the magnitude for the same reason, and nothing finer than a float can hold fails.
pub fn is_aligned(value: f64, increment: f64) -> bool {
    if increment <= 0.0 {
        return true;
    }
    if !value.is_finite() || !increment.is_finite() {
        return false;
    }
    let scale = 10_f64.powi(decimal_places(increment).min(15) as i32);
    let scaled = value * scale;
    let steps = scaled.round();
    let tolerance = 1e-6_f64.max(scaled.abs() * 8.0 * f64::EPSILON);
    if (scaled - steps).abs() > tolerance {
        return false;
    }
    let increment_steps = (increment * scale).round();
    increment_steps < 1.0 || steps % increment_steps == 0.0
}

/// `value` rounded down to a multiple of `increment`, with the float noise cleaned off.
pub fn rounded_down(value: f64, increment: f64) -> f64 {
    if increment <= 0.0 {
        return value;
    }
    // The nudge keeps 0.3 / 0.1 (2.9999999999999996) from losing a whole step.
    let steps = (value / increment + 1e-9).floor();
    let scale = 10_f64.powi(decimal_places(increment).min(15) as i32);
    (steps * increment * scale).round() / scale
}

/// A price rounded to the nearest tick.
pub fn rounded_to_tick(value: f64, instrument: &PaperInstrument) -> f64 {
    rounded_to_increment(value, instrument.tick_size)
}

/// `value` rounded to the nearest multiple of `tick`, with the float noise cleaned off; a tick
/// that is not positive leaves it alone.
pub fn rounded_to_increment(value: f64, tick: f64) -> f64 {
    if tick <= 0.0 {
        return value;
    }
    let scale = 10_f64.powi(decimal_places(tick).min(15) as i32);
    let ticks = (value / tick).round();
    (ticks * tick * scale).round() / scale
}

/// The asset being traded: `BTC` for `BTCUSDT`, `BTC-USD` or a DEX pair named `BTC/USDT`. A
/// symbol that names no pair is the asset itself; where it is an id that says nothing, this is
/// the word for what is bought.
pub fn base_symbol(instrument: &PaperInstrument) -> String {
    let source = instrument.source;
    let opaque = source.is_opaque(&instrument.symbol);
    // A prediction market is named by a question, which may hold a slash of its own.
    if opaque && source.is_prediction_market() {
        return tr_c!("order unit", "shares").to_owned();
    }
    if let Some((base, _)) = instrument.display_name.split_once('/')
        && !base.is_empty()
    {
        return base.to_uppercase();
    }
    let asset = source.base_asset(&instrument.symbol);
    if opaque && asset.eq_ignore_ascii_case(&instrument.symbol) {
        return tr_c!("order unit", "units").to_owned();
    }
    asset
}

/// Whole-unit instruments (stocks) start at one share; fractional ones start empty, where a
/// default of "1" would be a full coin.
pub fn initial_quantity_text(instrument: &PaperInstrument) -> String {
    if instrument.quantity_increment >= 1.0 {
        "1".to_owned()
    } else {
        String::new()
    }
}

// MARK: Exits

/// The side of the entry price an exit belongs on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitSide {
    Above,
    Below,
}

/// Where an exit at `exit` should be instead, when it is on the wrong side of the `entry` price of
/// an order of `side`: a take profit sits beyond the entry in the trade's favour, a stop loss
/// behind it. The ticket and the engine both ask this.
pub fn misplaced_exit(
    side: PaperOrderSide,
    entry: f64,
    exit: f64,
    is_take_profit: bool,
) -> Option<ExitSide> {
    if side.is_buy() == is_take_profit {
        (exit <= entry).then_some(ExitSide::Above)
    } else {
        (exit >= entry).then_some(ExitSide::Below)
    }
}

// MARK: Draft

#[derive(Clone, Debug)]
pub struct TicketDraft {
    // Market context
    pub instrument: PaperInstrument,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub available_funds: Option<f64>,
    pub leverage: f64,
    pub commission: PaperCommissionConfiguration,
    /// The open position in this instrument: positive long, negative short, zero none.
    pub existing_signed_quantity: f64,
    /// How much of that position working orders on the ticket's side already close
    /// ([`PaperTradingSnapshot::claimed_quantity`]).
    ///
    /// [`PaperTradingSnapshot::claimed_quantity`]: crate::model::paper::PaperTradingSnapshot::claimed_quantity
    pub claimed_quantity: f64,
    /// The account's slippage.
    pub slippage_ticks: f64,
    /// Whether the viewer writes decimals with a comma.
    pub comma_locale: bool,

    // What is typed
    pub side: PaperOrderSide,
    pub kind: PaperOrderType,
    pub time_in_force: PaperTimeInForce,
    pub quantity_text: String,
    pub limit_price_text: String,
    pub stop_price_text: String,
    pub take_profit_text: String,
    pub stop_loss_text: String,
}

impl TicketDraft {
    pub fn new(instrument: PaperInstrument) -> Self {
        Self {
            instrument,
            bid: None,
            ask: None,
            last: None,
            available_funds: None,
            leverage: 1.0,
            commission: PaperCommissionConfiguration::None,
            existing_signed_quantity: 0.0,
            claimed_quantity: 0.0,
            slippage_ticks: 0.0,
            comma_locale: false,
            side: PaperOrderSide::Buy,
            kind: PaperOrderType::Market,
            time_in_force: PaperTimeInForce::GoodTilCanceled,
            quantity_text: String::new(),
            limit_price_text: String::new(),
            stop_price_text: String::new(),
            take_profit_text: String::new(),
            stop_loss_text: String::new(),
        }
    }

    /// A fresh ticket for `side`: the quantity default, and the reference price in both price
    /// fields (rounded to a tick) so a limit or stop starts at the market.
    pub fn opening(
        instrument: PaperInstrument,
        reference_price: Option<f64>,
        side: PaperOrderSide,
    ) -> Self {
        let mut draft = Self::new(instrument);
        draft.side = side;
        draft.quantity_text = initial_quantity_text(&draft.instrument);
        if let Some(price) = reference_price {
            let text = decimal_text(
                rounded_to_tick(price, &draft.instrument),
                draft.comma_locale,
            );
            draft.limit_price_text = text.clone();
            draft.stop_price_text = text;
        }
        draft
    }

    // MARK: Parsed values

    fn parse(&self, text: &str) -> Option<f64> {
        parse_decimal(text, self.comma_locale)
    }

    pub fn quantity(&self) -> Option<f64> {
        self.parse(&self.quantity_text)
    }

    /// The price typed as `text`, as the engine will take it
    /// ([`PaperInstrument::typed_price`]).
    fn price(&self, text: &str) -> Option<f64> {
        Some(self.instrument.typed_price(self.parse(text)?))
    }

    pub fn limit_price(&self) -> Option<f64> {
        self.price(&self.limit_price_text)
    }

    pub fn stop_price(&self) -> Option<f64> {
        self.price(&self.stop_price_text)
    }

    pub fn take_profit(&self) -> Option<f64> {
        self.price(&self.take_profit_text)
    }

    pub fn stop_loss(&self) -> Option<f64> {
        self.price(&self.stop_loss_text)
    }

    pub fn uses_limit_price(&self) -> bool {
        matches!(self.kind, PaperOrderType::Limit | PaperOrderType::StopLimit)
    }

    pub fn uses_stop_price(&self) -> bool {
        matches!(self.kind, PaperOrderType::Stop | PaperOrderType::StopLimit)
    }

    // MARK: Pricing

    /// What a market order would fill at: the ask to buy, the bid to sell, else the last trade.
    pub fn market_price(&self) -> Option<f64> {
        let book = if self.side.is_buy() {
            self.ask
        } else {
            self.bid
        };
        book.or(self.last)
    }

    /// The price the order is valued at: its own limit or stop, else the market.
    pub fn valuation_price(&self) -> Option<f64> {
        match self.kind {
            PaperOrderType::Market => self.market_price(),
            PaperOrderType::Limit | PaperOrderType::StopLimit => self.limit_price(),
            PaperOrderType::Stop => self.stop_price(),
        }
    }

    pub fn notional(&self) -> Option<f64> {
        Some(self.quantity()? * self.valuation_price()? * self.instrument.contract_multiplier)
    }

    /// The price the engine holds the order to its funds at.
    fn funding_price(&self) -> Option<f64> {
        let entry = self.valuation_price()?;
        Some(
            self.instrument
                .funding_price(entry, self.side, self.kind, self.slippage_ticks),
        )
    }

    /// The part of the opposite open position this order can close, that no older order does.
    pub fn reducible_quantity(&self) -> f64 {
        let existing = self.existing_signed_quantity;
        let reduces =
            (existing > 0.0 && !self.side.is_buy()) || (existing < 0.0 && self.side.is_buy());
        if reduces {
            (existing.abs() - self.claimed_quantity).max(0.0)
        } else {
            0.0
        }
    }

    pub fn required_margin(&self) -> Option<f64> {
        let quantity = self.quantity()?;
        let price = self.funding_price()?;
        let exposure = (quantity - self.reducible_quantity()).max(0.0);
        Some(exposure * price * self.instrument.contract_multiplier / self.leverage.max(1.0))
    }

    pub fn estimated_fee(&self) -> Option<f64> {
        let quantity = self.quantity()?;
        let price = self.funding_price()?;
        (self.commission != PaperCommissionConfiguration::None)
            .then(|| self.commission.of(quantity, price, &self.instrument))
    }

    /// What the engine holds the order to: its margin and, when it adds exposure, its commission.
    /// An order that only closes needs neither.
    pub fn funds_needed(&self) -> Option<f64> {
        let quantity = self.quantity()?;
        let margin = self.required_margin()?;
        if quantity <= self.reducible_quantity() {
            return Some(margin);
        }
        Some(margin + self.estimated_fee().unwrap_or(0.0))
    }

    pub fn exceeds_funds(&self) -> bool {
        match (self.funds_needed(), self.available_funds) {
            (Some(required), Some(funds)) => required > funds,
            _ => false,
        }
    }

    /// How much is missing, margin and commission, when the order needs more than the account
    /// has free.
    pub fn shortfall(&self) -> Option<f64> {
        if !self.exceeds_funds() {
            return None;
        }
        Some(self.funds_needed()? - self.available_funds?)
    }

    // MARK: Validation

    /// Fields that hold something wrong. A field left empty is not an issue, so a fresh ticket
    /// does not open covered in red.
    pub fn issues(&self) -> HashMap<TicketField, String> {
        let mut result = HashMap::new();
        if !self.quantity_text.trim().is_empty() {
            let instrument = &self.instrument;
            let issue = match self.quantity() {
                None => Some(tr!("Enter a number.").to_owned()),
                Some(quantity) if quantity <= 0.0 => {
                    Some(tr!("Must be greater than zero.").to_owned())
                }
                Some(quantity) if quantity < instrument.minimum_quantity => Some(tr!(
                    "Minimum is {minimum}.",
                    minimum = fmt::quantity(instrument.minimum_quantity, instrument)
                )),
                Some(quantity) if !is_aligned(quantity, instrument.quantity_increment) => {
                    Some(tr!(
                        "Must be a multiple of {step}.",
                        step = fmt::quantity(instrument.quantity_increment, instrument)
                    ))
                }
                Some(_) => None,
            };
            if let Some(issue) = issue {
                result.insert(TicketField::Quantity, issue);
            }
        }
        if self.uses_limit_price()
            && let Some(issue) = self.price_issue(&self.limit_price_text, self.limit_price())
        {
            result.insert(TicketField::LimitPrice, issue);
        }
        if self.uses_stop_price()
            && let Some(issue) = self.price_issue(&self.stop_price_text, self.stop_price())
        {
            result.insert(TicketField::StopPrice, issue);
        }
        if let Some(issue) = self.protection_issue(&self.take_profit_text, self.take_profit(), true)
        {
            result.insert(TicketField::TakeProfit, issue);
        }
        if let Some(issue) = self.protection_issue(&self.stop_loss_text, self.stop_loss(), false) {
            result.insert(TicketField::StopLoss, issue);
        }
        result
    }

    // MARK: Actions

    /// The largest quantity the available funds allow at the price the order is held to, as the
    /// engine counts them: the margin and the commission of what the order adds, with the part
    /// that closes an opposite position free. Rounded down to the instrument's increment. None
    /// when funds, price or minimum size rule it out.
    pub fn max_quantity(&self) -> Option<f64> {
        let funds = self.available_funds?.max(0.0);
        let price = self.funding_price().or_else(|| self.market_price())?;
        if price <= 0.0 {
            return None;
        }
        let closing = self.reducible_quantity();
        // Margin per contract added, and the commission per contract of the whole order.
        let margin = price * self.instrument.contract_multiplier / self.leverage.max(1.0);
        let (fee_each, fee_once) = self.commission.rates(price, &self.instrument);
        // margin · (q - closing) + fee_each · q + fee_once <= funds, for an order that adds.
        let adding = (funds - fee_once + margin * closing) / (margin + fee_each);
        let raw = if adding > closing { adding } else { closing };
        let rounded = rounded_down(raw, self.instrument.quantity_increment);
        (rounded >= self.instrument.minimum_quantity && rounded > 0.0).then_some(rounded)
    }

    pub fn request(&self, account_id: u64) -> Option<PaperOrderRequest> {
        let quantity = self.quantity()?;
        Some(PaperOrderRequest {
            account_id,
            instrument: self.instrument.clone(),
            side: self.side,
            kind: self.kind,
            quantity,
            limit_price: if self.uses_limit_price() {
                self.limit_price()
            } else {
                None
            },
            stop_price: if self.uses_stop_price() {
                self.stop_price()
            } else {
                None
            },
            time_in_force: self.time_in_force,
            take_profit: self.take_profit(),
            stop_loss: self.stop_loss(),
        })
    }

    fn price_issue(&self, text: &str, value: Option<f64>) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        let Some(value) = value else {
            return Some(tr!("Enter a number.").to_owned());
        };
        if value <= 0.0 {
            return Some(tr!("Must be greater than zero.").to_owned());
        }
        if !is_aligned(value, self.instrument.tick_size) {
            return Some(tr!(
                "Must be a multiple of {step}.",
                step = fmt::price_step(&self.instrument)
            ));
        }
        None
    }

    /// What is wrong with an exit's price, its side of the entry included.
    fn protection_issue(
        &self,
        text: &str,
        value: Option<f64>,
        is_take_profit: bool,
    ) -> Option<String> {
        if let Some(issue) = self.price_issue(text, value) {
            return Some(issue);
        }
        let (value, entry) = (value?, self.valuation_price()?);
        let shown = fmt::price(entry, &self.instrument);
        Some(
            match misplaced_exit(self.side, entry, value, is_take_profit)? {
                ExitSide::Above => tr!("Must be above {price}.", price = shown),
                ExitSide::Below => tr!("Must be below {price}.", price = shown),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

    fn btc() -> PaperInstrument {
        let mut instrument = PaperInstrument::chart("BTCUSDT", "BTC/USDT", DataSource::Binance);
        instrument.tick_size = 0.01;
        instrument.minimum_quantity = 0.001;
        instrument.quantity_increment = 0.001;
        instrument
    }

    fn draft() -> TicketDraft {
        let mut draft = TicketDraft::new(btc());
        draft.bid = Some(99.0);
        draft.ask = Some(101.0);
        draft.last = Some(100.0);
        draft.available_funds = Some(10_000.0);
        draft
    }

    #[test]
    fn an_id_that_says_nothing_is_never_the_unit_of_an_order() {
        let token = "55115078421062885512";
        let market = PaperInstrument::chart(token, "Will A/B happen?", DataSource::Polymarket);
        assert_eq!(base_symbol(&market), "shares");
        let pool = "0x88e6a0c2ddd26feeb64f039a2c41296fcb3f5640";
        let unnamed = PaperInstrument::chart(pool, pool, DataSource::DexScreener);
        assert_eq!(base_symbol(&unnamed), "units");
        let named = PaperInstrument::chart(pool, "WETH/USDC", DataSource::DexScreener);
        assert_eq!(base_symbol(&named), "WETH");
        assert_eq!(base_symbol(&btc()), "BTC");
    }

    #[test]
    fn a_pending_ticket_from_a_chart_click_has_no_price_complaint() {
        // The chart's own instrument: the default crypto tick of 0.00000001, and a clicked price
        // that is any float. The prefilled prices are rounded onto the tick and must validate.
        let instrument = PaperInstrument::chart("BTCUSDT", "BTC/USDT", DataSource::Binance);
        for clicked in [
            83_105.123_456_789,
            118_150.99,
            83_105.0,
            0.000_012_345_678_9,
        ] {
            for (side, kind) in [
                (PaperOrderSide::Sell, PaperOrderType::Limit),
                (PaperOrderSide::Buy, PaperOrderType::Stop),
                (PaperOrderSide::Buy, PaperOrderType::Limit),
                (PaperOrderSide::Sell, PaperOrderType::Stop),
            ] {
                let mut draft = TicketDraft::opening(instrument.clone(), Some(clicked), side);
                draft.kind = kind;
                draft.quantity_text = "0.5".to_owned();
                let issues = draft.issues();
                assert!(
                    !issues.contains_key(&TicketField::LimitPrice)
                        && !issues.contains_key(&TicketField::StopPrice),
                    "{clicked} {side:?} {kind:?}: {issues:?}"
                );
            }
        }
    }

    #[test]
    fn an_opening_ticket_starts_on_its_side_at_the_tick_rounded_price() {
        let sell = TicketDraft::opening(btc(), Some(118_150.994), PaperOrderSide::Sell);
        assert_eq!(sell.side, PaperOrderSide::Sell);
        assert_eq!(sell.limit_price(), Some(118_150.99));
        assert_eq!(sell.stop_price(), Some(118_150.99));
        let buy_stop = TicketDraft::opening(btc(), Some(120.0), PaperOrderSide::Buy);
        assert_eq!(buy_stop.stop_price(), Some(120.0));
        // Opening is not submitting: the quantity is the instrument's default and nothing else
        // about the draft is decided for the user.
        assert_eq!(buy_stop.time_in_force, PaperTimeInForce::GoodTilCanceled);
    }

    #[test]
    fn typed_numbers_read_in_either_convention() {
        for (text, comma, expected) in [
            ("1.5", false, Some(1.5)),
            ("1,5", false, Some(1.5)),
            (".5", false, Some(0.5)),
            (",5", false, Some(0.5)),
            ("1,234", false, Some(1234.0)),
            ("1,234", true, Some(1.234)),
            ("1.234", true, Some(1234.0)),
            ("1.234", false, Some(1.234)),
            ("0,500", false, Some(0.5)),
            ("0.500", true, Some(0.5)),
            ("1,234.56", false, Some(1234.56)),
            ("1.234,56", true, Some(1234.56)),
            ("1 234,5", false, Some(1234.5)),
            ("1'234.5", false, Some(1234.5)),
            ("1,234,567", false, Some(1_234_567.0)),
            ("-2", false, Some(-2.0)),
            ("-.5", false, Some(-0.5)),
            ("", false, None),
            ("  ", false, None),
            ("abc", false, None),
            ("1.2.3", true, Some(123.0)),
            ("1e5", false, None),
            ("-", false, None),
            (".", false, None),
        ] {
            assert_eq!(
                parse_decimal(text, comma),
                expected,
                "{text:?} comma={comma}"
            );
        }
    }

    #[test]
    fn field_text_reads_back_unchanged() {
        for value in [0.001, 1.5, 1234.567, 0.1 + 0.2, 100.0, 0.000_000_01] {
            for comma in [false, true] {
                let text = decimal_text(value, comma);
                assert!(!text.contains("e"), "{text}");
                assert_eq!(
                    parse_decimal(&text, comma),
                    Some(value),
                    "{text} comma={comma}"
                );
            }
        }
        assert_eq!(decimal_text(1.5, true), "1,5");
    }

    #[test]
    fn increments_round_down_without_float_noise() {
        assert!(is_aligned(0.3, 0.1));
        assert!(is_aligned(0.007, 0.001));
        assert!(!is_aligned(0.0005, 0.001));
        assert!(is_aligned(5.0, 0.0));
        // Prices far larger than their tick: the float noise of the quotient is not a fraction.
        for price in [83_105.43, 118_150.99, 67_432.19, 99_999.999_999_99] {
            assert!(is_aligned(price, 0.000_000_01), "{price}");
        }
        assert!(!is_aligned(83_105.000_000_001, 0.000_000_01));
        assert!(is_aligned(100.5, 0.5));
        assert!(!is_aligned(100.25, 0.5));
        assert!(is_aligned(5.0, 1.0));
        assert!(!is_aligned(5.5, 1.0));
        assert!(is_aligned(118_150.99, 0.01));
        assert!(!is_aligned(118_150.995, 0.01));
        assert!(!is_aligned(f64::NAN, 0.01));
        assert_eq!(rounded_down(0.3, 0.1), 0.3);
        assert_eq!(rounded_down(1.2345, 0.001), 1.234);
        assert_eq!(rounded_down(7.9, 1.0), 7.0);
        assert_eq!(rounded_down(1.234, 0.0), 1.234);
        assert_eq!(rounded_to_tick(100.004, &btc()), 100.0);
        assert_eq!(rounded_to_tick(100.006, &btc()), 100.01);
    }

    #[test]
    fn a_price_can_be_typed_back_as_the_app_shows_it() {
        // Every step of every Treasury, as the app's own printer writes it.
        for symbol in ["ZT=F", "ZF=F", "ZN=F", "ZB=F"] {
            let instrument = PaperInstrument::chart(symbol, symbol, DataSource::Yahoo);
            let tick = instrument.tick_size;
            let mut ticket = TicketDraft::new(instrument);
            ticket.kind = PaperOrderType::Limit;
            for step in 0..(1.0 / tick) as u32 {
                let price = 112.0 + f64::from(step) * tick;
                ticket.limit_price_text = fmt::price(price, &ticket.instrument);
                assert_eq!(ticket.limit_price(), Some(price), "{symbol} {step}");
                assert!(ticket.issues().is_empty(), "{symbol} {step}");
            }
        }

        // 1/64 of a point has six places, and the market is written in five.
        let note = PaperInstrument::chart("ZN=F", "ZN", DataSource::Yahoo);
        let price = 112.015_625;
        let shown = fmt::price(price, &note);
        assert_eq!(shown, "112.01562");
        let mut ticket = TicketDraft::new(note);
        ticket.quantity_text = "1".into();
        ticket.kind = PaperOrderType::StopLimit;
        ticket.limit_price_text = shown.clone();
        ticket.stop_price_text = shown;
        ticket.take_profit_text = "112.51562".into();
        ticket.stop_loss_text = "111.98438".into();
        assert!(ticket.issues().is_empty(), "{:?}", ticket.issues());
        // The order is at the step itself, which is what the engine takes.
        let request = ticket.request(1).unwrap();
        assert_eq!(request.limit_price, Some(price));
        assert_eq!(request.stop_price, Some(price));
        assert_eq!(request.take_profit, Some(112.515_625));
        assert_eq!(request.stop_loss, Some(111.984_375));

        // A price that is not how a step is written is still refused.
        for text in ["112.0156", "112.01561", "112.02"] {
            ticket.limit_price_text = text.into();
            assert_eq!(
                ticket
                    .issues()
                    .get(&TicketField::LimitPrice)
                    .map(String::as_str),
                Some("Must be a multiple of 0.015625."),
                "{text}"
            );
        }
    }

    #[test]
    fn the_base_symbol_comes_from_the_pair() {
        assert_eq!(base_symbol(&btc()), "BTC");
        let mut stock = PaperInstrument::chart("aapl", "Apple", DataSource::Alpaca);
        assert_eq!(base_symbol(&stock), "AAPL");
        stock.display_name = "/X".into();
        assert_eq!(base_symbol(&stock), "AAPL", "an empty base falls back");
    }

    #[test]
    fn a_fresh_ticket_starts_sensibly() {
        let stock = PaperInstrument::chart("AAPL", "AAPL", DataSource::Alpaca);
        let ticket = TicketDraft::opening(stock, Some(189.499), PaperOrderSide::Sell);
        assert_eq!(
            ticket.quantity_text, "1",
            "whole-unit instruments start at one"
        );
        assert_eq!(ticket.side, PaperOrderSide::Sell);
        let crypto = TicketDraft::opening(btc(), Some(100.004), PaperOrderSide::Buy);
        assert_eq!(
            crypto.quantity_text, "",
            "a fractional default of 1 would be a full coin"
        );
        assert_eq!(crypto.limit_price_text, "100");
        assert_eq!(crypto.stop_price_text, "100");
        assert!(
            TicketDraft::opening(btc(), None, PaperOrderSide::Buy)
                .limit_price_text
                .is_empty()
        );
    }

    #[test]
    fn market_orders_value_at_the_side_they_trade() {
        let mut ticket = draft();
        ticket.quantity_text = "2".into();
        assert_eq!(ticket.market_price(), Some(101.0), "buy at the ask");
        ticket.side = PaperOrderSide::Sell;
        assert_eq!(ticket.market_price(), Some(99.0), "sell at the bid");
        ticket.bid = None;
        ticket.ask = None;
        assert_eq!(
            ticket.market_price(),
            Some(100.0),
            "last when there is no book"
        );
    }

    #[test]
    fn limits_and_stops_value_at_their_own_price() {
        let mut ticket = draft();
        ticket.quantity_text = "2".into();
        ticket.kind = PaperOrderType::Limit;
        ticket.limit_price_text = "95".into();
        assert_eq!(ticket.valuation_price(), Some(95.0));
        assert_eq!(ticket.notional(), Some(190.0));
        ticket.kind = PaperOrderType::Stop;
        ticket.stop_price_text = "110".into();
        assert_eq!(ticket.valuation_price(), Some(110.0));
        ticket.kind = PaperOrderType::StopLimit;
        assert!(ticket.uses_limit_price() && ticket.uses_stop_price());
        assert_eq!(
            ticket.valuation_price(),
            Some(95.0),
            "stop-limit values at the limit"
        );
    }

    #[test]
    fn margin_is_charged_only_for_added_exposure() {
        let mut ticket = draft();
        ticket.quantity_text = "10".into();
        ticket.leverage = 5.0;
        assert_eq!(ticket.required_margin(), Some(10.0 * 101.0 / 5.0));
        ticket.side = PaperOrderSide::Sell;
        ticket.existing_signed_quantity = 4.0;
        assert_eq!(ticket.reducible_quantity(), 4.0);
        assert_eq!(ticket.required_margin(), Some(6.0 * 99.0 / 5.0));
        ticket.quantity_text = "3".into();
        assert_eq!(
            ticket.required_margin(),
            Some(0.0),
            "a pure reduction needs no margin"
        );
        ticket.side = PaperOrderSide::Buy;
        assert_eq!(ticket.reducible_quantity(), 0.0, "buying adds to a long");
        ticket.leverage = 0.2;
        assert_eq!(
            ticket.required_margin(),
            Some(3.0 * 101.0),
            "leverage never goes below 1"
        );
    }

    #[test]
    fn fees_follow_the_commission_setting() {
        let mut ticket = draft();
        ticket.quantity_text = "2".into();
        assert_eq!(ticket.estimated_fee(), None);
        ticket.commission = PaperCommissionConfiguration::FixedPerOrder { value: 1.5 };
        assert_eq!(ticket.estimated_fee(), Some(1.5));
        ticket.commission = PaperCommissionConfiguration::Percentage { value: 0.1 };
        assert!((ticket.estimated_fee().unwrap() - 0.202).abs() < 1e-9);
        ticket.commission = PaperCommissionConfiguration::PerContract { value: 0.5 };
        assert_eq!(ticket.estimated_fee(), Some(1.0));
    }

    #[test]
    fn running_out_of_funds_blocks_the_ticket_and_names_the_shortfall() {
        let mut ticket = draft();
        ticket.quantity_text = "1".into();
        assert!(!ticket.exceeds_funds());
        assert_eq!(ticket.shortfall(), None);
        ticket.available_funds = Some(60.0);
        assert!(ticket.exceeds_funds());
        assert_eq!(ticket.shortfall(), Some(41.0));
        ticket.available_funds = None;
        assert!(!ticket.exceeds_funds(), "unknown funds never block");
    }

    #[test]
    fn an_empty_ticket_is_missing_not_wrong() {
        let mut ticket = draft();
        assert!(ticket.issues().is_empty());
        ticket.kind = PaperOrderType::StopLimit;
        assert!(ticket.issues().is_empty());
    }

    #[test]
    fn quantities_are_checked_against_the_instrument() {
        let mut ticket = draft();
        for (text, issue) in [
            ("abc", Some("Enter a number.")),
            ("0", Some("Must be greater than zero.")),
            ("-1", Some("Must be greater than zero.")),
            ("0.0005", Some("Minimum is 0.001.")),
            ("0.0015", Some("Must be a multiple of 0.001.")),
            ("0.002", None),
            ("1,5", None),
        ] {
            ticket.quantity_text = text.into();
            assert_eq!(
                ticket
                    .issues()
                    .get(&TicketField::Quantity)
                    .map(String::as_str),
                issue,
                "{text}"
            );
        }
    }

    #[test]
    fn prices_must_sit_on_a_tick() {
        let mut ticket = draft();
        ticket.quantity_text = "1".into();
        ticket.kind = PaperOrderType::Limit;
        ticket.limit_price_text = "99.999".into();
        assert_eq!(
            ticket
                .issues()
                .get(&TicketField::LimitPrice)
                .map(String::as_str),
            Some("Must be a multiple of 0.01.")
        );
        ticket.limit_price_text = "99.99".into();
        assert!(ticket.issues().is_empty());
        ticket.limit_price_text = "x".into();
        assert_eq!(
            ticket
                .issues()
                .get(&TicketField::LimitPrice)
                .map(String::as_str),
            Some("Enter a number.")
        );
        ticket.kind = PaperOrderType::Market;
        assert!(
            ticket.issues().is_empty(),
            "a hidden price field is never an issue"
        );
    }

    #[test]
    fn protection_sits_on_the_right_side_of_the_entry() {
        let mut ticket = draft();
        ticket.quantity_text = "1".into();
        ticket.take_profit_text = "100".into();
        ticket.stop_loss_text = "110".into();
        let issues = ticket.issues();
        assert_eq!(issues[&TicketField::TakeProfit], "Must be above 101.");
        assert_eq!(issues[&TicketField::StopLoss], "Must be below 101.");
        ticket.take_profit_text = "120".into();
        ticket.stop_loss_text = "95".into();
        assert!(ticket.issues().is_empty());
        ticket.side = PaperOrderSide::Sell;
        let issues = ticket.issues();
        assert_eq!(issues[&TicketField::TakeProfit], "Must be below 99.");
        assert_eq!(issues[&TicketField::StopLoss], "Must be above 99.");
    }

    #[test]
    fn the_most_an_order_can_be_rounds_down_and_respects_the_minimum() {
        let mut ticket = draft();
        assert_eq!(ticket.max_quantity(), Some(99.009));
        ticket.leverage = 2.0;
        assert_eq!(ticket.max_quantity(), Some(198.019));
        ticket.available_funds = Some(0.0);
        assert_eq!(ticket.max_quantity(), None);
        ticket.available_funds = Some(0.05);
        assert_eq!(ticket.max_quantity(), None, "below the minimum size");
        ticket.available_funds = None;
        assert_eq!(ticket.max_quantity(), None);
    }

    #[test]
    fn the_most_an_order_can_be_is_what_the_engine_accepts() {
        let mut ticket = draft();
        // All of $10,000 at 0.1 %: the order and its fee fit, not the order alone.
        ticket.commission = PaperCommissionConfiguration::Percentage { value: 0.1 };
        let most = ticket.max_quantity().unwrap();
        ticket.quantity_text = most.to_string();
        assert!(!ticket.exceeds_funds(), "{most}");
        ticket.quantity_text = (most + 0.01).to_string();
        assert!(ticket.exceeds_funds());

        // Long 5 with nothing left: selling it needs no funds.
        let mut ticket = draft();
        ticket.commission = PaperCommissionConfiguration::None;
        ticket.available_funds = Some(0.0);
        ticket.existing_signed_quantity = 5.0;
        ticket.side = PaperOrderSide::Sell;
        assert_eq!(ticket.max_quantity(), Some(5.0));
    }

    #[test]
    fn the_request_carries_only_the_prices_the_type_uses() {
        let mut ticket = draft();
        ticket.quantity_text = "0.5".into();
        ticket.limit_price_text = "95".into();
        ticket.stop_price_text = "90".into();
        ticket.take_profit_text = "120".into();
        let request = ticket.request(7).unwrap();
        assert_eq!(request.account_id, 7);
        assert_eq!(request.quantity, 0.5);
        assert_eq!((request.limit_price, request.stop_price), (None, None));
        assert_eq!(request.take_profit, Some(120.0));
        ticket.kind = PaperOrderType::StopLimit;
        let request = ticket.request(7).unwrap();
        assert_eq!(
            (request.limit_price, request.stop_price),
            (Some(95.0), Some(90.0))
        );
        ticket.quantity_text.clear();
        assert_eq!(ticket.request(7), None);
    }
}
