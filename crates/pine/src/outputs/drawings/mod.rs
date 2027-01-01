//! Drawing objects — `line.*`, `label.*`, `box.*`, `table.*`, `linefill.*`, `polyline.*` and
//! `chart.point.*` — ported from `PineRuntimeSession+Drawings.swift` + `+Polylines.swift`.
#![allow(clippy::too_many_arguments)] // faithful ports of Swift functions with many labelled params
//!
//! The objects live in `RuntimeState` keyed by a reference handle (`next_reference`), so a realtime
//! rollback restores them with the variables that hold the handles. A drawing made with an `na`
//! coordinate stores `MISSING_INDEX` / NaN and is hidden until a later `set_*` gives it a real one.
//!
//! The session evaluates the call's arguments in source order (one `Arg` each) and calls
//! [`call`], which does its own binding — overloads between coordinates and `chart.point`s are
//! resolved from the first positional argument's type, exactly as Pine does. The per-script drawing
//! caps come from `DrawingLimits`.
//!
//! A drawing keeps its x as the script wrote it: a bar index, or with `xloc.bar_time` a time. The
//! times become bar indexes only as the run's output is read ([`place_by_time`]), never while the
//! script runs: a drawing takes a `chart.point`'s `time` or `index` as its `xloc` says, and `na` for
//! the one the point lacks.

use std::collections::HashMap;

use crate::compiler::program::DeclarationMetadata;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::state::RuntimeState;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

mod coordinates;
mod create;
mod mutate;
mod names;
mod parameters;
mod table;

pub use coordinates::place_by_time;
use coordinates::{is_chart_point, line_price, set_xloc};
use create::{
    chart_point, copy_chart_point, copy_drawing, delete_polyline, new_box, new_label, new_line,
    new_linefill, new_polyline,
};
use mutate::mutate_drawing;
pub use parameters::{parameters, point_parameters};
use table::{
    clear_table_cells, delete_table_call, merge_table_cells, new_table, set_table_cell,
    set_table_position,
};

/// `color.blue`, the default drawing color.
pub const DEFAULT_COLOR: u32 = 0x2196_f3ff;
const OPAQUE_BLACK: u32 = 0x0000_00ff;
/// How many of each kind a script keeps when its declaration does not say.
const DEFAULT_DRAWING_LIMIT: usize = 50;
pub(crate) const CHART_POINT_TYPE: &str = "chart.point";

/// One evaluated argument, in source order (positional and named interleaved).
pub struct Arg {
    pub name: Option<String>,
    pub value: RuntimeValue,
}

/// How many lines, labels, boxes and polylines the script keeps; past that the oldest go.
#[derive(Clone, Copy, Debug)]
pub struct DrawingLimits {
    max_lines: usize,
    max_labels: usize,
    max_boxes: usize,
    max_polylines: usize,
}

impl DrawingLimits {
    pub fn declared(declaration: &DeclarationMetadata) -> Self {
        let limit = |parameter: &str, count: Option<i64>| {
            count
                .and_then(|count| count_in_range(parameter, count))
                .map_or(DEFAULT_DRAWING_LIMIT, |(count, _)| count as usize)
        };
        Self {
            max_lines: limit("max_lines_count", declaration.max_lines_count),
            max_labels: limit("max_labels_count", declaration.max_labels_count),
            max_boxes: limit("max_boxes_count", declaration.max_boxes_count),
            max_polylines: limit("max_polylines_count", declaration.max_polylines_count),
        }
    }
}

/// The count a script gets when its declaration gives `count` for `parameter`, and the most it may
/// ask for: TradingView documents 1 to 500, for polylines 1 to 100. None for any other parameter.
///
/// A number outside the range gives its nearest end, with a warning from the compiler. Third
/// parties report that TradingView refuses such a script (CE10178, for lines, labels and boxes);
/// that is not measured, so it is no error here.
pub(crate) fn count_in_range(parameter: &str, count: i64) -> Option<(i64, i64)> {
    let most = match parameter {
        "max_lines_count" | "max_labels_count" | "max_boxes_count" => 500,
        "max_polylines_count" => 100,
        _ => return None,
    };
    Some((count.clamp(1, most), most))
}

/// An enumeration of Pine builtin constants sharing a namespace (`size.tiny`, `line.style_solid`).
pub trait FromName: Copy {
    fn from_name(name: &str) -> Option<Self>;
}

/// `absent` when the script passed nothing, `unknown` for a name this enum does not list.
pub fn parse<T: FromName>(name: Option<&str>, absent: T, unknown: T) -> T {
    match name {
        Some(name) => T::from_name(name).unwrap_or(unknown),
        None => absent,
    }
}

/// Every `line.*` function this module handles, without the prefix.
pub const LINE_MEMBERS: &[&str] = &[
    "new",
    "delete",
    "copy",
    "set_x1",
    "set_y1",
    "set_x2",
    "set_y2",
    "set_xy1",
    "set_xy2",
    "set_first_point",
    "set_second_point",
    "set_xloc",
    "set_color",
    "set_width",
    "set_style",
    "set_extend",
    "get_x1",
    "get_y1",
    "get_x2",
    "get_y2",
    "get_price",
];

/// Every `label.*` function, without the prefix.
pub const LABEL_MEMBERS: &[&str] = &[
    "new",
    "delete",
    "copy",
    "set_x",
    "set_y",
    "set_xy",
    "set_point",
    "set_xloc",
    "set_yloc",
    "set_text",
    "set_color",
    "set_textcolor",
    "set_style",
    "set_size",
    "set_tooltip",
    "set_textalign",
    "set_text_font_family",
    "set_text_formatting",
    "get_x",
    "get_y",
    "get_text",
];

/// Every `box.*` function, without the prefix.
pub const BOX_MEMBERS: &[&str] = &[
    "new",
    "delete",
    "copy",
    "set_left",
    "set_right",
    "set_top",
    "set_bottom",
    "set_lefttop",
    "set_rightbottom",
    "set_top_left_point",
    "set_bottom_right_point",
    "set_xloc",
    "set_bgcolor",
    "set_border_color",
    "set_border_width",
    "set_border_style",
    "set_extend",
    "set_text",
    "set_text_color",
    "set_text_size",
    "set_text_halign",
    "set_text_valign",
    "set_text_wrap",
    "set_text_font_family",
    "set_text_formatting",
    "get_left",
    "get_right",
    "get_top",
    "get_bottom",
];

/// Every `linefill.*` function, without the prefix.
pub const LINEFILL_MEMBERS: &[&str] = &["new", "delete", "set_color", "get_line1", "get_line2"];

/// Every `table.*` function, without the prefix.
pub const TABLE_MEMBERS: &[&str] = &[
    "new",
    "delete",
    "cell",
    "merge_cells",
    "clear",
    "cell_set_text",
    "cell_set_text_color",
    "cell_set_bgcolor",
    "cell_set_width",
    "cell_set_height",
    "cell_set_text_halign",
    "cell_set_text_valign",
    "cell_set_text_size",
    "cell_set_tooltip",
    "cell_set_text_font_family",
    "cell_set_text_formatting",
    "set_position",
    "set_bgcolor",
    "set_border_color",
    "set_border_width",
    "set_frame_color",
    "set_frame_width",
];

/// Every `polyline.*` function, without the prefix.
pub const POLYLINE_MEMBERS: &[&str] = &["new", "delete"];

/// Every `chart.point` function with its prefix (the bare name is the type's constructor).
pub const CHART_POINT_NAMES: &[&str] = &[
    "chart.point.new",
    "chart.point.from_index",
    "chart.point.from_time",
    "chart.point.now",
    "chart.point.copy",
];

/// The drawing namespaces and their functions, which the editor offers as written.
pub const NAMESPACES: [(&str, &[&str]); 6] = [
    ("line", LINE_MEMBERS),
    ("label", LABEL_MEMBERS),
    ("box", BOX_MEMBERS),
    ("linefill", LINEFILL_MEMBERS),
    ("table", TABLE_MEMBERS),
    ("polyline", POLYLINE_MEMBERS),
];

/// Whether `name` is a drawing or `chart.point` function this module handles.
pub fn handles(name: &str) -> bool {
    if name == "chart.point" || CHART_POINT_NAMES.contains(&name) {
        return true;
    }
    let Some((namespace, member)) = name.split_once('.') else {
        return false;
    };
    NAMESPACES
        .iter()
        .any(|(candidate, members)| *candidate == namespace && members.contains(&member))
}

/// Runs one drawing call. `args` are the evaluated arguments in source order; the current bar is
/// what `chart.point.now` takes; `limits` cap the number of stored objects.
pub fn call(
    name: &str,
    args: &[Arg],
    state: &mut RuntimeState,
    now: &RuntimeContext,
    limits: &DrawingLimits,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    match name {
        "line.new" => new_line(args, state, limits),
        "label.new" => new_label(args, state, limits),
        "box.new" => new_box(args, state, limits),
        "table.new" => new_table(args, state, range),
        "table.delete" => delete_table_call(args, state),
        "table.set_position" => set_table_position(args, state, range),
        "linefill.new" => new_linefill(args, state),
        "table.cell" => set_table_cell(args, state, range),
        "table.merge_cells" => merge_table_cells(args, state, range),
        "table.clear" => clear_table_cells(args, state, range),
        "polyline.new" => new_polyline(args, state, limits),
        "polyline.delete" => delete_polyline(args, state),
        "line.copy" | "label.copy" | "box.copy" => copy_drawing(name, args, state, limits),
        "chart.point.copy" => copy_chart_point(args, state),
        "line.get_price" => line_price(args, state, range),
        "line.set_xloc" | "label.set_xloc" | "box.set_xloc" => set_xloc(name, args, state),
        "chart.point"
        | "chart.point.new"
        | "chart.point.from_index"
        | "chart.point.from_time"
        | "chart.point.now" => chart_point(name, args, state, now),
        _ => mutate_drawing(name, args, state, range),
    }
}

fn runtime_error(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Runtime, message, range)
}

fn unknown_function(name: &str, range: SourceRange) -> Diagnostic {
    runtime_error(
        "PINE4007",
        format!("Unknown or unsupported function '{name}'."),
        range,
    )
}

fn allocate(state: &mut RuntimeState) -> usize {
    state.next_reference += 1;
    state.next_reference
}

fn cap<T>(objects: &mut FastMap<usize, T>, cap: usize) {
    while objects.len() > cap {
        let Some(oldest) = objects.keys().copied().min() else {
            break;
        };
        objects.remove(&oldest);
    }
}

/// An `intValue` as a non-negative `usize`, defaulting to `default` (Pine keeps an int that is
/// present; a negative width is folded to zero because the model stores widths unsigned).
fn width_or(value: Option<&RuntimeValue>, default: i64) -> usize {
    value
        .and_then(RuntimeValue::int_value)
        .unwrap_or(default)
        .max(0) as usize
}

fn count(value: Option<&RuntimeValue>) -> usize {
    value.and_then(RuntimeValue::int_value).unwrap_or(0).max(0) as usize
}

/// `force_overlay`: whether the script asked for the drawing on the main chart.
fn force_overlay(bound: &HashMap<String, RuntimeValue>) -> bool {
    super::visuals::flag(bound.get("force_overlay"))
}

fn text(bound: &HashMap<String, RuntimeValue>, key: &str) -> Option<String> {
    bound
        .get(key)
        .and_then(RuntimeValue::text_value)
        .map(str::to_owned)
}

// MARK: Argument binding

/// Binds positional arguments to `names` in order; named arguments bind by name (a named argument
/// not in `names` is still bound under its own name).
pub fn bind(args: &[Arg], names: &[&str]) -> HashMap<String, RuntimeValue> {
    let mut out = HashMap::new();
    let mut position = 0usize;
    for arg in args {
        match &arg.name {
            Some(name) => {
                out.insert(name.clone(), arg.value.clone());
            }
            None => {
                if position < names.len() {
                    out.insert(names[position].to_owned(), arg.value.clone());
                }
                position += 1;
            }
        }
    }
    out
}

/// The values of the first `N` of a function's `parameters`, by position or by name, `na` where
/// the call gave none. `bind` without the map, for the setters and getters a script calls on every
/// bar.
fn bind_slots<const N: usize>(args: &[Arg], parameters: &[&str]) -> [RuntimeValue; N] {
    let mut slots = [(); N].map(|()| RuntimeValue::Na);
    let mut position = 0usize;
    for arg in args {
        let slot = match &arg.name {
            Some(name) => parameters.iter().position(|parameter| parameter == name),
            None => {
                position += 1;
                Some(position - 1)
            }
        };
        if let Some(slot) = slot.filter(|slot| *slot < N) {
            slots[slot] = arg.value.clone();
        }
    }
    slots
}

/// The handle a call works on (`id`, or `table_id`), passed first or by name.
fn handle(name: &str, args: &[Arg]) -> Option<RuntimeValue> {
    let [handle] = bind_slots(args, parameters(name));
    (handle != RuntimeValue::Na).then_some(handle)
}

/// Like `bind` for a constructor with a `chart.point` form (`line.new`, `label.new`, `box.new`):
/// switches to the point parameters when the first positional argument is a `chart.point`, or a
/// point parameter is named.
fn bind_overload(
    name: &str,
    args: &[Arg],
    state: &RuntimeState,
) -> (HashMap<String, RuntimeValue>, bool) {
    let plain = parameters(name);
    let point = point_parameters(name).unwrap_or(plain);
    let mut out = HashMap::new();
    let mut names = plain;
    let mut is_point = false;
    let mut position = 0usize;
    for arg in args {
        let value = arg.value.clone();
        match &arg.name {
            Some(name) => {
                out.insert(name.clone(), value);
                if point.first() == Some(&name.as_str()) {
                    is_point = true;
                }
            }
            None => {
                if position == 0 && is_chart_point(&value, state) {
                    is_point = true;
                    names = point;
                }
                if position < names.len() {
                    out.insert(names[position].to_owned(), value);
                }
                position += 1;
            }
        }
    }
    (out, is_point)
}

#[cfg(test)]
mod tests;
