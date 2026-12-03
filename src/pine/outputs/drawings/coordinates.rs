//! Where a drawing is: bar indexes and times (`xloc`), `chart.point` coordinates, and
//! `line.get_price` and `*.set_xloc`.

use std::collections::HashMap;

use super::{Arg, CHART_POINT_TYPE, bind_slots, parameters, runtime_error};
use crate::pine::compiler::program::VisualOutput;
use crate::pine::outputs::{MISSING_INDEX, index_is_known, price_is_known};
use crate::pine::runtime::state::RuntimeState;
use crate::pine::runtime::value::{RefKind, RuntimeValue};
use crate::pine::syntax::token::{Diagnostic, SourceRange};
use crate::pine::time::bucket::timeframe_of;
use degenview_market_core::market::bucket::{Calendar, Grid};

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

/// The bars of a run as a time is placed on them: TradingView puts it on the first bar that opens
/// at or after it. Past the data the bars are the market's, counted on its calendar, so a stock's
/// nights, weekends and holidays are none.
struct TimeAxis<'a> {
    /// The open times of the closed bars, oldest first.
    closed: &'a [RuntimeValue],
    /// The index and open time of the newest bar, closed or still forming.
    newest: (i64, i64),
    /// `None` for a bar length that is no timeframe, whose bars follow on from each other.
    calendar: Option<Calendar>,
    bar_seconds: f64,
}

impl TimeAxis<'_> {
    /// When the bar stamped `open` starts to trade.
    fn opens_at(&self, open: i64) -> i64 {
        self.calendar
            .map_or(open, |calendar| calendar.opens_at(open))
    }

    /// Bars from the one stamped `open` to the first that opens at or after `millis`.
    fn bars_to_reach(&self, open: i64, millis: i64) -> i64 {
        match self.calendar {
            Some(calendar) => calendar.bars_to_reach(open, millis),
            None => {
                let step = ((self.bar_seconds * 1000.0).round() as i64).max(1);
                let ahead = millis.saturating_sub(open);
                ahead.div_euclid(step) + i64::from(ahead.rem_euclid(step) > 0)
            }
        }
    }

    /// The bar index `millis` falls on.
    fn index(&self, millis: i64) -> i64 {
        let (newest, open) = self.newest;
        if millis > self.opens_at(open) {
            return newest.saturating_add(self.bars_to_reach(open, millis));
        }
        let earlier = self.closed.partition_point(|bar| {
            bar.int_value()
                .is_some_and(|bar| self.opens_at(bar) < millis)
        });
        if earlier > 0 {
            return earlier as i64;
        }
        // At or before the first bar's open: counted back from it.
        let first = self.closed.first().and_then(RuntimeValue::int_value);
        self.bars_to_reach(first.unwrap_or(open), millis)
    }
}

/// Puts the drawings a script placed by time (`xloc.bar_time`) on the bars of its run. The
/// runtime's state keeps their x as the script wrote it, which is what the getters return; what
/// draws an output reads bar indexes. Done as the output is read, so a time that was ahead of the
/// script when it drew lands on its bar once that bar is there.
///
/// `forming` is the open of a bar that has not closed: no history has it yet.
pub fn place_by_time(
    output: &mut VisualOutput,
    state: &RuntimeState,
    forming: Option<i64>,
    grid: Grid,
    bar_seconds: f64,
) {
    let closed = state.histories.get("time").map_or(&[][..], |times| times);
    let newest = match forming {
        Some(open) => Some((closed.len() as i64, open)),
        None => closed
            .last()
            .and_then(RuntimeValue::int_value)
            .map(|open| (closed.len() as i64 - 1, open)),
    };
    // A run with no bar has nothing to place a time on.
    let Some(newest) = newest else {
        return;
    };
    let axis = TimeAxis {
        closed,
        newest,
        calendar: timeframe_of(bar_seconds).map(|timeframe| Calendar { grid, timeframe }),
        bar_seconds,
    };
    let place = |x: &mut i64| {
        if index_is_known(*x) {
            *x = axis.index(*x);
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
