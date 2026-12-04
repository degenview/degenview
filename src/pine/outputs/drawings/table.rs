//! Tables: `table.new`, `table.delete`, `table.set_position`, `table.cell`, the `table.cell_set_*`
//! setters, `table.merge_cells` and `table.clear`. Which tables of a script are live is decided
//! here; a deleted one leaves a [`DeletedTable`].

use super::names::size_of;
use super::{
    Arg, FromName, OPAQUE_BLACK, allocate, bind, bind_slots, count, force_overlay, parameters,
    parse, runtime_error, width_or,
};
use crate::pine::outputs::{FontFamily, Size, TableCell, TableOutput, TablePosition, TextAlign};
use crate::pine::runtime::state::{DeletedTable, RuntimeState};
use crate::pine::runtime::value::{RefKind, RuntimeValue, color_value};
use crate::pine::syntax::token::{Diagnostic, SourceRange};

pub(super) fn new_table(
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(args, parameters("table.new"));
    let position = match b.get("position") {
        Some(value) => position_of("table.new", value, range)?,
        None => TablePosition::TopRight,
    };
    let id = allocate(state);
    place_table(
        state,
        TableOutput {
            id,
            position,
            columns: count(b.get("columns")),
            rows: count(b.get("rows")),
            background_color: color_value(b.get("bgcolor"), None),
            border_color: color_value(b.get("border_color"), None),
            border_width: width_or(b.get("border_width"), 0),
            frame_color: color_value(b.get("frame_color"), None),
            frame_width: width_or(b.get("frame_width"), 0),
            cells: Vec::new(),
            force_overlay: force_overlay(&b),
        },
    );
    Ok(RuntimeValue::Ref(RefKind::Table, id))
}

/// The position a script gave `function`. As on TradingView, `na` or a string that names no
/// position stops the script.
fn position_of(
    function: &str,
    value: &RuntimeValue,
    range: SourceRange,
) -> Result<TablePosition, Diagnostic> {
    let name = value.text_value();
    name.and_then(TablePosition::from_name).ok_or_else(|| {
        runtime_error(
            "PINE4044",
            format!(
                "Invalid value of the 'position' argument ('{}') in the '{function}' function.",
                name.unwrap_or_default()
            ),
            range,
        )
    })
}

/// Puts a new or moved table in the state. As on TradingView, a script has one table per
/// position: any other one there is deleted, even if this one has no cells. `force_overlay` tables
/// have positions of their own, on the main chart.
fn place_table(state: &mut RuntimeState, table: TableOutput) {
    delete_others_at(state, table.id, table.position, table.force_overlay);
    state.tables.insert(table.id, table);
}

fn delete_others_at(
    state: &mut RuntimeState,
    id: usize,
    position: TablePosition,
    force_overlay: bool,
) {
    // At most one: every table gets to its position through here.
    let held = state.tables.iter().find(|(other, held)| {
        **other != id && held.position == position && held.force_overlay == force_overlay
    });
    if let Some(other) = held.map(|(other, _)| *other) {
        delete_table(state, other);
    }
}

/// Takes a table off the chart, keeping what its handle can still ask.
fn delete_table(state: &mut RuntimeState, id: usize) {
    if let Some(table) = state.tables.remove(&id) {
        let deleted = DeletedTable {
            columns: table.columns,
            rows: table.rows,
            position: table.position,
            force_overlay: table.force_overlay,
        };
        state.deleted_tables.insert(id, deleted);
    }
}

/// `table.delete`.
pub(super) fn delete_table_call(
    args: &[Arg],
    state: &mut RuntimeState,
) -> Result<RuntimeValue, Diagnostic> {
    let [target] = bind_slots(args, parameters("table.delete"));
    if let RuntimeValue::Ref(RefKind::Table, id) = target {
        delete_table(state, id);
    }
    Ok(RuntimeValue::Void)
}

/// `table.set_position`. The position is checked whatever the handle names, as on TradingView.
pub(super) fn set_table_position(
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let [target, position] = bind_slots(args, parameters("table.set_position"));
    let position = position_of("table.set_position", &position, range)?;
    let RuntimeValue::Ref(RefKind::Table, id) = target else {
        return Ok(RuntimeValue::Void);
    };
    if let Some(table) = state.tables.get(&id).cloned() {
        place_table(state, TableOutput { position, ..table });
    } else if let Some(mut deleted) = state.deleted_tables.get(&id).copied()
        && deleted.position != position
    {
        // It stays deleted; only a move away from where it was last put deletes anything.
        delete_others_at(state, id, position, deleted.force_overlay);
        deleted.position = position;
        state.deleted_tables.insert(id, deleted);
    }
    Ok(RuntimeValue::Void)
}

/// The columns and rows of a table, live or deleted.
fn grid_of(state: &RuntimeState, id: usize) -> Option<(usize, usize)> {
    let live = state.tables.get(&id).map(|t| (t.columns, t.rows));
    live.or_else(|| {
        let deleted = state.deleted_tables.get(&id);
        deleted.map(|t| (t.columns, t.rows))
    })
}

/// Stops the script for a column or row outside the grid. One given as `na` is not checked, as on
/// TradingView.
fn check_in_grid(
    function: &str,
    (columns, rows): (usize, usize),
    asked_columns: &[Option<i64>],
    asked_rows: &[Option<i64>],
    range: SourceRange,
) -> Result<(), Diagnostic> {
    let outside = |asked: &[Option<i64>], size: usize| {
        asked
            .iter()
            .flatten()
            .any(|&index| usize::try_from(index).map_or(true, |index| index >= size))
    };
    if outside(asked_columns, columns) || outside(asked_rows, rows) {
        return Err(runtime_error(
            "PINE4013",
            format!("{function} position is outside the table's {columns}×{rows} grid."),
            range,
        ));
    }
    Ok(())
}

pub(super) fn set_table_cell(
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(args, parameters("table.cell"));
    let Some(RuntimeValue::Ref(RefKind::Table, id)) = b.get("table_id") else {
        return Ok(RuntimeValue::Void);
    };
    let Some(grid) = grid_of(state, *id) else {
        return Ok(RuntimeValue::Void);
    };
    let column = b.get("column").and_then(RuntimeValue::int_value);
    let row = b.get("row").and_then(RuntimeValue::int_value);
    check_in_grid("table.cell", grid, &[column], &[row], range)?;
    let (Some(column), Some(row), Some(mut table)) = (column, row, state.tables.get(id).cloned())
    else {
        return Ok(RuntimeValue::Void);
    };
    table
        .cells
        .retain(|cell| cell.column != column as usize || cell.row != row as usize);
    let mut cell = blank_cell(column as usize, row as usize);
    for property in CELL_PROPERTIES {
        if let Some(value) = b.get(property) {
            set_cell_property(&mut cell, property, value);
        }
    }
    table.cells.push(cell);
    state.tables.insert(*id, table);
    Ok(RuntimeValue::Void)
}

/// The cell properties `table.cell` takes, by argument name; `table.cell_set_<name>` changes one.
const CELL_PROPERTIES: [&str; 10] = [
    "text",
    "width",
    "height",
    "text_color",
    "text_halign",
    "text_valign",
    "text_size",
    "bgcolor",
    "tooltip",
    "text_font_family",
];

/// A cell `table.cell` was given nothing for.
fn blank_cell(column: usize, row: usize) -> TableCell {
    TableCell {
        column,
        row,
        text: String::new(),
        text_color: OPAQUE_BLACK,
        background_color: None,
        text_size: Size::Normal,
        text_font_family: FontFamily::Default,
        column_span: 1,
        row_span: 1,
        text_horizontal_align: TextAlign::Center,
        text_vertical_align: TextAlign::Center,
        width: 0.0,
        height: 0.0,
        tooltip: None,
    }
}

/// Sets one property of a cell from a script value; `na` gives the property's default.
fn set_cell_property(cell: &mut TableCell, property: &str, value: &RuntimeValue) {
    let size = |value: &RuntimeValue| value.number().unwrap_or(0.0).max(0.0);
    match property {
        "text" => cell.text = value.text_value().unwrap_or_default().to_owned(),
        "width" => cell.width = size(value),
        "height" => cell.height = size(value),
        "text_color" => {
            cell.text_color = color_value(Some(value), Some(OPAQUE_BLACK)).unwrap_or(0);
        }
        "bgcolor" => cell.background_color = color_value(Some(value), None),
        "text_halign" => {
            cell.text_horizontal_align =
                parse(value.text_value(), TextAlign::Center, TextAlign::Center);
        }
        "text_valign" => {
            cell.text_vertical_align =
                parse(value.text_value(), TextAlign::Center, TextAlign::Center);
        }
        "text_size" => cell.text_size = size_of(Some(value), Size::Normal),
        "text_font_family" => {
            cell.text_font_family =
                parse(value.text_value(), FontFamily::Default, FontFamily::Default);
        }
        "tooltip" => {
            cell.tooltip = value
                .text_value()
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
        }
        _ => {}
    }
}

/// `table.cell_set_text`, `cell_set_bgcolor` and the other `table.cell_set_*` setters:
/// `(table_id, column, row, value)`. A cell `table.cell` has not defined yet is created blank first,
/// so the setter does not lose what it was given. `cell_set_text_font_family` and
/// `cell_set_text_formatting` change nothing the chart draws; a script is warned at compile time.
pub(super) fn set_cell_setter(
    name: &str,
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let property = name.strip_prefix("table.cell_set_").unwrap_or(name);
    let b = bind(args, parameters(name));
    let Some(RuntimeValue::Ref(RefKind::Table, id)) = b.get("table_id") else {
        return Ok(RuntimeValue::Void);
    };
    let Some(table) = state.tables.get_mut(id) else {
        return Ok(RuntimeValue::Void);
    };
    // Unlike `table.cell`, nothing is checked when either is `na`: not measured on TradingView with
    // the other one outside the grid.
    let (Some(column), Some(row)) = (
        b.get("column").and_then(RuntimeValue::int_value),
        b.get("row").and_then(RuntimeValue::int_value),
    ) else {
        return Ok(RuntimeValue::Void);
    };
    check_in_grid(
        name,
        (table.columns, table.rows),
        &[Some(column)],
        &[Some(row)],
        range,
    )?;
    let Some(value) = b.get(property) else {
        return Ok(RuntimeValue::Void);
    };
    if !CELL_PROPERTIES.contains(&property) {
        return Ok(RuntimeValue::Void);
    }
    let at = table
        .cells
        .iter()
        .position(|cell| cell.column == column as usize && cell.row == row as usize);
    let at = at.unwrap_or_else(|| {
        table.cells.push(blank_cell(column as usize, row as usize));
        table.cells.len() - 1
    });
    set_cell_property(&mut table.cells[at], property, value);
    Ok(RuntimeValue::Void)
}

pub(super) fn merge_table_cells(
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(args, parameters("table.merge_cells"));
    let Some(RuntimeValue::Ref(RefKind::Table, id)) = b.get("table_id") else {
        return Ok(RuntimeValue::Void);
    };
    let Some(mut table) = state.tables.get(id).cloned() else {
        return Ok(RuntimeValue::Void);
    };
    let (Some(start_column), Some(start_row), Some(end_column), Some(end_row)) = (
        b.get("start_column").and_then(RuntimeValue::int_value),
        b.get("start_row").and_then(RuntimeValue::int_value),
        b.get("end_column").and_then(RuntimeValue::int_value),
        b.get("end_row").and_then(RuntimeValue::int_value),
    ) else {
        return Ok(RuntimeValue::Void);
    };
    let in_grid = start_column >= 0
        && start_row >= 0
        && (start_column as usize) < table.columns
        && (start_row as usize) < table.rows
        && end_column >= start_column
        && (end_column as usize) < table.columns
        && end_row >= start_row
        && (end_row as usize) < table.rows;
    if !in_grid {
        return Err(runtime_error(
            "PINE4013",
            format!(
                "table.merge_cells range is outside the table's {}×{} grid.",
                table.columns, table.rows
            ),
            range,
        ));
    }
    let mut anchor = table
        .cells
        .iter()
        .find(|cell| cell.column == start_column as usize && cell.row == start_row as usize)
        .cloned()
        .unwrap_or_else(|| blank_cell(start_column as usize, start_row as usize));
    anchor.column_span = (end_column - start_column + 1) as usize;
    anchor.row_span = (end_row - start_row + 1) as usize;
    table.cells.retain(|cell| {
        !((start_column..=end_column).contains(&(cell.column as i64))
            && (start_row..=end_row).contains(&(cell.row as i64)))
    });
    table.cells.push(anchor);
    state.tables.insert(*id, table);
    Ok(RuntimeValue::Void)
}

/// `table.clear`: the cells from `(start_column, start_row)` to `(end_column, end_row)`. An end the
/// script leaves out is the start, so `table.clear(t, 0, 0)` clears one cell. TradingView refuses to
/// compile a call without a start; the checker here does not require builtin arguments, so with no
/// start at all the whole table is cleared, as it always was.
pub(super) fn clear_table_cells(
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(args, parameters("table.clear"));
    let Some(RuntimeValue::Ref(RefKind::Table, id)) = b.get("table_id") else {
        return Ok(RuntimeValue::Void);
    };
    let Some(grid) = grid_of(state, *id) else {
        return Ok(RuntimeValue::Void);
    };
    let [start_column, start_row, end_column, end_row] =
        ["start_column", "start_row", "end_column", "end_row"]
            .map(|name| b.get(name).and_then(RuntimeValue::int_value));
    check_in_grid(
        "table.clear",
        grid,
        &[start_column, end_column],
        &[start_row, end_row],
        range,
    )?;
    let Some(mut table) = state.tables.get(id).cloned() else {
        return Ok(RuntimeValue::Void);
    };
    if !b.contains_key("start_column") && !b.contains_key("start_row") {
        table.cells.clear();
        state.tables.insert(*id, table);
        return Ok(RuntimeValue::Void);
    }
    let (Some(start_column), Some(start_row)) = (start_column, start_row) else {
        return Ok(RuntimeValue::Void);
    };
    let columns = start_column..=end_column.unwrap_or(start_column);
    let rows = start_row..=end_row.unwrap_or(start_row);
    table.cells.retain(|cell| {
        !(columns.contains(&(cell.column as i64)) && rows.contains(&(cell.row as i64)))
    });
    state.tables.insert(*id, table);
    Ok(RuntimeValue::Void)
}
