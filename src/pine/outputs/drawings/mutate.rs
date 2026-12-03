//! Changing and reading drawings: `*.set_*`, `*.get_*` and `*.delete`.

use super::coordinates::{known_index, known_price, point_coordinates, x_coordinate};
use super::names::size_of;
use super::table::{delete_table, move_deleted_table, place_table, position_of, set_cell_setter};
use super::{Arg, FromName, bind_slots, parameters, parse, runtime_error, unknown_function};
use crate::pine::outputs::{
    BoxOutput, LabelOutput, LabelStyle, LineExtend, LineOutput, LineStyle, LinefillOutput,
    TableOutput,
};
use crate::pine::runtime::state::RuntimeState;
use crate::pine::runtime::value::{RefKind, RuntimeValue, color_value};
use crate::pine::syntax::token::{Diagnostic, SourceRange};
use degenview_market_core::Kline;

/// `line.set_*`, `label.set_*`, `box.set_*`, `table.set_*`, `linefill.*` getters and `*.delete`.
pub(super) fn mutate_drawing(
    name: &str,
    args: &[Arg],
    state: &mut RuntimeState,
    bar: &Kline,
    bar_seconds: f64,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let member = name.rsplit('.').next().unwrap_or(name);
    let namespace = name.split('.').next().unwrap_or(name);
    if namespace == "table" && member.starts_with("cell_set_") {
        return set_cell_setter(name, args, state, range);
    }
    let [target, a, b] = bind_slots(args, parameters(name));
    if name == "table.delete" {
        if let RuntimeValue::Ref(RefKind::Table, id) = target {
            delete_table(state, id);
        }
        return Ok(RuntimeValue::Void);
    }
    if name == "table.set_position" {
        return set_table_position(target, &a, state, range);
    }
    match namespace {
        "line" => with_line(target, member, a, b, state, bar, bar_seconds, range),
        "label" => with_label(target, member, a, b, state, bar, bar_seconds, range),
        "box" => with_box(target, member, a, b, state, bar, bar_seconds, range),
        "table" => with_table(target, member, a, state, range),
        "linefill" => with_linefill(target, member, a, state, range),
        _ => Err(unknown_function(name, range)),
    }
}

fn na_or_void(member: &str) -> RuntimeValue {
    if member.starts_with("get_") {
        RuntimeValue::Na
    } else {
        RuntimeValue::Void
    }
}

#[allow(clippy::too_many_arguments)]
fn with_line(
    target: RuntimeValue,
    member: &str,
    a: RuntimeValue,
    b: RuntimeValue,
    state: &mut RuntimeState,
    bar: &Kline,
    bar_seconds: f64,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let RuntimeValue::Ref(RefKind::Line, id) = target else {
        return Ok(na_or_void(member));
    };
    let Some(mut line) = state.lines.get(&id).cloned() else {
        return Ok(na_or_void(member));
    };
    if member == "delete" {
        state.lines.remove(&id);
        return Ok(RuntimeValue::Void);
    }
    let anchored = line.time_anchored;
    let result = match member {
        "set_first_point" | "set_second_point" => {
            let Some((x, y)) = point_coordinates(&a, anchored, bar, bar_seconds, state) else {
                return Ok(RuntimeValue::Void);
            };
            // Already a bar index and a price: not read as a time again.
            if member == "set_first_point" {
                (line.x1, line.y1) = (x, y);
            } else {
                (line.x2, line.y2) = (x, y);
            }
            RuntimeValue::Void
        }
        _ => {
            let resolve_x =
                |value: &RuntimeValue| x_coordinate(value, anchored, bar, bar_seconds, state);
            mutate_line(&mut line, member, &a, &b, resolve_x, range)?
        }
    };
    state.lines.insert(id, line);
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn with_label(
    target: RuntimeValue,
    member: &str,
    a: RuntimeValue,
    b: RuntimeValue,
    state: &mut RuntimeState,
    bar: &Kline,
    bar_seconds: f64,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let RuntimeValue::Ref(RefKind::Label, id) = target else {
        return Ok(na_or_void(member));
    };
    let Some(mut label) = state.labels.get(&id).cloned() else {
        return Ok(na_or_void(member));
    };
    if member == "delete" {
        state.labels.remove(&id);
        return Ok(RuntimeValue::Void);
    }
    let anchored = label.time_anchored;
    let result = if member == "set_point" {
        let Some((x, y)) = point_coordinates(&a, anchored, bar, bar_seconds, state) else {
            return Ok(RuntimeValue::Void);
        };
        // Already a bar index and a price: not read as a time again.
        (label.x, label.y) = (x, y);
        RuntimeValue::Void
    } else {
        let resolve_x =
            |value: &RuntimeValue| x_coordinate(value, anchored, bar, bar_seconds, state);
        mutate_label(&mut label, member, &a, &b, resolve_x, range)?
    };
    state.labels.insert(id, label);
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn with_box(
    target: RuntimeValue,
    member: &str,
    a: RuntimeValue,
    b: RuntimeValue,
    state: &mut RuntimeState,
    bar: &Kline,
    bar_seconds: f64,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let RuntimeValue::Ref(RefKind::Box, id) = target else {
        return Ok(na_or_void(member));
    };
    let Some(mut boxed) = state.boxes.get(&id).cloned() else {
        return Ok(na_or_void(member));
    };
    if member == "delete" {
        state.boxes.remove(&id);
        return Ok(RuntimeValue::Void);
    }
    let anchored = boxed.time_anchored;
    let result = match member {
        "set_top_left_point" | "set_bottom_right_point" => {
            let Some((x, y)) = point_coordinates(&a, anchored, bar, bar_seconds, state) else {
                return Ok(RuntimeValue::Void);
            };
            // Already a bar index and a price: not read as a time again.
            if member == "set_top_left_point" {
                (boxed.left, boxed.top) = (x, y);
            } else {
                (boxed.right, boxed.bottom) = (x, y);
            }
            RuntimeValue::Void
        }
        _ => {
            let resolve_x =
                |value: &RuntimeValue| x_coordinate(value, anchored, bar, bar_seconds, state);
            mutate_box(&mut boxed, member, &a, &b, resolve_x, range)?
        }
    };
    state.boxes.insert(id, boxed);
    Ok(result)
}

/// The position is checked whatever the handle names, as on TradingView.
fn set_table_position(
    target: RuntimeValue,
    position: &RuntimeValue,
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let position = position_of("table.set_position", position, range)?;
    let RuntimeValue::Ref(RefKind::Table, id) = target else {
        return Ok(RuntimeValue::Void);
    };
    match state.tables.get(&id).cloned() {
        Some(table) => place_table(state, TableOutput { position, ..table }),
        None => move_deleted_table(state, id, position),
    }
    Ok(RuntimeValue::Void)
}

fn with_table(
    target: RuntimeValue,
    member: &str,
    a: RuntimeValue,
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let RuntimeValue::Ref(RefKind::Table, id) = target else {
        return Ok(na_or_void(member));
    };
    let Some(mut table) = state.tables.get(&id).cloned() else {
        return Ok(na_or_void(member));
    };
    let result = mutate_table(&mut table, member, &a, range)?;
    state.tables.insert(id, table);
    Ok(result)
}

fn with_linefill(
    target: RuntimeValue,
    member: &str,
    a: RuntimeValue,
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let RuntimeValue::Ref(RefKind::Linefill, id) = target else {
        return Ok(na_or_void(member));
    };
    let Some(mut fill) = state.linefills.get(&id).cloned() else {
        return Ok(na_or_void(member));
    };
    if member == "delete" {
        state.linefills.remove(&id);
        return Ok(RuntimeValue::Void);
    }
    let result = mutate_linefill(&mut fill, member, &a, range)?;
    state.linefills.insert(id, fill);
    Ok(result)
}

/// `resolve_x` reads an argument as a horizontal coordinate (a bar index, or a time converted to
/// one when the drawing is anchored to time). Only the setters that write an x call it.
fn mutate_line(
    line: &mut LineOutput,
    member: &str,
    a: &RuntimeValue,
    b: &RuntimeValue,
    resolve_x: impl Fn(&RuntimeValue) -> Option<i64>,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    match member {
        "set_x1" => line.x1 = resolve_x(a).unwrap_or(line.x1),
        "set_x2" => line.x2 = resolve_x(a).unwrap_or(line.x2),
        "set_y1" => line.y1 = a.number().unwrap_or(line.y1),
        "set_y2" => line.y2 = a.number().unwrap_or(line.y2),
        "set_xy1" => {
            line.x1 = resolve_x(a).unwrap_or(line.x1);
            line.y1 = b.number().unwrap_or(line.y1);
        }
        "set_xy2" => {
            line.x2 = resolve_x(a).unwrap_or(line.x2);
            line.y2 = b.number().unwrap_or(line.y2);
        }
        "set_color" => line.color = color_value(Some(a), None).unwrap_or(0),
        "set_width" => line.width = a.int_value().unwrap_or(line.width as i64).max(0) as usize,
        "set_style" => {
            if let Some(style) = a.text_value().and_then(LineStyle::from_name) {
                line.style = style;
            }
        }
        "set_extend" => {
            if let Some(extend) = a.text_value().and_then(LineExtend::from_name) {
                line.extend = extend;
            }
        }
        "get_x1" => return Ok(known_index(line.x1)),
        "get_x2" => return Ok(known_index(line.x2)),
        "get_y1" => return Ok(known_price(line.y1)),
        "get_y2" => return Ok(known_price(line.y2)),
        _ => return Err(unknown_function_member("line", member, range)),
    }
    Ok(RuntimeValue::Void)
}

/// `resolve_x` reads an argument as a horizontal coordinate (a bar index, or a time converted to
/// one when the drawing is anchored to time). Only the setters that write an x call it.
fn mutate_label(
    label: &mut LabelOutput,
    member: &str,
    a: &RuntimeValue,
    b: &RuntimeValue,
    resolve_x: impl Fn(&RuntimeValue) -> Option<i64>,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    match member {
        "set_x" => label.x = resolve_x(a).unwrap_or(label.x),
        "set_y" => label.y = a.number().unwrap_or(label.y),
        "set_xy" => {
            label.x = resolve_x(a).unwrap_or(label.x);
            label.y = b.number().unwrap_or(label.y);
        }
        "set_text" => label.text = a.text_value().unwrap_or("").to_owned(),
        "set_color" => label.color = color_value(Some(a), None),
        "set_textcolor" => label.text_color = color_value(Some(a), None).unwrap_or(0),
        "set_style" => {
            if let Some(text) = a.text_value() {
                label.style = LabelStyle::from_name(text).unwrap_or(LabelStyle::LabelCenter);
            }
        }
        "set_size" => label.size = size_of(Some(a), label.size),
        "set_tooltip" => label.tooltip = a.text_value().map(str::to_owned),
        "set_textalign" => {
            label.text_align = parse(a.text_value(), label.text_align, label.text_align);
        }
        "set_yloc" => label.yloc = parse(a.text_value(), label.yloc, label.yloc),
        "set_text_font_family" => {
            label.font_family = parse(a.text_value(), label.font_family, label.font_family);
        }
        "set_text_formatting" => {}
        "get_x" => return Ok(known_index(label.x)),
        "get_y" => return Ok(known_price(label.y)),
        "get_text" => return Ok(RuntimeValue::String(label.text.clone())),
        _ => return Err(unknown_function_member("label", member, range)),
    }
    Ok(RuntimeValue::Void)
}

/// `resolve_x` reads an argument as a horizontal coordinate (a bar index, or a time converted to
/// one when the drawing is anchored to time). Only the setters that write an x call it.
fn mutate_box(
    boxed: &mut BoxOutput,
    member: &str,
    a: &RuntimeValue,
    b: &RuntimeValue,
    resolve_x: impl Fn(&RuntimeValue) -> Option<i64>,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    match member {
        "set_left" => boxed.left = resolve_x(a).unwrap_or(boxed.left),
        "set_right" => boxed.right = resolve_x(a).unwrap_or(boxed.right),
        "set_top" => boxed.top = a.number().unwrap_or(boxed.top),
        "set_bottom" => boxed.bottom = a.number().unwrap_or(boxed.bottom),
        "set_lefttop" => {
            boxed.left = resolve_x(a).unwrap_or(boxed.left);
            boxed.top = b.number().unwrap_or(boxed.top);
        }
        "set_rightbottom" => {
            boxed.right = resolve_x(a).unwrap_or(boxed.right);
            boxed.bottom = b.number().unwrap_or(boxed.bottom);
        }
        "set_bgcolor" => boxed.background_color = color_value(Some(a), None),
        "set_border_color" => boxed.border_color = color_value(Some(a), None),
        "set_border_width" => {
            boxed.border_width = a.int_value().unwrap_or(boxed.border_width as i64).max(0) as usize
        }
        "set_border_style" => {
            boxed.border_style = parse(a.text_value(), boxed.border_style, boxed.border_style);
        }
        "set_extend" => {
            if let Some(extend) = a.text_value().and_then(LineExtend::from_name) {
                boxed.extend = extend;
            }
        }
        "set_text" => boxed.text = a.text_value().unwrap_or("").to_owned(),
        "set_text_color" => boxed.text_color = color_value(Some(a), None).unwrap_or(0),
        "set_text_size" => boxed.text_size = size_of(Some(a), boxed.text_size),
        "set_text_halign" => {
            boxed.text_horizontal_align = parse(
                a.text_value(),
                boxed.text_horizontal_align,
                boxed.text_horizontal_align,
            );
        }
        "set_text_valign" => {
            boxed.text_vertical_align = parse(
                a.text_value(),
                boxed.text_vertical_align,
                boxed.text_vertical_align,
            );
        }
        "set_text_font_family" => {
            boxed.text_font_family = parse(
                a.text_value(),
                boxed.text_font_family,
                boxed.text_font_family,
            );
        }
        "set_text_wrap" | "set_text_formatting" => {}
        "get_left" => return Ok(known_index(boxed.left)),
        "get_right" => return Ok(known_index(boxed.right)),
        "get_top" => return Ok(known_price(boxed.top)),
        "get_bottom" => return Ok(known_price(boxed.bottom)),
        _ => return Err(unknown_function_member("box", member, range)),
    }
    Ok(RuntimeValue::Void)
}

fn mutate_table(
    table: &mut TableOutput,
    member: &str,
    a: &RuntimeValue,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    match member {
        "set_bgcolor" => table.background_color = color_value(Some(a), None),
        "set_border_color" => table.border_color = color_value(Some(a), None),
        "set_frame_color" => table.frame_color = color_value(Some(a), None),
        "set_border_width" => {
            table.border_width = a.int_value().unwrap_or(table.border_width as i64).max(0) as usize
        }
        "set_frame_width" => {
            table.frame_width = a.int_value().unwrap_or(table.frame_width as i64).max(0) as usize
        }
        _ => return Err(unknown_function_member("table", member, range)),
    }
    Ok(RuntimeValue::Void)
}

fn mutate_linefill(
    fill: &mut LinefillOutput,
    member: &str,
    a: &RuntimeValue,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    match member {
        "set_color" => {
            if let RuntimeValue::Color(color) = a {
                fill.color = *color;
            }
        }
        "get_line1" => return Ok(RuntimeValue::Ref(RefKind::Line, fill.line1)),
        "get_line2" => return Ok(RuntimeValue::Ref(RefKind::Line, fill.line2)),
        _ => return Err(unknown_function_member("linefill", member, range)),
    }
    Ok(RuntimeValue::Void)
}

fn unknown_function_member(namespace: &str, member: &str, range: SourceRange) -> Diagnostic {
    runtime_error(
        "PINE4007",
        format!("Unknown or unsupported function '{namespace}.{member}'."),
        range,
    )
}
