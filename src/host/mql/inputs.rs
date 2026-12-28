//! Adapters between MQL5 input declarations and the Studio's input schema / the engine's runtime
//! values.

use degenview_mql::indicator::{
    IndicatorMetadata, InputDefault, InputDefinition as MqlInput, InputKind,
};
use degenview_pine::compiler::program::{InputControl, InputDefinition, InputSchema, InputValue};
use degenview_pine::outputs::DISPLAY_ALL;
use degenview_pine::syntax::token::ValueType;

/// The Studio's input schema for an MQL indicator's declared inputs.
pub fn schema(metadata: &IndicatorMetadata) -> InputSchema {
    InputSchema {
        inputs: metadata
            .input_definitions
            .iter()
            .map(input_definition)
            .collect(),
    }
}

fn input_definition(input: &MqlInput) -> InputDefinition {
    let (kind, default_value) = match (&input.kind, &input.default) {
        (InputKind::Bool, InputDefault::Bool(value)) => (ValueType::Bool, InputValue::Bool(*value)),
        (InputKind::Float, InputDefault::Float(value)) => {
            (ValueType::Float, InputValue::Float(*value))
        }
        (InputKind::String, InputDefault::String(value)) => {
            (ValueType::String, InputValue::String(value.clone()))
        }
        (InputKind::Color, InputDefault::Color(value)) => {
            (ValueType::Color, InputValue::Color(*value))
        }
        (InputKind::Datetime, InputDefault::Datetime(value)) => {
            // `input.time` holds milliseconds; MQL's datetime holds seconds.
            (ValueType::Time, InputValue::Int(value.saturating_mul(1000)))
        }
        (_, InputDefault::Int(value)) => (ValueType::Int, InputValue::Int(*value)),
        (_, InputDefault::Float(value)) => (ValueType::Float, InputValue::Float(*value)),
        (_, InputDefault::Bool(value)) => (ValueType::Bool, InputValue::Bool(*value)),
        (_, InputDefault::String(value)) => (ValueType::String, InputValue::String(value.clone())),
        (_, InputDefault::Color(value)) => (ValueType::Color, InputValue::Color(*value)),
        (_, InputDefault::Datetime(value)) => {
            (ValueType::Time, InputValue::Int(value.saturating_mul(1000)))
        }
    };
    let display = match default_value {
        InputValue::Bool(_) | InputValue::Color(_) => 0,
        _ => DISPLAY_ALL,
    };
    InputDefinition {
        id: input.id.clone(),
        kind,
        control: match kind {
            ValueType::Time => InputControl::Standard,
            _ => InputControl::Standard,
        },
        default_value,
        title: input.title.clone(),
        tooltip: None,
        group: input.group.clone(),
        inline: None,
        confirm: false,
        min_value: None,
        max_value: None,
        step: None,
        options: None,
        option_titles: None,
        display,
        active: None,
    }
}

/// One runtime value for an MQL input, from the Studio's stored override or the declared default.
pub fn runtime_value(
    metadata: &IndicatorMetadata,
    values: &std::collections::HashMap<String, InputValue>,
    id: &str,
) -> Option<degenview_mql::Value> {
    let input = metadata
        .input_definitions
        .iter()
        .find(|input| input.id == id)?;
    let value = values
        .get(id)
        .cloned()
        .unwrap_or_else(|| match &input.default {
            InputDefault::Bool(value) => InputValue::Bool(*value),
            InputDefault::Int(value) => InputValue::Int(*value),
            InputDefault::Float(value) => InputValue::Float(*value),
            InputDefault::String(value) => InputValue::String(value.clone()),
            InputDefault::Color(value) => InputValue::Color(*value),
            InputDefault::Datetime(value) => InputValue::Int(value.saturating_mul(1000)),
        });
    Some(match (input.kind, value) {
        (InputKind::Bool, InputValue::Bool(value)) => degenview_mql::Value::Bool(value),
        (InputKind::Float, InputValue::Float(value)) => degenview_mql::Value::Float(value),
        (InputKind::Float, InputValue::Int(value)) => degenview_mql::Value::Float(value as f64),
        (InputKind::String, InputValue::String(value)) => degenview_mql::Value::String(value),
        (InputKind::Color, InputValue::Color(value)) => degenview_mql::Value::Color(value),
        (InputKind::Datetime, InputValue::Int(ms)) => degenview_mql::Value::Datetime(ms / 1000),
        (_, InputValue::Int(value)) => degenview_mql::Value::Int(value),
        (_, InputValue::Float(value)) => degenview_mql::Value::Float(value),
        (_, InputValue::Bool(value)) => degenview_mql::Value::Bool(value),
        (_, InputValue::String(value)) => degenview_mql::Value::String(value),
        (_, InputValue::Color(value)) => degenview_mql::Value::Color(value),
        (_, InputValue::Source(value)) => degenview_mql::Value::String(value),
    })
}

/// All runtime input values for an MQL indicator.
pub fn runtime_values(
    metadata: &IndicatorMetadata,
    values: &std::collections::HashMap<String, InputValue>,
) -> Vec<(String, degenview_mql::Value)> {
    metadata
        .input_definitions
        .iter()
        .filter_map(|input| {
            Some((
                input.id.clone(),
                runtime_value(metadata, values, &input.id)?,
            ))
        })
        .collect()
}

/// Input values for an MQL debugging or profiling session, in the plain form that can cross a
/// thread boundary.
pub fn debug_inputs(
    metadata: &IndicatorMetadata,
    values: &std::collections::HashMap<String, InputValue>,
) -> Vec<(String, degenview_mql::debug::DebugInput)> {
    metadata
        .input_definitions
        .iter()
        .filter_map(|input| {
            let value = runtime_value(metadata, values, &input.id)?;
            let debug = match value {
                degenview_mql::Value::Bool(value) => degenview_mql::debug::DebugInput::Bool(value),
                degenview_mql::Value::Int(value) => degenview_mql::debug::DebugInput::Int(value),
                degenview_mql::Value::Uint(value) => degenview_mql::debug::DebugInput::Uint(value),
                degenview_mql::Value::Float(value) => {
                    degenview_mql::debug::DebugInput::Float(value)
                }
                degenview_mql::Value::String(value) => {
                    degenview_mql::debug::DebugInput::String(value)
                }
                degenview_mql::Value::Color(value) => {
                    degenview_mql::debug::DebugInput::Color(value)
                }
                degenview_mql::Value::Datetime(value) => {
                    degenview_mql::debug::DebugInput::Datetime(value)
                }
                _ => return None,
            };
            Some((input.id.clone(), debug))
        })
        .collect()
}
