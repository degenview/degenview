//! How an order's size may be typed: in units of the asset, as the margin it takes, or as what is
//! lost if its stop loss is hit. Whatever is typed, the order is sent in units: this works them out.

use degenview_brokers::{Decimal, Side};

use super::draft::floor_to_increment;

/// What the account and the market say that turns one way of typing a size or an exit into another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SizingFacts {
    /// The account's balance, in the money the market is counted in.
    pub balance: Decimal,
    pub leverage: Decimal,
    /// What one unit gains when the price rises by one.
    pub point_value: Decimal,
}

/// Everything a draft's sizes and exits are worked out against, read once a frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Basis {
    pub facts: SizingFacts,
    pub side: Side,
    /// The price the order is valued at: its own limit or stop, else the market's.
    pub entry: Option<Decimal>,
    pub price_increment: Decimal,
    pub size_increment: Decimal,
}

/// How a size is typed.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum SizeMode {
    /// Units of the asset (coins, shares, contracts).
    #[default]
    Units,
    /// The margin the order takes: its value over the leverage.
    Margin,
    /// That margin as a part of the balance.
    BalancePercent,
    /// What is lost when the stop loss is hit.
    Risk,
    /// That loss as a part of the balance.
    RiskPercent,
}

impl SizeMode {
    pub const ALL: [Self; 5] = [
        Self::Units,
        Self::Margin,
        Self::BalancePercent,
        Self::Risk,
        Self::RiskPercent,
    ];

    pub fn is_risk(self) -> bool {
        matches!(self, Self::Risk | Self::RiskPercent)
    }

    /// The money one unit stands for in this mode, before any percentage: its margin, or its loss
    /// at the stop (`risk`, what one unit loses there).
    fn money_per_unit(self, basis: &Basis, risk: Option<Decimal>) -> Option<Decimal> {
        let money = if self.is_risk() {
            risk?
        } else {
            basis
                .entry?
                .checked_mul(basis.facts.point_value)?
                .checked_div(basis.facts.leverage.max(Decimal::ONE))?
        };
        (money > Decimal::ZERO).then_some(money)
    }

    /// The units `value`, typed in this mode, comes to: on the market's increment, rounded down so
    /// it never takes or risks more than was asked for.
    pub fn units(self, value: Decimal, basis: &Basis, risk: Option<Decimal>) -> Option<Decimal> {
        let money = match self {
            Self::Units => return Some(value),
            Self::Margin | Self::Risk => value,
            Self::BalancePercent | Self::RiskPercent => part_of(value, basis.facts.balance)?,
        };
        let units = money.checked_div(self.money_per_unit(basis, risk)?)?;
        Some(floor_to_increment(units, basis.size_increment))
    }

    /// What `units` is in this mode.
    pub fn value(self, units: Decimal, basis: &Basis, risk: Option<Decimal>) -> Option<Decimal> {
        if self == Self::Units {
            return Some(units);
        }
        let money = units.checked_mul(self.money_per_unit(basis, risk)?)?;
        match self {
            Self::BalancePercent | Self::RiskPercent => percent_of(money, basis.facts.balance),
            _ => Some(money),
        }
    }

    /// The text a value of this mode is typed as when the sheet fills it in.
    pub fn typed(self, value: Decimal) -> String {
        let value = match self {
            Self::Units => value,
            Self::Margin | Self::Risk => value.round_dp(2),
            Self::BalancePercent | Self::RiskPercent => value.round_dp(4),
        };
        value.normalize().to_string()
    }
}

/// `percent` percent of `whole`.
pub(super) fn part_of(percent: Decimal, whole: Decimal) -> Option<Decimal> {
    percent
        .checked_mul(whole)?
        .checked_div(Decimal::ONE_HUNDRED)
}

/// What percent `part` is of `whole`.
pub(super) fn percent_of(part: Decimal, whole: Decimal) -> Option<Decimal> {
    if whole <= Decimal::ZERO {
        return None;
    }
    part.checked_mul(Decimal::ONE_HUNDRED)?.checked_div(whole)
}

/// How a size is typed and which other way of saying it stands beside the field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SizeEntry {
    pub mode: SizeMode,
    pub shown: SizeMode,
    /// What is typed, in `mode`; unused in units, which the draft keeps itself.
    pub typed: String,
}

impl Default for SizeEntry {
    fn default() -> Self {
        Self {
            mode: SizeMode::Units,
            shown: SizeMode::Margin,
            typed: String::new(),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// The account and market of the proposal's picture: 1,000.78 at 50x, bitcoin at 51,130.75.
    pub fn basis() -> Basis {
        Basis {
            facts: SizingFacts {
                balance: d("1000.78"),
                leverage: d("50"),
                point_value: Decimal::ONE,
            },
            side: Side::Buy,
            entry: Some(d("51130.75")),
            price_increment: d("0.01"),
            size_increment: d("0.0001"),
        }
    }

    #[test]
    fn nine_percent_of_the_balance_is_its_margin_and_its_units() {
        let basis = basis();
        let units = SizeMode::BalancePercent
            .units(d("9"), &basis, None)
            .unwrap();
        assert_eq!(units, d("0.0880"));
        let margin = SizeMode::Margin.value(units, &basis, None).unwrap();
        assert_eq!(margin.round_dp(2), d("89.99"));
        assert_eq!(SizeMode::Margin.units(margin, &basis, None), Some(units));
        let back = SizeMode::BalancePercent.value(units, &basis, None).unwrap();
        assert!(
            back <= d("9"),
            "rounded down, never past what was asked for"
        );
    }

    #[test]
    fn a_size_by_risk_loses_what_was_typed_at_the_stop() {
        let basis = basis();
        // One unit loses 500 at the stop: 50 dollars of risk is a tenth of a unit.
        let risk = Some(d("500"));
        assert_eq!(SizeMode::Risk.units(d("50"), &basis, risk), Some(d("0.1")));
        assert_eq!(
            SizeMode::RiskPercent.units(d("5"), &basis, risk),
            Some(d("0.1000"))
        );
        // With no stop there is no size to work out, and nothing is guessed.
        assert_eq!(SizeMode::Risk.units(d("50"), &basis, None), None);
        assert_eq!(SizeMode::Risk.value(d("1"), &basis, None), None);
    }

    #[test]
    fn a_contracts_point_value_counts_in_its_margin_and_an_empty_account_has_no_percent() {
        let mut future = basis();
        future.facts.point_value = d("50");
        future.facts.leverage = Decimal::ONE;
        future.entry = Some(d("6000"));
        assert_eq!(
            SizeMode::Margin.value(d("2"), &future, None),
            Some(d("600000"))
        );
        future.facts.balance = Decimal::ZERO;
        assert_eq!(SizeMode::BalancePercent.value(d("2"), &future, None), None);
    }

    #[test]
    fn a_number_too_large_to_count_is_no_size_rather_than_a_crash() {
        let huge = Decimal::MAX;
        for mode in SizeMode::ALL {
            let _ = mode.units(huge, &basis(), Some(d("0.0001")));
            let _ = mode.value(huge, &basis(), Some(huge));
        }
    }
}
