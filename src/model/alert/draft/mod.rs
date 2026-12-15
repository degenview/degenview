//! A price alert before it is saved: what the price-alert sheet and an agent's create or edit
//! both build. The fields are kept as typed; parsing, hints, the summary and the saved form are
//! derived here, so the sheet and MCP follow one set of rules and the rules are testable without
//! a window.

use crate::i18n::{tr, tr_n};
use crate::model::alert::message::AlertMessageContext;
use crate::model::alert::{
    AlertAsset, AlertCondition, AlertFrequency, AlertSoundChoice, AlertState, FxRates, PriceAlert,
    PriceUnit, Way,
};
use crate::model::labels;
use crate::model::watchlist::quote::{Freshness, WatchlistQuote, maximum_age_secs};
use crate::model::webhook::EndpointId;
use degenview_market_core::DataSource;
use degenview_market_core::market::custom;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Crossing,
    Above,
    Below,
    Rises,
    Falls,
}

impl Direction {
    pub const ALL: [Self; 5] = [
        Self::Crossing,
        Self::Above,
        Self::Below,
        Self::Rises,
        Self::Falls,
    ];

    /// The choice of the sheet that fires the way a condition does.
    pub fn watching(way: Way) -> Self {
        match way {
            Way::Both => Self::Crossing,
            Way::Up => Self::Above,
            Way::Down => Self::Below,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Crossing => tr!("Crossing"),
            Self::Above => tr!("Above"),
            Self::Below => tr!("Below"),
            Self::Rises => tr!("Rises"),
            Self::Falls => tr!("Falls"),
        }
    }

    pub fn is_percent(self) -> bool {
        matches!(self, Self::Rises | Self::Falls)
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Self::Crossing => tr!("Notify me when the price crosses a level in either direction."),
            Self::Above => tr!("Notify me when the price crosses above a level."),
            Self::Below => tr!("Notify me when the price crosses below a level."),
            Self::Rises => tr!("Notify me when the price climbs by a percentage from now."),
            Self::Falls => tr!("Notify me when the price drops by a percentage from now."),
        }
    }
}

/// A quick target a few percent from the current price.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TargetOffset {
    pub percent: i32,
    pub target_text: String,
}

impl TargetOffset {
    /// "+5%" / "−5%".
    pub fn label(&self) -> String {
        format!(
            "{}{}%",
            if self.percent > 0 { "+" } else { "−" },
            self.percent.abs()
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HintTone {
    Warning,
    Neutral,
}

/// A price alert being made or edited, before it is saved: the fields as typed, the market it
/// is priced against, and the rules that turn them into an alert.
#[derive(Clone, Debug)]
pub struct PriceAlertDraft {
    asset: AlertAsset,
    existing: Option<PriceAlert>,
    pub direction: Direction,
    pub target: String,
    pub percent: String,
    unit: PriceUnit,
    pub frequency: AlertFrequency,
    pub note: String,
    pub sends_to_webhooks: bool,
    pub webhook_ids: Vec<EndpointId>,
    pub webhook_message: String,
    /// Whether the alert plays a sound; the choice below is kept while it is off, so turning the
    /// switch back on finds what was picked.
    pub sound_enabled: bool,
    pub picked_sound: AlertSoundChoice,
    /// The price a percentage alert counts from; fixed when the sheet opens (or kept from
    /// the saved alert).
    reference: Option<f64>,
    /// The market now, in the chosen unit; the host refreshes it while the sheet is open.
    current_price: Option<f64>,
}

impl PriceAlertDraft {
    /// A new alert is in the market's own quote; an existing one keeps its unit.
    pub fn new(asset: AlertAsset, existing: Option<PriceAlert>) -> Self {
        let mut state = Self {
            asset,
            direction: Direction::Above,
            target: String::new(),
            percent: String::new(),
            unit: PriceUnit::Quote,
            frequency: AlertFrequency::Once,
            note: String::new(),
            sends_to_webhooks: false,
            webhook_ids: Vec::new(),
            webhook_message: String::new(),
            sound_enabled: false,
            picked_sound: AlertSoundChoice::default(),
            reference: None,
            current_price: None,
            existing: None,
        };
        if let Some(alert) = existing {
            state.unit = alert.unit;
            state.frequency = alert.frequency;
            state.note = alert.note.clone();
            state.sends_to_webhooks = !alert.webhook_endpoint_ids.is_empty();
            state.webhook_ids = alert.webhook_endpoint_ids.clone();
            state.webhook_message = alert.webhook_message.clone().unwrap_or_default();
            state.sound_enabled = alert.sound_choice.is_some();
            state.picked_sound = alert.sound_choice.unwrap_or_default();
            match &alert.condition {
                AlertCondition::CrossesAbove { target } => state.target = plain(*target),
                AlertCondition::CrossesBelow { target } => {
                    state.direction = Direction::Below;
                    state.target = plain(*target);
                }
                AlertCondition::Crosses { target } => {
                    state.direction = Direction::Crossing;
                    state.target = plain(*target);
                }
                AlertCondition::RisesBy {
                    percent, reference, ..
                } => {
                    state.direction = Direction::Rises;
                    state.percent = plain(*percent);
                    state.reference = Some(*reference);
                }
                AlertCondition::FallsBy {
                    percent, reference, ..
                } => {
                    state.direction = Direction::Falls;
                    state.percent = plain(*percent);
                    state.reference = Some(*reference);
                }
                AlertCondition::Unsupported { .. } => {}
            }
            state.existing = Some(alert);
        }
        state
    }

    pub fn is_new(&self) -> bool {
        self.existing.is_none()
    }

    pub fn asset(&self) -> &AlertAsset {
        &self.asset
    }

    pub fn unit(&self) -> PriceUnit {
        self.unit
    }

    /// `value` as the alert being made states a price.
    pub fn format_price(&self, value: f64) -> String {
        self.unit.format_price(&self.asset, value)
    }

    pub fn current_price(&self) -> Option<f64> {
        self.current_price
    }

    /// Picks the unit. The price and the percentage reference were in the old one, so both
    /// are dropped until the host feeds a price in the new one.
    pub fn set_unit(&mut self, unit: PriceUnit) {
        if unit != self.unit {
            self.unit = unit;
            self.current_price = None;
            self.reference = None;
        }
    }

    /// Feeds the market price (the sheet's host calls this every frame while it is open). A
    /// percentage alert counts from the first price it sees, and again after a unit change.
    pub fn set_current_price(&mut self, price: Option<f64>) {
        if let Some(price) = price {
            self.current_price = Some(price);
            // A percentage of nothing is no distance, nor of less where that is no price.
            if self.reference.is_none() && price != 0.0 && self.asset.accepts_level(price) {
                self.reference = Some(price);
            }
        }
    }

    /// Feeds the market's quote. A price that is not live, or a conversion with no FX rate yet,
    /// leaves the draft without one rather than a wrong number.
    pub fn feed_quote(&mut self, quote: Option<&WatchlistQuote>, rates: &FxRates) {
        self.set_current_price(converted_price(quote, &self.asset, self.unit, rates));
    }

    /// The chosen unit is not the quote's own, so the draft's host needs FX rates.
    pub fn needs_fx_rates(&self) -> bool {
        self.unit.needs_rates()
    }

    // MARK: Parsing and hints

    fn parse_number(text: &str) -> Option<f64> {
        text.trim().parse::<f64>().ok()
    }

    pub fn parsed_target(&self) -> Option<f64> {
        Self::parse_number(&self.target).filter(|level| self.asset.accepts_level(*level))
    }

    pub fn parsed_percent(&self) -> Option<f64> {
        Self::parse_number(&self.percent).filter(|value| value.is_finite() && *value > 0.0)
    }

    /// Targets a few percent away from the current price, on the side the alert watches: both
    /// sides for a crossing, which watches neither.
    pub fn offset_options(&self) -> Vec<TargetOffset> {
        // A percentage of zero is nowhere.
        let Some(price) = self.current_price.filter(|price| *price != 0.0) else {
            return Vec::new();
        };
        let steps: [i32; 4] = match self.direction {
            Direction::Crossing => [-5, -1, 1, 5],
            Direction::Below => [-1, -2, -5, -10],
            _ => [1, 2, 5, 10],
        };
        steps
            .into_iter()
            .filter_map(|percent| {
                let level = price + price.abs() * f64::from(percent) / 100.0;
                // Only levels an alert can have.
                self.asset.accepts_level(level).then(|| TargetOffset {
                    percent,
                    target_text: self.unit.plain_price_text(&self.asset, level),
                })
            })
            .collect()
    }

    /// How the typed level sits against the market, and a warning when the alert could not
    /// fire soon.
    pub fn target_hint(&self) -> Option<(String, HintTone)> {
        let level = self.parsed_target()?;
        let price = self
            .current_price
            .filter(|price| *price != 0.0 && self.asset.accepts_level(*price))?;
        let change = (level - price) / price.abs() * 100.0;
        let signed = format!(
            "{}{:.1}%",
            if change >= 0.0 { "+" } else { "−" },
            change.abs()
        );
        if self.direction == Direction::Above && level <= price {
            return Some((
                tr!(
                    "{signed} from now. The price is already above this level; it fires after dropping below and crossing back up.",
                    signed = signed
                ),
                HintTone::Warning,
            ));
        }
        if self.direction == Direction::Below && level >= price {
            return Some((
                tr!(
                    "{signed} from now. The price is already below this level; it fires after rising above and crossing back down.",
                    signed = signed
                ),
                HintTone::Warning,
            ));
        }
        Some((
            tr!("{signed} from the current price", signed = signed),
            HintTone::Neutral,
        ))
    }

    /// What a percentage counts from; zero has none.
    fn percent_base(&self) -> Option<f64> {
        self.reference.filter(|reference| *reference != 0.0)
    }

    /// Said of a series with no update schedule: only a value of the last minutes counts as
    /// current for it, so a figure that comes once a day would never set an alert off.
    pub fn freshness_note(&self) -> Option<String> {
        let source = self.asset.source();
        let unscheduled = source == DataSource::Custom
            && custom::find(&self.asset.instrument.symbol)
                .is_some_and(|market| market.stale_after_secs.is_none());
        unscheduled.then(|| {
            tr_n!(
                maximum_age_secs(source) / 60,
                "This series has no update schedule, so only a value from the last {count} minute can set off an alert. Set “New data expected every” in Settings ▸ Data Sources.",
                "This series has no update schedule, so only a value from the last {count} minutes can set off an alert. Set “New data expected every” in Settings ▸ Data Sources."
            )
        })
    }

    /// The rule being built, or `None` while the sheet is not complete.
    pub fn condition(&self) -> Option<AlertCondition> {
        match self.direction {
            Direction::Crossing => self
                .parsed_target()
                .map(|target| AlertCondition::Crosses { target }),
            Direction::Above => self
                .parsed_target()
                .map(|target| AlertCondition::CrossesAbove { target }),
            Direction::Below => self
                .parsed_target()
                .map(|target| AlertCondition::CrossesBelow { target }),
            Direction::Rises => {
                let (percent, reference) = (self.parsed_percent()?, self.percent_base()?);
                Some(AlertCondition::rises_by(percent, reference))
            }
            Direction::Falls => {
                let (percent, reference) = (self.parsed_percent()?, self.percent_base()?);
                Some(AlertCondition::falls_by(percent, reference))
            }
        }
    }

    pub fn can_save(&self) -> bool {
        self.condition().is_some()
    }

    /// Why the sheet cannot be saved yet.
    pub fn missing(&self) -> &'static str {
        let level_typed = matches!(
            self.direction,
            Direction::Crossing | Direction::Above | Direction::Below
        ) && self
            .target
            .trim()
            .parse::<f64>()
            .is_ok_and(|level| level.is_finite() && !self.asset.accepts_level(level));
        if level_typed {
            labels::alert_level_above_zero()
        } else {
            tr!("Set a level to create the alert.")
        }
    }

    /// Why a percentage alert has no price to count from, `None` when it has one.
    pub fn percentage_blocker(&self) -> Option<&'static str> {
        if self.reference.is_some() {
            None
        } else if self.current_price == Some(0.0) && self.asset.accepts_level(0.0) {
            Some(tr!(
                "A percentage alert has nothing to count from while the value is zero."
            ))
        } else if self.current_price.is_some() {
            Some(tr!("A percentage alert needs a price above zero."))
        } else {
            Some(tr!(
                "A fresh current price is required for percentage alerts."
            ))
        }
    }

    /// "BTC crosses above $70,000.00 · once", shown beside the Save button.
    pub fn summary(&self) -> Option<String> {
        let condition = self.condition()?;
        let ticker = &self.asset.symbol;
        let price = |value: f64| self.format_price(value);
        let what = match &condition {
            AlertCondition::CrossesAbove { target } => tr!(
                "{ticker} crosses above {price}",
                ticker = ticker,
                price = price(*target)
            ),
            AlertCondition::CrossesBelow { target } => tr!(
                "{ticker} crosses below {price}",
                ticker = ticker,
                price = price(*target)
            ),
            AlertCondition::Crosses { target } => tr!(
                "{ticker} crosses {price}",
                ticker = ticker,
                price = price(*target)
            ),
            AlertCondition::RisesBy {
                percent, target, ..
            } => tr!(
                "{ticker} rises {percent}% to {price}",
                ticker = ticker,
                percent = plain(*percent),
                price = price(*target)
            ),
            AlertCondition::FallsBy {
                percent, target, ..
            } => tr!(
                "{ticker} falls {percent}% to {price}",
                ticker = ticker,
                percent = plain(*percent),
                price = price(*target)
            ),
            AlertCondition::Unsupported { .. } => return None,
        };
        // A separator between two short phrases, not a sentence built from pieces.
        Some(format!(
            "{what} · {}",
            if self.frequency == AlertFrequency::Once {
                tr!("once")
            } else {
                tr!("every time")
            }
        ))
    }

    /// The saved form: the existing alert updated in place (id, creation time kept), or a
    /// new one; always active. Webhooks off means none, whatever was picked before.
    pub fn result(&self, now_ms: i64) -> Option<PriceAlert> {
        let condition = self.condition()?;
        let mut alert = self
            .existing
            .clone()
            .unwrap_or_else(|| PriceAlert::new(self.asset.clone(), condition.clone(), now_ms));
        alert.condition = condition;
        alert.unit = self.unit;
        alert.frequency = self.frequency;
        alert.note = self.note.clone();
        alert.webhook_endpoint_ids = if self.sends_to_webhooks {
            self.webhook_ids.clone()
        } else {
            Vec::new()
        };
        let message = self.webhook_message.trim();
        alert.webhook_message = (!message.is_empty()).then(|| self.webhook_message.clone());
        alert.sound_choice = self.sound_enabled.then_some(self.picked_sound);
        alert.state = AlertState::Active;
        Some(alert)
    }

    /// Example values for the webhook message preview: what this alert would send for its
    /// own market.
    pub fn example_context(&self, now_ms: i64) -> AlertMessageContext {
        AlertMessageContext {
            ticker: Some(self.asset.instrument.canonical_symbol()),
            exchange: Some(self.asset.source().display_name().to_owned()),
            interval: Some("1".to_owned()),
            // A converted quote carries float noise (`83356.00999999998`); show what a person
            // would read, as the alert states prices.
            close: self
                .current_price
                .and_then(|price| self.unit.plain_price_text(&self.asset, price).parse().ok()),
            time_ms: Some(now_ms),
            now_ms,
            ..AlertMessageContext::default()
        }
    }
}

/// A plain, locale-independent number: the fields are parsed with `str::parse`.
fn plain(value: f64) -> String {
    format!("{value}")
}

/// The live quote of `asset`'s market in `unit`, or `None` while it is stale, missing, or the
/// rate is unknown.
pub fn converted_price(
    quote: Option<&WatchlistQuote>,
    asset: &AlertAsset,
    unit: PriceUnit,
    rates: &FxRates,
) -> Option<f64> {
    let quote = quote.filter(|quote| quote.freshness == Freshness::Live)?;
    // A spread's value may be zero or less; elsewhere such a number is no price.
    let below_zero = asset.source().takes_values_below_zero();
    let price = quote
        .last
        .filter(|price| price.is_finite() && (*price > 0.0 || below_zero))?;
    Some(price * unit.rate(asset, rates)?)
}

#[cfg(test)]
mod tests;
