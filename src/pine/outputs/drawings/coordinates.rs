//! Where a drawing is: bar indexes and times (`xloc`), `chart.point` coordinates, and
//! `line.get_price` and `*.set_xloc`.

use std::collections::HashMap;

use super::{Arg, CHART_POINT_TYPE, bind_slots, parameters, runtime_error};
use crate::pine::compiler::program::VisualOutput;
use crate::pine::outputs::{MISSING_INDEX, index_is_known, price_is_known};
use crate::pine::runtime::state::RuntimeState;
use crate::pine::runtime::value::{RefKind, RuntimeValue};
use crate::pine::syntax::token::{Diagnostic, SourceRange};

pub(super) fn is_time_anchored(bound: &HashMap<String, RuntimeValue>) -> bool {
    bound.get("xloc").and_then(RuntimeValue::text_value) == Some("xloc.bar_time")
}

/// An argument as a drawing's x, a bar index or a time as the drawing's `xloc` says. `na` is a
/// missing x, and a fraction is rounded down: TradingView lets one through from a constant
/// division (`bar_index - 5 / 2` is 3 bars back, measured).
pub(super) fn x_value(value: &RuntimeValue) -> i64 {
    value
        .int_value()
        .or_else(|| {
            let number = value.number().filter(|number| number.is_finite())?;
            Some(number.floor() as i64)
        })
        .unwrap_or(MISSING_INDEX)
}

/// An argument as a drawing's price. `na` is a missing price.
pub(super) fn y_value(value: &RuntimeValue) -> f64 {
    value.number().unwrap_or(f64::NAN)
}

/// The newest bar of a run, closed or still forming.
#[derive(Clone, Copy)]
struct Newest {
    index: i64,
    open: i64,
    /// The first millisecond after it, as `time_close` reads.
    end: i64,
}

/// The bar index `millis` falls on, given the open times of the closed bars, oldest first, and the
/// newest bar. A time before the first bar or after the newest one ends is counted on from there in
/// bar lengths.
fn index_for_time(
    millis: i64,
    closed: &[RuntimeValue],
    newest: Option<Newest>,
    bar_seconds: f64,
) -> i64 {
    let step = (bar_seconds * 1000.0).round() as i64;
    if let Some(newest) = newest
        && millis >= newest.open
    {
        if millis < newest.end || step <= 0 {
            return newest.index;
        }
        return newest.index + 1 + (millis - newest.end) / step;
    }
    let started =
        closed.partition_point(|time| time.int_value().is_some_and(|time| time <= millis));
    if started > 0 {
        return started as i64 - 1;
    }
    let first = closed
        .first()
        .and_then(RuntimeValue::int_value)
        .or_else(|| newest.map(|newest| newest.open));
    match first {
        Some(first) if step > 0 => -(((first - millis) as f64 / step as f64).ceil() as i64),
        _ => 0,
    }
}

/// Puts the drawings a script placed by time (`xloc.bar_time`) on the bars of its run. The
/// runtime's state keeps their x as the script wrote it, which is what the getters return; what
/// draws an output reads bar indexes. Done as the output is read, so a time that was ahead of the
/// script when it drew lands on its bar once that bar is there.
///
/// `forming` is the open and end of a bar that has not closed: no history has it yet.
pub fn place_by_time(
    output: &mut VisualOutput,
    state: &RuntimeState,
    forming: Option<(i64, i64)>,
    bar_seconds: f64,
) {
    let times = state.histories.get("time").map_or(&[][..], |times| times);
    let last = |name: &str| state.histories.get(name)?.last()?.int_value();
    let closed = times.len() as i64;
    let newest = match forming {
        Some((open, end)) => Some(Newest {
            index: closed,
            open,
            end,
        }),
        None => last("time")
            .zip(last("time_close"))
            .map(|(open, end)| Newest {
                index: closed - 1,
                open,
                end,
            }),
    };
    let place = |x: &mut i64| {
        if index_is_known(*x) {
            *x = index_for_time(*x, times, newest, bar_seconds);
        }
    };
    for line in output.lines.iter_mut().filter(|line| line.time_anchored) {
        place(&mut line.x1);
        place(&mut line.x2);
    }
    for label in output.labels.iter_mut().filter(|label| label.time_anchored) {
        place(&mut label.x);
    }
    for boxed in output.boxes.iter_mut().filter(|boxed| boxed.time_anchored) {
        place(&mut boxed.left);
        place(&mut boxed.right);
    }
    for polyline in output
        .polylines
        .iter_mut()
        .filter(|line| line.time_anchored)
    {
        for point in &mut polyline.points {
            place(&mut point.index);
        }
    }
}

/// Whether `value` is a `chart.point` object.
pub(super) fn is_chart_point(value: &RuntimeValue, state: &RuntimeState) -> bool {
    matches!(value, RuntimeValue::Ref(RefKind::Object, id)
        if state.instances.get(id).is_some_and(|object| object.type_name == CHART_POINT_TYPE))
}

/// The x and price of a `chart.point` for a drawing placed as `anchored_to_time` says: its `time`
/// when the drawing is placed by time, else its `index`. Neither stands in for the other.
pub(super) fn point_coordinates(
    value: &RuntimeValue,
    anchored_to_time: bool,
    state: &RuntimeState,
) -> Option<(i64, f64)> {
    let RuntimeValue::Ref(RefKind::Object, id) = value else {
        return None;
    };
    let object = state.instances.get(id)?;
    if object.type_name != CHART_POINT_TYPE {
        return None;
    }
    let field = |name: &str| object.fields.get(name).unwrap_or(&RuntimeValue::Na);
    let x = if anchored_to_time { "time" } else { "index" };
    Some((x_value(field(x)), y_value(field("price"))))
}

pub(super) fn known_index(index: i64) -> RuntimeValue {
    if index_is_known(index) {
        RuntimeValue::Int(index)
    } else {
        RuntimeValue::Na
    }
}

pub(super) fn known_price(price: f64) -> RuntimeValue {
    if price_is_known(price) {
        RuntimeValue::Float(price)
    } else {
        RuntimeValue::Na
    }
}

/// `line.get_price(id, x)`: the price of the line, extended both ways, at bar index `x`. `na` for a
/// vertical line, which has no price along it. Only a line placed by bar index has one: the
/// reference makes it an error for a line placed by time.
pub(super) fn line_price(
    args: &[Arg],
    state: &RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let [target, x] = bind_slots(args, parameters("line.get_price"));
    let RuntimeValue::Ref(RefKind::Line, id) = target else {
        return Ok(RuntimeValue::Na);
    };
    let Some(line) = state.lines.get(&id) else {
        return Ok(RuntimeValue::Na);
    };
    if line.time_anchored {
        return Err(runtime_error(
            "PINE4038",
            "line.get_price can only be called for a line created with xloc.bar_index.".to_owned(),
            range,
        ));
    }
    let Some(x) = x.number() else {
        return Ok(RuntimeValue::Na);
    };
    if !line.is_complete() || line.x1 == line.x2 {
        return Ok(RuntimeValue::Na);
    }
    let slope = (line.y2 - line.y1) / (line.x2 - line.x1) as f64;
    Ok(RuntimeValue::Float(line.y1 + slope * (x - line.x1 as f64)))
}

/// `line.set_xloc(id, x1, x2, xloc)`, `box.set_xloc(id, left, right, xloc)` and
/// `label.set_xloc(id, x, xloc)`: new x coordinates, bar indexes or times as `xloc` says, which is
/// also how the drawing is placed from then on.
pub(super) fn set_xloc(
    name: &str,
    args: &[Arg],
    state: &mut RuntimeState,
) -> Result<RuntimeValue, Diagnostic> {
    let parameters = parameters(name);
    let slots: [RuntimeValue; 4] = bind_slots(args, parameters);
    let xloc = slots[parameters.len().saturating_sub(1)].clone();
    let [target, first, second, _] = slots;
    let timed = xloc.text_value() == Some("xloc.bar_time");
    match target {
        RuntimeValue::Ref(RefKind::Line, id) => {
            if let Some(line) = state.lines.get_mut(&id) {
                (line.x1, line.x2) = (x_value(&first), x_value(&second));
                line.time_anchored = timed;
            }
        }
        RuntimeValue::Ref(RefKind::Box, id) => {
            if let Some(boxed) = state.boxes.get_mut(&id) {
                (boxed.left, boxed.right) = (x_value(&first), x_value(&second));
                boxed.time_anchored = timed;
            }
        }
        RuntimeValue::Ref(RefKind::Label, id) => {
            if let Some(label) = state.labels.get_mut(&id) {
                label.x = x_value(&first);
                label.time_anchored = timed;
            }
        }
        _ => {}
    }
    Ok(RuntimeValue::Void)
}
