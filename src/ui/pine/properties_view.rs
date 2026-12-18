//! The Properties page of a strategy's settings: what its backtest runs with besides its inputs,
//! as TradingView's Properties tab has it. Each row shows what the script's `strategy()` declares
//! until the person changes it, and a change can be put back to the script's own value. The rows
//! are the Inputs page's cards and number fields, so both pages read and type alike.

use crate::host::pine::chart::magnifier::{self, Unavailable};
use crate::i18n::{tr, tr_c};
use crate::model::pine::strategy_properties::StrategyProperties;
use crate::pine_studio::inputs;
use crate::ui::icons::{self, Icon};
use crate::ui::settings::card;
use crate::ui::{kit, theme};
use degenview_market_core::Timeframe;
use degenview_pine::compiler::program::{InputControl, InputDefinition, InputValue};
use degenview_pine::strategy::{CommissionType, QuantityType, StrategySettings};
use degenview_pine::syntax::token::ValueType;
use eframe::egui::{self, Ui};

const RESET_BUTTON: f32 = 20.0;
/// The fewest entries a strategy holds in one direction: the engine never allows fewer than one.
const MIN_PYRAMIDING: f64 = 1.0;
/// The most a strategy may pyramid, or slip, as a background backtest allows.
const MAX_PYRAMIDING: f64 = 100.0;
const MAX_SLIPPAGE: f64 = 10_000.0;

/// The bar magnifier's choices on the chart: the shorter timeframes that refine its bars, longest
/// first, or why it has none.
pub type MagnifierChoices = Result<Vec<Timeframe>, Unavailable>;

/// How many properties `properties` sets apart from the script.
pub fn changed(properties: &StrategyProperties) -> usize {
    let overrides = &properties.overrides;
    [
        overrides.initial_capital.is_some(),
        overrides.quantity.is_some(),
        overrides.pyramiding.is_some(),
        overrides.commission_percent.is_some(),
        overrides.slippage_ticks.is_some(),
        overrides.process_orders_on_close.is_some(),
        properties.magnifier.enabled,
    ]
    .into_iter()
    .filter(|set| *set)
    .count()
}

/// What a row asked for.
enum Edit<T> {
    Set(T),
    /// Back to the script's own value.
    Reset,
}

/// The page: one card per property. Returns the properties as edited, when a row changed.
/// `scope` is the page's own: of its chart, its script and whether it is docked, so what is typed
/// in one page is not shown in another.
pub fn show(
    ui: &mut Ui,
    scope: egui::Id,
    declared: &StrategySettings,
    choices: &MagnifierChoices,
    properties: &StrategyProperties,
    compact: bool,
) -> Option<StrategyProperties> {
    let mut next = properties.clone();
    ui.spacing_mut().item_spacing.y = if compact { 4.0 } else { 12.0 };
    let set = &properties.overrides;

    let capital = set.initial_capital.unwrap_or(declared.initial_capital);
    let reset = reset_tip(&number(declared.initial_capital));
    match row(
        ui,
        (compact, card::CONTROL_RESERVE),
        (Icon::Banknote, tr!("Initial capital")),
        Some(tr!("The money the strategy starts with.")),
        set.initial_capital.is_some().then_some(reset.as_str()),
        |ui| float(ui, "strategy.initial_capital", capital, Some(0.01), None),
    ) {
        Some(Edit::Set(value)) => {
            next.overrides.initial_capital = differs(value, declared.initial_capital);
        }
        Some(Edit::Reset) => next.overrides.initial_capital = None,
        None => {}
    }

    let declared_size = (declared.quantity_type, declared.quantity_value);
    let (unit, size) = set.quantity.unwrap_or(declared_size);
    let reset = reset_tip(&order_size_text(declared_size));
    match row(
        ui,
        (compact, ORDER_SIZE_RESERVE),
        (Icon::Hash, tr!("Order size")),
        Some(tr!(
            "How large each order is, unless the script says otherwise for an order."
        )),
        set.quantity.is_some().then_some(reset.as_str()),
        |ui| order_size(ui, unit, size),
    ) {
        Some(Edit::Set(value)) => {
            next.overrides.quantity = (value != declared_size).then_some(value);
        }
        Some(Edit::Reset) => next.overrides.quantity = None,
        None => {}
    }

    // The engine holds at least one entry whatever the script says.
    let declared_pyramiding = declared.pyramiding.max(1);
    let pyramiding = set.pyramiding.unwrap_or(declared_pyramiding);
    let reset = reset_tip(&declared_pyramiding.to_string());
    match row(
        ui,
        (compact, card::CONTROL_RESERVE),
        (Icon::Layers, tr!("Pyramiding")),
        Some(tr!(
            "The most entries the strategy may hold in one direction at once, 1 or more."
        )),
        set.pyramiding.is_some().then_some(reset.as_str()),
        |ui| {
            whole(
                ui,
                "strategy.pyramiding",
                pyramiding,
                MIN_PYRAMIDING,
                MAX_PYRAMIDING,
            )
        },
    ) {
        Some(Edit::Set(value)) => {
            next.overrides.pyramiding = (value != declared_pyramiding).then_some(value);
        }
        Some(Edit::Reset) => next.overrides.pyramiding = None,
        None => {}
    }

    let declared_percent =
        (declared.commission_type == CommissionType::Percent).then_some(declared.commission_value);
    // `None` while the script charges by the order or the contract and nothing replaces it: the
    // field is empty then, not a 0% the script does not charge.
    let commission = set.commission_percent.or(declared_percent);
    let reset = reset_tip(&commission_text(declared));
    let commission_hint = match declared.commission_type {
        CommissionType::Percent => tr!("A percentage of each order's value.").to_owned(),
        // The script charges by the order or the contract: a percentage here replaces that.
        _ => tr!(
            "A percentage of each order's value. The script charges {amount} instead.",
            amount = commission_text(declared)
        ),
    };
    match row(
        ui,
        (compact, card::CONTROL_RESERVE),
        (Icon::Percent, tr!("Commission")),
        Some(&commission_hint),
        set.commission_percent.is_some().then_some(reset.as_str()),
        |ui| match commission {
            Some(commission) => float(
                ui,
                "strategy.commission",
                commission,
                Some(0.0),
                Some(100.0),
            ),
            None => empty_percent(
                ui,
                scope.with("strategy.commission"),
                &commission_text(declared),
            ),
        },
    ) {
        Some(Edit::Set(value)) => {
            next.overrides.commission_percent = match declared_percent {
                Some(percent) => differs(value, percent),
                None => Some(value),
            };
        }
        Some(Edit::Reset) => next.overrides.commission_percent = None,
        None => {}
    }

    // Slippage, in ticks: what every market and stop fill costs the strategy, so a backtest
    // without it looks better than trading would.
    let slippage = set.slippage_ticks.unwrap_or(declared.slippage);
    let reset = reset_tip(&declared.slippage.to_string());
    match row(
        ui,
        (compact, card::CONTROL_RESERVE),
        (Icon::Gauge, tr!("Slippage")),
        Some(tr!(
            "Ticks each market and stop order fills against the strategy."
        )),
        set.slippage_ticks.is_some().then_some(reset.as_str()),
        |ui| whole(ui, "strategy.slippage", slippage, 0.0, MAX_SLIPPAGE),
    ) {
        Some(Edit::Set(value)) => {
            next.overrides.slippage_ticks = (value != declared.slippage).then_some(value);
        }
        Some(Edit::Reset) => next.overrides.slippage_ticks = None,
        None => {}
    }

    let on_close = set
        .process_orders_on_close
        .unwrap_or(declared.process_orders_on_close);
    let reset = reset_tip(&switch_text(declared.process_orders_on_close));
    match row(
        ui,
        (compact, card::CONTROL_RESERVE),
        (Icon::Clock, tr!("Fill orders on bar close")),
        Some(tr!(
            "Orders fill at the close of the bar that placed them, not at the next bar's open."
        )),
        set.process_orders_on_close
            .is_some()
            .then_some(reset.as_str()),
        |ui| {
            let mut on = on_close;
            card::switch(ui, &mut on).then_some(on)
        },
    ) {
        Some(Edit::Set(value)) => {
            next.overrides.process_orders_on_close =
                (value != declared.process_orders_on_close).then_some(value);
        }
        Some(Edit::Reset) => next.overrides.process_orders_on_close = None,
        None => {}
    }

    if let Some(magnifier) = magnifier_row(ui, compact, choices, properties) {
        next.magnifier = magnifier;
    }
    (next != *properties).then_some(next)
}

/// `value`, unless it is the script's own: then nothing is set.
fn differs(value: f64, declared: f64) -> Option<f64> {
    (value != declared).then_some(value)
}

/// One property as a card: `control` at the right, and left of it, while the property is changed,
/// a button that puts the script's value back (`reset` says which).
/// A property's card. `reserve` is the room kept beside the text for the control, so a wide one
/// never runs over the description.
fn row<T>(
    ui: &mut Ui,
    (compact, reserve): (bool, f32),
    (icon, title): (Icon, &str),
    hint: Option<&str>,
    reset: Option<&str>,
    control: impl FnOnce(&mut Ui) -> Option<T>,
) -> Option<Edit<T>> {
    let body = |ui: &mut Ui| {
        let edit = control(ui).map(Edit::Set);
        let Some(tip) = reset else {
            return edit;
        };
        ui.add_space(2.0);
        let pressed =
            icons::button(ui, Icon::Undo, RESET_BUTTON, theme::text_secondary(), tip).clicked();
        if pressed { Some(Edit::Reset) } else { edit }
    };
    if compact {
        card::compact(ui, title, hint, body)
    } else {
        card::card_reserving(ui, icon, title, hint, reserve, body)
    }
}

/// "Back to the script's value, 1000".
fn reset_tip(declared: &str) -> String {
    tr!("Back to the script's value, {value}", value = declared)
}

/// A number as the fields write it: no trailing zeros.
fn number(value: f64) -> String {
    format!("{value}")
}

/// What an order size reads as: "10% of equity", "1000 in cash", "2 contracts".
fn order_size_text((unit, value): (QuantityType, f64)) -> String {
    let value = number(value);
    match unit {
        QuantityType::PercentOfEquity => tr!("{value}% of equity", value = value),
        QuantityType::Cash => tr!("{value} in cash", value = value),
        QuantityType::Fixed => tr!("{value} contracts", value = value),
    }
}

/// What the script charges: "0.1%", "2 per order", "0.5 per contract".
fn commission_text(declared: &StrategySettings) -> String {
    let value = number(declared.commission_value);
    match declared.commission_type {
        CommissionType::Percent => format!("{value}%"),
        CommissionType::CashPerOrder => tr!("{value} per order", value = value),
        CommissionType::CashPerContract => tr!("{value} per contract", value = value),
    }
}

/// A number field as the Inputs page draws one, kept within `min`..`max`.
fn float(ui: &mut Ui, id: &str, value: f64, min: Option<f64>, max: Option<f64>) -> Option<f64> {
    let input = InputDefinition {
        min_value: min,
        max_value: max,
        ..definition(id, ValueType::Float, InputValue::Float(value))
    };
    match inputs::control(ui, &input, id, &InputValue::Float(value)) {
        Some(InputValue::Float(next)) if next.is_finite() => Some(next),
        _ => None,
    }
}

/// "On" or "Off", as a switch reads.
fn switch_text(on: bool) -> String {
    if on { tr!("On") } else { tr!("Off") }.to_owned()
}

/// An empty percentage field that says, greyed, what stands in its place (`instead`): typing a
/// percentage from 0 to 100 sets one. What is typed is kept under `id` until then.
fn empty_percent(ui: &mut Ui, id: egui::Id, instead: &str) -> Option<f64> {
    let mut text = ui
        .data_mut(|data| data.get_temp::<String>(id))
        .unwrap_or_default();
    let response = ui.add(
        kit::TextEdit::singleline(&mut text)
            .desired_width(EMPTY_FIELD_WIDTH)
            .hint_text(instead.to_owned()),
    );
    // Esc gives up what was typed, as in the other fields.
    if kit::focus::left_by_escape(&response) {
        ui.data_mut(|data| data.remove::<String>(id));
        return None;
    }
    let parsed = text
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && (0.0..=100.0).contains(value));
    let done = response.lost_focus() || ui.input(|input| input.key_pressed(egui::Key::Enter));
    if done && let Some(value) = parsed {
        ui.data_mut(|data| data.remove::<String>(id));
        return Some(value);
    }
    ui.data_mut(|data| data.insert_temp(id, text));
    None
}

const EMPTY_FIELD_WIDTH: f32 = 120.0;

/// A whole number field from `min` to `max`.
fn whole(ui: &mut Ui, id: &str, value: usize, min: f64, max: f64) -> Option<usize> {
    let current = InputValue::Int(value as i64);
    let input = InputDefinition {
        min_value: Some(min),
        max_value: Some(max),
        ..definition(id, ValueType::Int, current.clone())
    };
    match inputs::control(ui, &input, id, &current) {
        Some(InputValue::Int(next)) => usize::try_from(next).ok(),
        _ => None,
    }
}

/// An input of the page, as the Inputs page's controls take one.
fn definition(id: &str, kind: ValueType, default_value: InputValue) -> InputDefinition {
    InputDefinition {
        id: id.to_owned(),
        kind,
        control: InputControl::Standard,
        default_value,
        title: None,
        tooltip: None,
        group: None,
        inline: None,
        confirm: false,
        min_value: None,
        max_value: None,
        step: None,
        options: None,
        option_titles: None,
        display: 0,
        active: None,
    }
}

/// The units an order size is counted in, as the picker lists them.
const UNITS: [QuantityType; 3] = [
    QuantityType::PercentOfEquity,
    QuantityType::Cash,
    QuantityType::Fixed,
];

fn unit_key(unit: QuantityType) -> &'static str {
    match unit {
        QuantityType::PercentOfEquity => "percent_of_equity",
        QuantityType::Cash => "cash",
        QuantityType::Fixed => "contracts",
    }
}

fn unit_title(unit: QuantityType) -> &'static str {
    match unit {
        QuantityType::PercentOfEquity => tr!("% of equity"),
        QuantityType::Cash => tr_c!("order size", "Cash"),
        QuantityType::Fixed => tr!("Contracts"),
    }
}

/// The amount and, at its right, what it counts. A new unit keeps the amount.
/// The room the order size takes beside its card's text: the amount with its stepper, the unit
/// picker and the reset arrow.
const ORDER_SIZE_RESERVE: f32 = 300.0;

fn order_size(ui: &mut Ui, unit: QuantityType, size: f64) -> Option<(QuantityType, f64)> {
    let current = InputValue::String(unit_key(unit).to_owned());
    let picker = InputDefinition {
        options: Some(
            UNITS
                .iter()
                .map(|unit| InputValue::String(unit_key(*unit).to_owned()))
                .collect(),
        ),
        option_titles: Some(
            UNITS
                .iter()
                .map(|unit| unit_title(*unit).to_owned())
                .collect(),
        ),
        ..definition("strategy.order_unit", ValueType::String, current.clone())
    };
    let picked = match inputs::control(ui, &picker, tr!("Order size"), &current) {
        Some(InputValue::String(key)) => UNITS.into_iter().find(|unit| unit_key(*unit) == key),
        _ => None,
    };
    let amount = float(ui, "strategy.order_size", size, Some(1e-9), None);
    match (picked, amount) {
        (Some(unit), _) => Some((unit, size)),
        (None, Some(amount)) => Some((unit, amount)),
        (None, None) => None,
    }
}

/// Why the chart offers no magnifier, in a line.
fn unavailable_text(why: Unavailable) -> &'static str {
    match why {
        Unavailable::PriceBased => {
            tr!("Not on a chart whose bars are built from price, such as Renko.")
        }
        Unavailable::NoShorterTimeframe => {
            tr!("No shorter timeframe divides this chart's bars evenly.")
        }
        Unavailable::Source => tr!("This market has no candles at a shorter timeframe."),
    }
}

/// The bar magnifier: a switch, and while it is on the timeframe whose candles it follows. Without
/// a timeframe that can refine the chart it is off and says why.
fn magnifier_row(
    ui: &mut Ui,
    compact: bool,
    choices: &MagnifierChoices,
    properties: &StrategyProperties,
) -> Option<crate::model::pine::strategy_properties::BarMagnifier> {
    let mut magnifier = properties.magnifier;
    let mismatch = magnifier.timeframe.filter(|chosen| {
        magnifier.enabled
            && choices
                .as_ref()
                .is_ok_and(|choices| !choices.contains(chosen))
    });
    let hint = match (choices, mismatch) {
        (Ok(_), Some(chosen)) => tr!(
            "{timeframe} does not divide this chart's bars: the strategy runs without the magnifier.",
            timeframe = chosen.label()
        ),
        (Ok(_), None) => {
            tr!("Fills orders inside each bar along the shorter candles it is made of.").to_owned()
        }
        (Err(why), _) => unavailable_text(*why).to_owned(),
    };
    let available = choices.as_ref().ok().filter(|choices| !choices.is_empty());
    let control = |ui: &mut Ui| {
        let mut changed = false;
        ui.add_enabled_ui(available.is_some(), |ui| {
            let mut on = magnifier.enabled && available.is_some();
            if card::switch(ui, &mut on) {
                magnifier.enabled = on;
                changed = true;
            }
            let Some(choices) = available.filter(|_| magnifier.enabled) else {
                return;
            };
            // A timeframe chosen that does not refine this chart shows as itself, never as
            // another: the run goes without the magnifier until one that does is picked.
            let mut listed = choices.clone();
            if let Some(chosen) = magnifier.timeframe
                && !listed.contains(&chosen)
            {
                listed.push(chosen);
            }
            let current = magnifier
                .timeframe
                .or_else(|| magnifier::resolve(&magnifier, choices));
            let labels: Vec<String> = listed.iter().map(|choice| choice.label()).collect();
            let selected = current
                .and_then(|current| listed.iter().position(|choice| *choice == current))
                .unwrap_or(0);
            ui.add_space(4.0);
            if let Some(index) = kit::menu_picker_fitted(ui, 56.0, &labels, selected, true)
                && index != selected
            {
                magnifier.timeframe = Some(listed[index]);
                changed = true;
            }
        });
        changed.then_some(())
    };
    let edited = if compact {
        card::compact(ui, tr!("Bar magnifier"), Some(&hint), control)
    } else {
        card::card_reserving(
            ui,
            Icon::Magnifier,
            tr!("Bar magnifier"),
            Some(&hint),
            card::CONTROL_RESERVE + 40.0,
            control,
        )
    };
    edited.map(|()| magnifier)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pine::strategy_properties::{BarMagnifier, SettingOverrides};

    /// The order size's card keeps `ORDER_SIZE_RESERVE` beside its text: the amount, the unit picker
    /// and the reset arrow fit in it in every language and unit, so they never run over the words.
    #[test]
    fn the_order_size_fits_the_room_its_card_keeps() {
        use crate::i18n::{Locale, with_locale};
        let mut too_wide = Vec::new();
        for locale in Locale::all().filter(|locale| locale.is_natural()) {
            with_locale(locale, || {
                for unit in UNITS {
                    let ctx = egui::Context::default();
                    let mut width = 0.0;
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(900.0, 200.0),
                        )),
                        ..Default::default()
                    };
                    let mut output = ctx.run_ui(raw, |ui| {
                        let layout = egui::Layout::right_to_left(egui::Align::Center);
                        width = ui
                            .with_layout(layout, |ui| {
                                ui.add_space(2.0);
                                icons::button(
                                    ui,
                                    Icon::Undo,
                                    RESET_BUTTON,
                                    theme::text_secondary(),
                                    "",
                                );
                                order_size(ui, unit, 1_000_000.0);
                            })
                            .response
                            .rect
                            .width();
                    });
                    output.textures_delta.clear();
                    if width > ORDER_SIZE_RESERVE {
                        too_wide.push(format!("{locale:?} {unit:?}: {width}"));
                    }
                }
            });
        }
        assert!(
            too_wide.is_empty(),
            "wider than the {ORDER_SIZE_RESERVE} kept: {too_wide:?}"
        );
    }

    #[test]
    fn the_tab_counts_the_properties_changed() {
        assert_eq!(changed(&StrategyProperties::default()), 0);
        let properties = StrategyProperties {
            overrides: SettingOverrides {
                initial_capital: Some(10.0),
                slippage_ticks: Some(0),
                ..SettingOverrides::default()
            },
            magnifier: BarMagnifier {
                enabled: true,
                timeframe: None,
            },
        };
        assert_eq!(changed(&properties), 3);
    }

    #[test]
    fn a_value_equal_to_the_scripts_sets_nothing() {
        assert_eq!(differs(1000.0, 1000.0), None);
        assert_eq!(differs(500.0, 1000.0), Some(500.0));
    }

    #[test]
    fn an_order_size_and_a_commission_read_in_their_units() {
        assert_eq!(
            order_size_text((QuantityType::PercentOfEquity, 10.0)),
            "10% of equity"
        );
        assert_eq!(order_size_text((QuantityType::Fixed, 2.0)), "2 contracts");
        let declared = StrategySettings {
            commission_type: CommissionType::CashPerOrder,
            commission_value: 2.5,
            ..StrategySettings::default()
        };
        assert_eq!(commission_text(&declared), "2.5 per order");
    }
}
