//! The take-profit and stop-loss levels typed into the order sheet. A price may be typed as one,
//! or as a distance from the entry (ticks, a percentage) or what it makes or loses. The order is
//! sent with prices: [`TradeDraft::resolve`](super::draft::TradeDraft::resolve) works them out.

use degenview_brokers::model::ticket::parse_decimal;
use degenview_brokers::{Decimal, Side};

use super::price::{is_tick, snap_price};
use super::sizing::{Basis, part_of, percent_of};

/// How many levels an order may have.
pub const MAX_LEVELS: usize = 10;

/// How far from the entry an exit starts when it is switched on, in percent of the price.
const DEFAULT_DISTANCE: Decimal = Decimal::ONE;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ExitKind {
    TakeProfit,
    StopLoss,
}

impl ExitKind {
    pub const BOTH: [Self; 2] = [Self::TakeProfit, Self::StopLoss];

    /// Whether this exit of an order of `side` lies above its entry.
    pub fn is_above(self, side: Side) -> bool {
        (side == Side::Buy) == (self == Self::TakeProfit)
    }
}

/// How an exit is typed.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ExitMode {
    #[default]
    Price,
    /// Ticks away from the entry.
    Ticks,
    /// Percent of the entry price away from it.
    Percent,
    /// The profit or loss there, in money.
    Amount,
    /// That profit or loss as a part of the balance.
    BalancePercent,
}

impl ExitMode {
    pub const ALL: [Self; 5] = [
        Self::Price,
        Self::Ticks,
        Self::Percent,
        Self::Amount,
        Self::BalancePercent,
    ];

    /// Whether the price depends on how much is closed there.
    pub fn needs_size(self) -> bool {
        matches!(self, Self::Amount | Self::BalancePercent)
    }

    /// The price `value`, typed in this mode, stands for, on the market's step. `units` is how much
    /// is closed there.
    fn price(
        self,
        value: Decimal,
        kind: ExitKind,
        basis: &Basis,
        units: Option<Decimal>,
    ) -> Option<Decimal> {
        let entry = basis.entry?;
        let distance = match self {
            Self::Price => return Some(value),
            Self::Ticks => is_tick(basis.price_increment)
                .then(|| value.checked_mul(basis.price_increment))??,
            Self::Percent => part_of(value, entry)?,
            Self::Amount => value.checked_div(money_per_point(basis, units)?)?,
            Self::BalancePercent => {
                part_of(value, basis.facts.balance)?.checked_div(money_per_point(basis, units)?)?
            }
        };
        let price = if kind.is_above(basis.side) {
            entry.checked_add(distance)?
        } else {
            entry.checked_sub(distance)?
        };
        Some(snap_price(price, basis.price_increment))
    }

    /// What the exit at `price` is in this mode: a distance in the exit's own direction, so an exit
    /// on the wrong side of the entry is negative.
    pub fn value(
        self,
        price: Decimal,
        kind: ExitKind,
        basis: &Basis,
        units: Option<Decimal>,
    ) -> Option<Decimal> {
        if self == Self::Price {
            return Some(price);
        }
        let entry = basis.entry?;
        let distance = distance(price, kind, basis)?;
        match self {
            Self::Price => Some(price),
            Self::Ticks => is_tick(basis.price_increment)
                .then(|| distance.checked_div(basis.price_increment))?,
            Self::Percent => percent_of(distance, entry),
            Self::Amount => distance.checked_mul(money_per_point(basis, units)?),
            Self::BalancePercent => percent_of(
                distance.checked_mul(money_per_point(basis, units)?)?,
                basis.facts.balance,
            ),
        }
    }

    /// The text a value of this mode is typed as when the sheet fills it in.
    pub fn typed(self, value: Decimal) -> String {
        let value = match self {
            Self::Price => value,
            Self::Ticks => value.round_dp(1),
            Self::Amount => value.round_dp(2),
            Self::Percent | Self::BalancePercent => value.round_dp(4),
        };
        value.normalize().to_string()
    }
}

/// How far `price` lies from the entry in the exit's own direction.
pub fn distance(price: Decimal, kind: ExitKind, basis: &Basis) -> Option<Decimal> {
    let up = price.checked_sub(basis.entry?)?;
    Some(if kind.is_above(basis.side) { up } else { -up })
}

fn money_per_point(basis: &Basis, units: Option<Decimal>) -> Option<Decimal> {
    let money = units?.checked_mul(basis.facts.point_value)?;
    (money > Decimal::ZERO).then_some(money)
}

/// One exit of a level.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExitEntry {
    /// The exit is part of the order.
    pub on: bool,
    pub mode: ExitMode,
    /// The other way of saying it that stands beside the field.
    pub shown: ExitMode,
    /// What is typed, in `mode`; unused for a price, which is `price_text` itself.
    pub typed: String,
    /// The price the order is sent with: typed, or worked out from `typed`.
    pub price_text: String,
}

impl ExitEntry {
    fn new(shown: ExitMode) -> Self {
        Self {
            on: false,
            mode: ExitMode::Price,
            shown,
            typed: String::new(),
            price_text: String::new(),
        }
    }

    pub fn price(&self) -> Option<Decimal> {
        parse_decimal(&self.price_text).ok().flatten()
    }

    /// The text the field edits.
    pub fn text_mut(&mut self) -> &mut String {
        if self.mode == ExitMode::Price {
            &mut self.price_text
        } else {
            &mut self.typed
        }
    }

    pub(super) fn resolve(&mut self, kind: ExitKind, basis: &Basis, units: Option<Decimal>) {
        if self.mode == ExitMode::Price {
            return;
        }
        self.price_text = match parse_decimal(&self.typed) {
            // Not a number: left as typed, for the check to say so.
            Err(_) => self.typed.clone(),
            Ok(None) => String::new(),
            Ok(Some(value)) => self
                .mode
                .price(value, kind, basis, units)
                .map_or_else(String::new, |price| price.normalize().to_string()),
        };
    }

    /// Puts the exit at `price`, written the way it is typed. A mode that cannot say this price
    /// (an amount, with no size yet) becomes a plain price.
    pub fn set_price(
        &mut self,
        price: Decimal,
        kind: ExitKind,
        basis: &Basis,
        units: Option<Decimal>,
    ) {
        self.price_text = price.normalize().to_string();
        match self.mode.value(price, kind, basis, units) {
            Some(value) => self.typed = self.mode.typed(value),
            None => self.mode = ExitMode::Price,
        }
    }

    /// Changes how the exit is typed; the price stays.
    pub fn set_mode(
        &mut self,
        mode: ExitMode,
        kind: ExitKind,
        basis: &Basis,
        units: Option<Decimal>,
    ) {
        if self.shown == mode {
            self.shown = self.mode;
        }
        self.mode = mode;
        match self.price() {
            Some(price) => self.set_price(price, kind, basis, units),
            None => {
                self.typed.clear();
                self.price_text.clear();
            }
        }
    }

    /// Switches the exit on. One that has no price yet, or one the entry has since passed, starts
    /// a percent away.
    pub fn turn_on(&mut self, kind: ExitKind, basis: &Basis, units: Option<Decimal>) {
        self.on = true;
        let stands = self
            .price()
            .and_then(|price| distance(price, kind, basis))
            .is_some_and(|distance| distance > Decimal::ZERO);
        if !stands
            && let Some(price) = ExitMode::Percent.price(DEFAULT_DISTANCE, kind, basis, units)
        {
            self.set_price(price, kind, basis, units);
        }
    }

    fn clear(&mut self) {
        self.on = false;
        self.typed.clear();
        self.price_text.clear();
    }
}

/// How much of the order a level closes. Only typed where there is more than one level: a single
/// one closes all of it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LevelSize {
    /// `typed` is a percentage of the order rather than units.
    pub percent: bool,
    pub typed: String,
    /// The units the order is sent with.
    pub units_text: String,
}

impl LevelSize {
    fn share(percent: Decimal) -> Self {
        Self {
            percent: true,
            typed: percent.round_dp(4).normalize().to_string(),
            units_text: String::new(),
        }
    }

    /// What is typed, unless it is past anything that could be added up.
    fn typed_value(&self) -> Option<Decimal> {
        parse_decimal(&self.typed)
            .ok()
            .flatten()
            .filter(|value| *value <= Decimal::from(1_000_000_000_000_u64))
    }

    pub fn units(&self) -> Option<Decimal> {
        parse_decimal(&self.units_text).ok().flatten()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExitLevelDraft {
    pub size: LevelSize,
    pub take_profit: ExitEntry,
    pub stop_loss: ExitEntry,
}

impl Default for ExitLevelDraft {
    fn default() -> Self {
        Self {
            size: LevelSize::share(Decimal::ONE_HUNDRED),
            take_profit: ExitEntry::new(ExitMode::Percent),
            stop_loss: ExitEntry::new(ExitMode::Amount),
        }
    }
}

impl ExitLevelDraft {
    pub fn entry(&self, kind: ExitKind) -> &ExitEntry {
        match kind {
            ExitKind::TakeProfit => &self.take_profit,
            ExitKind::StopLoss => &self.stop_loss,
        }
    }

    pub fn entry_mut(&mut self, kind: ExitKind) -> &mut ExitEntry {
        match kind {
            ExitKind::TakeProfit => &mut self.take_profit,
            ExitKind::StopLoss => &mut self.stop_loss,
        }
    }

    pub fn is_on(&self) -> bool {
        self.take_profit.on || self.stop_loss.on
    }
}

/// What the levels come to together.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExitTotals {
    /// The part of the order with a stop loss, in percent.
    pub protected: Option<Decimal>,
    /// What is made if every take profit is hit, over what is lost if every stop is.
    pub reward_to_risk: Option<Decimal>,
}

/// The levels of a draft; never empty, so there is always one to type into.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Exits {
    levels: Vec<ExitLevelDraft>,
}

impl Default for Exits {
    fn default() -> Self {
        Self {
            levels: vec![ExitLevelDraft::default()],
        }
    }
}

impl Exits {
    pub fn levels(&self) -> &[ExitLevelDraft] {
        &self.levels
    }

    pub fn level_mut(&mut self, index: usize) -> Option<&mut ExitLevelDraft> {
        self.levels.get_mut(index)
    }

    pub fn is_split(&self) -> bool {
        self.levels.len() > 1
    }

    pub fn any_on(&self) -> bool {
        self.levels.iter().any(ExitLevelDraft::is_on)
    }

    /// Back to one level with nothing on; how its exits are typed stays.
    pub fn clear(&mut self) {
        self.levels.truncate(1);
        let level = &mut self.levels[0];
        level.size = LevelSize::share(Decimal::ONE_HUNDRED);
        level.take_profit.clear();
        level.stop_loss.clear();
    }

    /// The part of the order a level closes, in percent.
    pub fn share(&self, index: usize, order: Option<Decimal>) -> Option<Decimal> {
        if !self.is_split() {
            return Some(Decimal::ONE_HUNDRED);
        }
        let size = &self.levels.get(index)?.size;
        if size.percent {
            size.typed_value()
        } else {
            percent_of(size.typed_value()?, order?)
        }
    }

    /// How much a level closes.
    pub fn units(&self, index: usize, order: Option<Decimal>) -> Option<Decimal> {
        if self.is_split() {
            self.levels.get(index)?.size.units()
        } else {
            order
        }
    }

    /// Adds a level: for what the others leave open, or else for half of the last one. Its exits
    /// start where the last level's are, so no part of the order loses its stop.
    pub fn add_level(&mut self, order: Option<Decimal>) {
        if self.levels.len() >= MAX_LEVELS {
            return;
        }
        let shares: Vec<Decimal> = (0..self.levels.len())
            .map(|index| self.share(index, order).unwrap_or_default())
            .collect();
        let open = Decimal::ONE_HUNDRED - shares.iter().copied().sum::<Decimal>();
        let last = self.levels.len() - 1;
        let share = if open > Decimal::ZERO {
            open
        } else {
            let half = (shares[last] / Decimal::TWO).round_dp(4);
            self.levels[last].size = LevelSize::share(shares[last] - half);
            half
        };
        let mut level = self.levels[last].clone();
        level.size = LevelSize::share(share);
        self.levels.push(level);
    }

    /// Takes a level away; the only one is emptied instead.
    pub fn remove_level(&mut self, index: usize) {
        if !self.is_split() {
            self.clear();
        } else if index < self.levels.len() {
            self.levels.remove(index);
            if !self.is_split() {
                self.levels[0].size = LevelSize::share(Decimal::ONE_HUNDRED);
            }
        }
    }

    /// Changes whether a level's size is typed as a percentage or in units; the size stays.
    pub fn set_percent(&mut self, index: usize, percent: bool, order: Option<Decimal>) {
        let value = if percent {
            self.share(index, order).map(|share| share.round_dp(4))
        } else {
            self.units(index, order)
        };
        if let Some(level) = self.levels.get_mut(index) {
            level.size.percent = percent;
            level.size.typed =
                value.map_or_else(String::new, |value| value.normalize().to_string());
        }
    }

    /// Makes the stops and the levels stand without a size, which is about to be worked out from
    /// them: a stop typed as an amount becomes a price, a level in units a part of the order.
    pub(super) fn free_from_size(&mut self, basis: &Basis, order: Option<Decimal>) {
        for index in 0..self.levels.len() {
            let units = self.units(index, order);
            if !self.levels[index].size.percent {
                self.set_percent(index, true, order);
            }
            let stop = &mut self.levels[index].stop_loss;
            if stop.mode.needs_size() {
                stop.set_mode(ExitMode::Price, ExitKind::StopLoss, basis, units);
            }
        }
    }

    /// What one unit of the order loses when every stop is hit. `None` unless stops cover all of
    /// it: a size worked out from half the risk would be twice what was asked for.
    pub fn risk_per_unit(&self, basis: &Basis, order: Option<Decimal>) -> Option<Decimal> {
        let mut covered = Decimal::ZERO;
        let mut risk = Decimal::ZERO;
        for (index, level) in self.levels.iter().enumerate() {
            let share = self.share(index, order)?;
            covered = covered.checked_add(share)?;
            if !level.stop_loss.on {
                return None;
            }
            let distance = distance(level.stop_loss.price()?, ExitKind::StopLoss, basis)?;
            if distance <= Decimal::ZERO || share < Decimal::ZERO {
                return None;
            }
            risk = risk.checked_add(part_of(share, distance)?)?;
        }
        // Shares are kept to four places, so thirds do not add up to the last digit.
        ((covered - Decimal::ONE_HUNDRED).abs() <= Decimal::new(1, 2))
            .then(|| risk.checked_mul(basis.facts.point_value))?
    }

    /// Works out how much each level closes of `order`.
    pub(super) fn resolve_sizes(&mut self, order: Option<Decimal>, increment: Decimal) {
        // Rounding where each percentage ends, not each one, keeps halves of an odd number of
        // shares adding up to all of them.
        let (mut ends, mut placed) = (Decimal::ZERO, Decimal::ZERO);
        for level in &mut self.levels {
            let size = &mut level.size;
            size.units_text = match parse_decimal(&size.typed) {
                Err(_) => size.typed.clone(),
                Ok(None) => String::new(),
                Ok(Some(value)) if !size.percent => value.normalize().to_string(),
                Ok(Some(value)) => {
                    let units = order.and_then(|order| {
                        ends = ends.checked_add(value)?;
                        let end = floor_near(part_of(ends, order)?, increment);
                        let units = end - placed;
                        placed = end;
                        Some(units)
                    });
                    units.map_or_else(String::new, |units| units.normalize().to_string())
                }
            };
        }
    }

    pub(super) fn resolve_prices(&mut self, basis: &Basis, order: Option<Decimal>, sized: bool) {
        for index in 0..self.levels.len() {
            let units = self.units(index, order);
            for kind in ExitKind::BOTH {
                let entry = self.levels[index].entry_mut(kind);
                if entry.mode.needs_size() == sized {
                    entry.resolve(kind, basis, units);
                }
            }
        }
    }

    pub fn totals(&self, basis: &Basis, order: Option<Decimal>) -> ExitTotals {
        let order = order.filter(|order| *order > Decimal::ZERO);
        let (mut protected, mut reward, mut risk) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
        for (index, level) in self.levels.iter().enumerate() {
            let share = self.share(index, order).unwrap_or_default();
            let made = |kind: ExitKind| {
                let entry = level.entry(kind);
                let price = entry.price().filter(|_| entry.on)?;
                // An exit on the wrong side of the entry protects nothing.
                let way = distance(price, kind, basis).filter(|way| *way > Decimal::ZERO)?;
                part_of(share, way)
            };
            if let Some(loss) = made(ExitKind::StopLoss) {
                protected += share;
                risk = risk.saturating_add(loss);
            }
            reward = reward.saturating_add(made(ExitKind::TakeProfit).unwrap_or_default());
        }
        ExitTotals {
            protected: self.any_on().then_some(protected),
            reward_to_risk: (risk > Decimal::ZERO && reward > Decimal::ZERO)
                .then(|| reward.checked_div(risk))
                .flatten(),
        }
    }
}

/// `value` rounded down to `increment`, but not for want of the last digit a percentage kept to
/// four places drops (33.3333% three times).
fn floor_near(value: Decimal, increment: Decimal) -> Decimal {
    if increment <= Decimal::ZERO {
        return value;
    }
    let Some(steps) = value.checked_div(increment) else {
        return value;
    };
    let nearest = steps.round();
    let steps = if (steps - nearest).abs() <= nearest.abs() * Decimal::new(1, 6) {
        nearest
    } else {
        steps.floor()
    };
    steps * increment
}

#[cfg(test)]
mod tests {
    use super::super::sizing::tests::{basis, d};
    use super::*;

    fn typed(mode: ExitMode, text: &str, kind: ExitKind, units: Option<Decimal>) -> ExitEntry {
        let mut entry = ExitEntry::new(ExitMode::Price);
        entry.on = true;
        entry.mode = mode;
        entry.typed = text.to_owned();
        entry.resolve(kind, &basis(), units);
        entry
    }

    #[test]
    fn every_way_of_typing_an_exit_comes_to_the_same_price() {
        let units = Some(d("0.1"));
        let kind = ExitKind::TakeProfit;
        let price = d("51630.75");
        for (mode, text) in [
            (ExitMode::Ticks, "50000"),
            (ExitMode::Amount, "50"),
            (ExitMode::Percent, "0.97788513"),
            (ExitMode::BalancePercent, "4.9961030"),
        ] {
            assert_eq!(
                typed(mode, text, kind, units).price(),
                Some(price),
                "{mode:?}"
            );
        }
        // The same distance is below the entry for a stop, and the other way about for a sell.
        let stop = typed(ExitMode::Ticks, "50000", ExitKind::StopLoss, None);
        assert_eq!(stop.price(), Some(d("50630.75")));
        let sell = Basis {
            side: Side::Sell,
            ..basis()
        };
        let mut entry = typed(ExitMode::Ticks, "50000", kind, None);
        entry.resolve(kind, &sell, None);
        assert_eq!(entry.price(), Some(d("50630.75")));
        assert_eq!(
            ExitMode::Amount.value(d("50630.75"), kind, &sell, units),
            Some(d("50.0"))
        );
    }

    #[test]
    fn ticks_are_only_counted_where_the_market_has_one() {
        let unknown = Basis {
            price_increment: d("0.00000001"),
            ..basis()
        };
        let kind = ExitKind::TakeProfit;
        assert_eq!(
            ExitMode::Ticks.value(d("51642"), kind, &unknown, None),
            None
        );
        // A distance still lands on a price a person can read.
        assert_eq!(
            ExitMode::Percent.price(d("1.0333"), kind, &unknown, None),
            Some(d("51659.08"))
        );
    }

    #[test]
    fn a_number_too_large_to_count_is_no_price_rather_than_a_crash() {
        let huge = Decimal::MAX.to_string();
        let mut exits = Exits::default();
        exits.add_level(None);
        for level in &mut exits.levels {
            level.size.typed.clone_from(&huge);
            for kind in ExitKind::BOTH {
                level.entry_mut(kind).on = true;
                level.entry_mut(kind).price_text.clone_from(&huge);
            }
        }
        for order in [None, Some(Decimal::MAX), Some(d("0.0001"))] {
            exits.resolve_sizes(order, d("0.0001"));
            let _ = exits.totals(&basis(), order);
            let _ = exits.risk_per_unit(&basis(), order);
            exits.clone().add_level(order);
        }
        for mode in ExitMode::ALL {
            let entry = typed(mode, &huge, ExitKind::StopLoss, Some(d("0.0001")));
            let _ = mode.value(
                Decimal::MAX,
                ExitKind::StopLoss,
                &basis(),
                Some(Decimal::MAX),
            );
            let _ = entry.price();
        }
    }

    #[test]
    fn an_amount_with_no_size_has_no_price_and_a_word_is_left_for_the_check() {
        assert_eq!(
            typed(ExitMode::Amount, "50", ExitKind::StopLoss, None).price_text,
            ""
        );
        assert_eq!(
            typed(ExitMode::Percent, "abc", ExitKind::StopLoss, None).price_text,
            "abc"
        );
    }

    #[test]
    fn changing_how_an_exit_is_typed_keeps_its_price() {
        let units = Some(d("0.1"));
        let kind = ExitKind::StopLoss;
        let mut entry = ExitEntry::new(ExitMode::Amount);
        entry.turn_on(kind, &basis(), units);
        let price = entry.price().unwrap();
        assert_eq!(price, d("50619.44"), "a percent below the entry");
        entry.set_mode(ExitMode::Ticks, kind, &basis(), units);
        assert_eq!(entry.typed, "51131");
        entry.resolve(kind, &basis(), units);
        assert_eq!(entry.price(), Some(price));
        // An amount needs a size; without one the exit stays a price instead of vanishing.
        entry.set_mode(ExitMode::Amount, kind, &basis(), None);
        assert_eq!((entry.mode, entry.price()), (ExitMode::Price, Some(price)));
    }

    #[test]
    fn a_new_level_takes_what_is_open_or_half_of_the_last_and_keeps_its_stop() {
        let order = Some(d("3"));
        let mut exits = Exits::default();
        exits.levels[0]
            .stop_loss
            .turn_on(ExitKind::StopLoss, &basis(), order);
        exits.add_level(order);
        exits.resolve_sizes(order, Decimal::ONE);
        assert_eq!(
            (exits.units(0, order), exits.units(1, order)),
            (Some(d("1")), Some(d("2")))
        );
        assert_eq!(exits.totals(&basis(), order).protected, Some(d("100")));
        exits.levels[1].size.typed = "20".to_owned();
        assert_eq!(
            exits.risk_per_unit(&basis(), order),
            None,
            "not all of it is covered"
        );
        exits.add_level(order);
        assert_eq!(exits.share(2, order), Some(d("30")));
        exits.remove_level(2);
        exits.remove_level(1);
        assert_eq!(exits.units(0, order), order, "one level closes all of it");
    }

    #[test]
    fn thirds_cover_the_whole_order() {
        let order = Some(d("0.3"));
        let mut exits = Exits::default();
        exits.add_level(order);
        exits.add_level(order);
        for level in &mut exits.levels {
            level.size.typed = "33.3333".to_owned();
        }
        exits.resolve_sizes(order, d("0.1"));
        for index in 0..3 {
            assert_eq!(exits.units(index, order), Some(d("0.1")));
        }
    }

    #[test]
    fn the_totals_weigh_each_level_by_its_share() {
        let order = Some(d("1"));
        let mut exits = Exits::default();
        exits.add_level(order);
        for (level, profit, loss) in [(0, "51230.75", "51030.75"), (1, "51430.75", "51030.75")] {
            for (kind, price) in [(ExitKind::TakeProfit, profit), (ExitKind::StopLoss, loss)] {
                let entry = exits.levels[level].entry_mut(kind);
                entry.on = true;
                entry.price_text = price.to_owned();
            }
        }
        let totals = exits.totals(&basis(), order);
        // Half at 100 and half at 300 made, against 100 lost.
        assert_eq!(totals.reward_to_risk, Some(d("2")));
        assert_eq!(exits.risk_per_unit(&basis(), order), Some(d("100")));
        exits.levels[1].stop_loss.on = false;
        assert_eq!(exits.totals(&basis(), order).protected, Some(d("50")));
        // A stop past the entry protects nothing.
        exits.levels[0].stop_loss.price_text = "51230.75".to_owned();
        assert_eq!(exits.totals(&basis(), order).protected, Some(d("0")));
    }
}
