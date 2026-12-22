//! Zeros as clients read them. The sum of no numbers is `-0.0` in Rust, which JSON writes with its
//! sign. A client that checks a number survives being read and written again (JavaScript writes
//! minus zero as `0`) refuses the whole answer over it, so an answer carries no minus zero.

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Number, Value};

/// Takes the sign off every minus zero in the structured content, and in the text that repeats it.
pub(super) fn unsign_zeros(result: &mut CallToolResult) {
    let Some(value) = &mut result.structured_content else {
        return;
    };
    if !has_minus_zero(value) {
        return;
    }
    let before = value.to_string();
    unsign(value);
    let after = value.to_string();
    for block in &mut result.content {
        if block.as_text().is_some_and(|text| text.text == before) {
            *block = ContentBlock::text(after.clone());
        }
    }
}

fn is_minus_zero(number: &Number) -> bool {
    number.is_f64()
        && number
            .as_f64()
            .is_some_and(|number| number == 0.0 && number.is_sign_negative())
}

fn has_minus_zero(value: &Value) -> bool {
    match value {
        Value::Number(number) => is_minus_zero(number),
        Value::Array(items) => items.iter().any(has_minus_zero),
        Value::Object(fields) => fields.values().any(has_minus_zero),
        Value::Null | Value::Bool(_) | Value::String(_) => false,
    }
}

fn unsign(value: &mut Value) {
    match value {
        Value::Number(number) if is_minus_zero(number) => *value = Value::from(0.0),
        Value::Array(items) => items.iter_mut().for_each(unsign),
        Value::Object(fields) => fields.values_mut().for_each(unsign),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_minus_zero_loses_its_sign_in_the_value_and_in_the_text() {
        let mut result = CallToolResult::structured(json!({
            "a": -0.0, "b": [{"c": -0.0}, -1.5, 0, "-0.0", null], "d": -0.0
        }));
        unsign_zeros(&mut result);
        let plain = r#"{"a":0.0,"b":[{"c":0.0},-1.5,0,"-0.0",null],"d":0.0}"#;
        let value = result.structured_content.expect("still structured");
        assert_eq!(value.to_string(), plain);
        assert_eq!(result.content[0].as_text().expect("text").text, plain);
    }

    #[test]
    fn text_that_does_not_repeat_the_value_is_left_alone() {
        let mut result = CallToolResult::structured(json!({"a": -0.0}));
        result.content = vec![ContentBlock::text("-0.0 of it")];
        unsign_zeros(&mut result);
        assert_eq!(
            result.content[0].as_text().expect("text").text,
            "-0.0 of it"
        );
    }
}
