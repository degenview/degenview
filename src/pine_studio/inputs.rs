//! A script's `input.*` declarations as editable cards, and the per-script cache of the values
//! tried in the preview. Ported from `PineInputsView`, `SettingsCardRow` and
//! `ScriptPreviewInputsStore`.

use crate::i18n::{tr, tr_c, tr_n};
use crate::model::pine::instance::StoredInput as Stored;
use crate::ui::icons::Icon;
use crate::ui::kit::StepDirection as Direction;
use crate::ui::settings::card;
use crate::ui::theme;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_pine::compiler::program::{InputControl, InputDefinition, InputSchema, InputValue};
use degenview_pine::inputs::values::{InputEdit, InputValues};
use degenview_pine::syntax::token::ValueType;
use eframe::egui::{self, Align, Color32, FontId, Id, Layout, Margin, Ui, vec2};
use std::collections::HashMap;
use std::path::PathBuf;

// MARK: Persistence

/// The input values a user tried in the preview, per script: a small cache beside the scripts,
/// not part of them. Nothing here is applied to a chart.
pub struct InputsStore {
    path: Option<PathBuf>,
    entries: HashMap<String, HashMap<String, Stored>>,
}

impl InputsStore {
    pub fn open(path: Option<PathBuf>) -> Self {
        let entries = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn inputs(&self, script_id: &str) -> InputValues {
        self.entries
            .get(script_id)
            .map(|map| {
                map.iter()
                    .map(|(k, v)| (k.clone(), v.clone().into()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// An empty map forgets the script, so defaults are what the next session starts from.
    pub fn set_inputs(&mut self, script_id: &str, inputs: &InputValues) {
        let stored: HashMap<String, Stored> =
            inputs.iter().map(|(k, v)| (k.clone(), v.into())).collect();
        let before = self.entries.get(script_id);
        if stored.is_empty() {
            if before.is_none() {
                return;
            }
            self.entries.remove(script_id);
        } else {
            if before == Some(&stored) {
                return;
            }
            self.entries.insert(script_id.to_owned(), stored);
        }
        self.save();
    }

    /// Adds the values of scripts that have none yet, returning how many scripts it filled. A
    /// script the user already tried in this app keeps its own values.
    pub fn import_missing(&mut self, imported: HashMap<String, InputValues>) -> usize {
        let mut added = 0;
        for (script_id, values) in imported {
            if values.is_empty() || self.entries.contains_key(&script_id) {
                continue;
            }
            let stored = values.iter().map(|(k, v)| (k.clone(), v.into())).collect();
            self.entries.insert(script_id, stored);
            added += 1;
        }
        if added > 0 {
            self.save();
        }
        added
    }

    fn save(&self) {
        if let Some(path) = &self.path
            && let Ok(bytes) = serde_json::to_vec_pretty(&self.entries)
        {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, bytes);
        }
    }
}

// MARK: Layout

/// The group an input names: none for no `group` and for an empty one, which TradingView treats
/// alike.
fn declared_group(input: &InputDefinition) -> Option<&str> {
    input.group.as_deref().filter(|group| !group.is_empty())
}

/// A block of the Inputs tab: a group's heading (none for the inputs above every group) and its
/// rows.
pub struct Section<'a> {
    pub title: Option<&'a str>,
    pub rows: Vec<Vec<&'a InputDefinition>>,
}

/// The inputs as TradingView lays them out (measured 2026-12-15, `docs/interactive-inputs.md`).
///
/// Inputs sharing a non-empty `inline` key and the same declared `group` are one row, wherever
/// they are declared: a later one joins the row of the first. Groups are sections in the order
/// each first appears, and a group met again adds to its section. An input with no `group` belongs
/// to the group most recently *started* (a group met again does not count), after that group's
/// own inputs; those declared before any group stay at the top with no heading.
///
/// Only the inputs `keep` says yes to are listed, but the layout is made from all of them: a
/// group none of whose inputs is kept still decides where the ungrouped ones after it go.
pub fn sections<'a>(
    inputs: impl IntoIterator<Item = &'a InputDefinition>,
    keep: impl Fn(&InputDefinition) -> bool,
) -> Vec<Section<'a>> {
    type Row<'a> = Vec<&'a InputDefinition>;
    /// What inputs must share to be one row: their declared group and `inline` key.
    type Key<'a> = (Option<&'a str>, &'a str);
    struct Block<'a> {
        title: Option<&'a str>,
        own: Vec<Row<'a>>,
        taken_in: Vec<Row<'a>>,
    }
    // Rows in the order of their first input, each knowing the key that others join it by.
    let mut rows: Vec<(Option<Key<'a>>, Row<'a>)> = Vec::new();
    for input in inputs {
        let key = input
            .inline
            .as_deref()
            .filter(|key| !key.is_empty())
            .map(|key| (declared_group(input), key));
        match key.and_then(|key| rows.iter_mut().find(|(row_key, _)| *row_key == Some(key))) {
            Some((_, row)) => row.push(input),
            None => rows.push((key, vec![input])),
        }
    }
    let mut blocks = vec![Block {
        title: None,
        own: Vec::new(),
        taken_in: Vec::new(),
    }];
    let mut current = 0;
    for (_, row) in rows {
        match declared_group(row[0]) {
            Some(title) => {
                let index = match blocks.iter().position(|block| block.title == Some(title)) {
                    Some(found) => found,
                    None => {
                        blocks.push(Block {
                            title: Some(title),
                            own: Vec::new(),
                            taken_in: Vec::new(),
                        });
                        // Only a group not seen before becomes the one ungrouped inputs join.
                        current = blocks.len() - 1;
                        current
                    }
                };
                blocks[index].own.push(row);
            }
            None => blocks[current].taken_in.push(row),
        }
    }
    blocks
        .into_iter()
        .map(|block| Section {
            title: block.title,
            rows: block
                .own
                .into_iter()
                .chain(block.taken_in)
                .map(|row| {
                    row.into_iter()
                        .filter(|input| keep(input))
                        .collect::<Vec<_>>()
                })
                .filter(|row| !row.is_empty())
                .collect(),
        })
        .filter(|section| !section.rows.is_empty())
        .collect()
}

/// An options input's choices: the stored value and the title the menu shows for it.
pub fn option_titles(input: &InputDefinition) -> Vec<(String, String)> {
    input
        .options
        .iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, option)| {
            let InputValue::String(text) = option else {
                return None;
            };
            let title = input
                .option_titles
                .as_ref()
                .and_then(|titles| titles.get(index))
                .cloned()
                .unwrap_or_else(|| text.clone());
            Some((text.clone(), title))
        })
        .collect()
}

/// Width cap for an options dropdown: a long title would crowd the card's name and hint.
pub fn menu_width(titles: &[String]) -> Option<f32> {
    (titles.iter().map(|t| t.chars().count()).max().unwrap_or(0) > 20).then_some(95.0)
}

pub fn color_from_rgba(rgba: u32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (rgba >> 24) as u8,
        (rgba >> 16) as u8,
        (rgba >> 8) as u8,
        rgba as u8,
    )
}

pub fn rgba_from_color(color: Color32) -> u32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    u32::from(r) << 24 | u32::from(g) << 16 | u32::from(b) << 8 | u32::from(a)
}

/// The Swift app's `script_preview_inputs.json`: script UUID → input id → a synthesized-Codable
/// `PineInputValue` (`{"bool": {"_0": true}}`). Entries it cannot read are skipped.
pub fn parse_swift_inputs(bytes: &[u8]) -> HashMap<String, InputValues> {
    let Ok(serde_json::Value::Object(scripts)) = serde_json::from_slice(bytes) else {
        return HashMap::new();
    };
    scripts
        .into_iter()
        .filter_map(|(script, inputs)| {
            let values: InputValues = inputs
                .as_object()?
                .iter()
                .filter_map(|(id, value)| Some((id.clone(), swift_value(value)?)))
                .collect();
            Some((script, values))
        })
        .collect()
}

fn swift_value(value: &serde_json::Value) -> Option<InputValue> {
    let (case, payload) = value.as_object()?.iter().next()?;
    let payload = payload.get("_0")?;
    Some(match case.as_str() {
        "int" => InputValue::Int(payload.as_i64()?),
        "float" => InputValue::Float(payload.as_f64()?),
        "bool" => InputValue::Bool(payload.as_bool()?),
        "string" => InputValue::String(payload.as_str()?.to_owned()),
        "color" => InputValue::Color(u32::try_from(payload.as_u64()?).ok()?),
        "source" => InputValue::Source(payload.as_str()?.to_owned()),
        _ => return None,
    })
}

// MARK: View

/// The Inputs tab: cards sectioned by group, then "Reset to Defaults".
pub fn show(ui: &mut Ui, schema: &InputSchema, values: &InputValues) -> Vec<InputEdit> {
    let mut edits = Vec::new();
    if schema.inputs.is_empty() {
        super::drawer::intro::inputs(ui);
        return edits;
    }
    egui::ScrollArea::vertical()
        .id_salt("script-inputs-scroll")
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    edits = cards(ui, schema, values, false, |_| true);
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !values.is_empty(),
                                egui::Button::new(tr!("Reset to Defaults")),
                            )
                            .clicked()
                        {
                            edits.push(InputEdit::Reset);
                        }
                    });
                });
        });
    edits
}

/// `PineInputsView`: one card per input row (combining inputs that share an `inline` key within
/// the same `group`), sectioned by group. Stateless and unscrolled, so a popover and the Pine
/// Studio can each frame it their own way. `compact` lists each row as a slim card, its
/// description on hover.
pub fn cards(
    ui: &mut Ui,
    schema: &InputSchema,
    values: &InputValues,
    compact: bool,
    shown: impl Fn(&InputDefinition) -> bool,
) -> Vec<InputEdit> {
    let mut edits = Vec::new();
    ui.spacing_mut().item_spacing.y = if compact { 4.0 } else { 12.0 };
    for section in sections(&schema.inputs, shown) {
        if let Some(title) = section.title {
            ui.add_space(if compact { 4.0 } else { 6.0 });
            ui.label(crate::ui::kit::text(
                title,
                11.0,
                crate::ui::kit::SEMIBOLD,
                theme::text_secondary(),
            ));
        }
        for row in section.rows {
            match row.as_slice() {
                [input] => {
                    let active = schema.is_active(input, values);
                    if let Some(value) = card(ui, input, values.get(&input.id), active, compact) {
                        edits.push(InputEdit::Set(input.id.clone(), value));
                    }
                }
                many => {
                    edits.extend(inline_card(ui, schema, many, values, compact));
                }
            }
        }
    }
    edits
}

const INLINE_LABEL_GAP: f32 = 6.0;
const INLINE_ITEM_GAP: f32 = 12.0;
const INLINE_LINE_GAP: f32 = 8.0;
/// How far a wrapped line starts in from the first, as in TradingView's settings dialog.
const INLINE_HANG: f32 = 12.0;
/// The room an item is measured in: more than any row will have.
const UNBOUNDED: f32 = 10_000.0;

fn icon_for(input: &InputDefinition, current: &InputValue) -> Icon {
    match (&input.kind, current) {
        (_, InputValue::Bool(_)) => Icon::Switch,
        (ValueType::Time, InputValue::Int(_)) => Icon::Calendar,
        (_, InputValue::Int(_) | InputValue::Float(_)) => Icon::Hash,
        (_, InputValue::String(_)) if input.options.is_some() => Icon::List,
        (_, InputValue::String(_)) if input.control == InputControl::Timeframe => Icon::List,
        (_, InputValue::String(_)) => Icon::TextFormat,
        (_, InputValue::Color(_)) => Icon::Palette,
        (_, InputValue::Source(_)) => Icon::ChartLine,
    }
}

/// One script input as a card; returns the new value when the control changed.
fn card(
    ui: &mut Ui,
    input: &InputDefinition,
    override_value: Option<&InputValue>,
    active: bool,
    compact: bool,
) -> Option<InputValue> {
    let title = input.label().to_owned();
    let current = override_value.unwrap_or(&input.default_value).clone();
    let icon = icon_for(input, &current);
    // A greyed-out card still shows the value the script reads; it just cannot be changed.
    ui.add_enabled_ui(active, |ui| {
        let hint = input.tooltip.as_deref();
        let control = |ui: &mut Ui| control(ui, input, &title, &current);
        if compact {
            card::compact(ui, &title, hint, control)
        } else {
            card::card(ui, icon, &title, hint, control)
        }
    })
    .inner
}

/// Splits items of known `widths` into horizontal lines that fit within `max_width`, keeping each
/// item whole (never splitting a label from its control). Every line after the first starts `hang`
/// in from the left edge, so it has that much less room.
fn wrap_inline_items(
    widths: &[f32],
    max_width: f32,
    gap: f32,
    hang: f32,
) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    if widths.is_empty() {
        return lines;
    }
    let mut start = 0;
    let mut used = widths[0];
    let mut limit = max_width;
    for (index, &width) in widths.iter().enumerate().skip(1) {
        if used + gap + width <= limit {
            used += gap + width;
        } else {
            lines.push(start..index);
            start = index;
            used = width;
            limit = max_width - hang;
        }
    }
    lines.push(start..widths.len());
    lines
}

/// The inputs of one `inline` row as one card, wrapped onto more lines when it is narrower than
/// they are together.
///
/// An item's width is only known once it has been drawn, so each frame wraps by the widths it had
/// in the last one (kept in the ui's temp data) and notes the new ones. The first frame draws the
/// row unseen, and asks for another.
fn inline_card(
    ui: &mut Ui,
    schema: &InputSchema,
    inputs: &[&InputDefinition],
    values: &InputValues,
    compact: bool,
) -> Vec<InputEdit> {
    let currents: Vec<&InputValue> = inputs
        .iter()
        .map(|input| values.get(&input.id).unwrap_or(&input.default_value))
        .collect();
    // What each one is called to a screen reader or on hover: the row's name for the untitled.
    let row_title = inputs
        .iter()
        .map(|input| input.label())
        .find(|title| !title.is_empty())
        .unwrap_or_default();
    let mut tips: Vec<&str> = Vec::new();
    for tip in inputs.iter().filter_map(|input| input.tooltip.as_deref()) {
        if !tip.is_empty() && !tips.contains(&tip) {
            tips.push(tip);
        }
    }
    let hint = (!tips.is_empty()).then(|| tips.join("\n"));
    let label_weight = if compact {
        crate::ui::kit::REGULAR
    } else {
        crate::ui::kit::SEMIBOLD
    };
    let icon = icon_for(inputs[0], currents[0]);

    let line_height = if compact { 26.0 } else { 24.0 };
    // One line of items: each one's title and control, with its width noted.
    let draw_line = |ui: &mut Ui,
                     range: std::ops::Range<usize>,
                     indent: f32,
                     widths: &mut [f32],
                     edits: &mut Vec<InputEdit>| {
        ui.horizontal(|ui| {
            ui.set_min_height(line_height);
            ui.spacing_mut().item_spacing.x = INLINE_ITEM_GAP;
            ui.add_space(indent);
            for index in range {
                let (input, current) = (inputs[index], currents[index]);
                let title = input.label();
                let item = ui.push_id(&input.id, |ui| {
                    ui.add_enabled_ui(schema.is_active(input, values), |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = INLINE_LABEL_GAP;
                            if !title.is_empty() {
                                ui.label(crate::ui::kit::text(
                                    title,
                                    12.0,
                                    label_weight,
                                    theme::text_primary(),
                                ));
                            }
                            let named = if title.is_empty() { row_title } else { title };
                            control(ui, input, named, current)
                        })
                        .inner
                    })
                    .inner
                });
                widths[index] = item.response.rect.width();
                if let Some(value) = item.inner {
                    edits.push(InputEdit::Set(input.id.clone(), value));
                }
            }
        });
    };

    card::group(ui, compact, icon, hint.as_deref(), |ui, room| {
        let widths_id = ui.scope_id().with(("inline-widths", &inputs[0].id));
        let known = ui
            .data(|data| data.get_temp::<Vec<f32>>(widths_id))
            .filter(|widths| widths.len() == inputs.len());
        let mut widths = vec![0.0; inputs.len()];
        let mut edits = Vec::new();
        ui.spacing_mut().item_spacing.y = INLINE_LINE_GAP;
        match &known {
            Some(known) => {
                for (line, range) in wrap_inline_items(known, room, INLINE_ITEM_GAP, INLINE_HANG)
                    .into_iter()
                    .enumerate()
                {
                    let indent = if line == 0 { 0.0 } else { INLINE_HANG };
                    draw_line(ui, range, indent, &mut widths, &mut edits);
                }
            }
            None => {
                // Never seen: draw the row once where nothing shows and nothing is taken, with
                // all the room it could want, to learn how wide each item is. The row itself
                // holds only its height until the next frame.
                let at = ui.cursor().min;
                let mut unseen = ui.new_child(
                    egui::UiBuilder::new()
                        .invisible()
                        .max_rect(egui::Rect::from_min_size(at, vec2(UNBOUNDED, line_height))),
                );
                draw_line(
                    &mut unseen,
                    0..inputs.len(),
                    0.0,
                    &mut widths,
                    &mut Vec::new(),
                );
                ui.allocate_space(vec2(0.0, line_height));
            }
        }
        if known.as_ref() != Some(&widths) {
            ui.data_mut(|data| data.insert_temp(widths_id, widths));
            ui.ctx().request_repaint();
        }
        edits
    })
}

/// The control that edits `input`, laid out right to left in a card, left to right in an inline
/// row; returns the new value when it changed. The alert sheet lists inputs with it in rows of its
/// own.
pub fn control(
    ui: &mut Ui,
    input: &InputDefinition,
    title: &str,
    current: &InputValue,
) -> Option<InputValue> {
    match (&input.kind, current) {
        (_, InputValue::Bool(value)) => {
            let mut on = *value;
            card::switch(ui, &mut on).then_some(InputValue::Bool(on))
        }
        (ValueType::Time, InputValue::Int(ms)) => time_field(ui, input, *ms),
        (_, InputValue::Int(value)) => int_field(ui, input, title, *value),
        (_, InputValue::Float(value)) => float_field(ui, input, title, *value),
        (_, InputValue::String(value)) if input.options.is_some() => {
            let titles = option_titles(input);
            let labels: Vec<String> = titles.iter().map(|(_, title)| title.clone()).collect();
            let selected = titles.iter().position(|(stored, _)| stored == value);
            // A value the options no longer list shows as itself, until another is picked.
            let shown = labels_with_current(&labels, selected, value);
            let width = menu_width(&labels).unwrap_or_else(|| picker_width(ui, &shown));
            crate::ui::kit::menu_picker(ui, width, &shown, selected.unwrap_or(labels.len()), true)
                .and_then(|index| titles.get(index))
                .map(|(stored, _)| InputValue::String(stored.clone()))
        }
        (_, InputValue::String(value)) if input.control == InputControl::Timeframe => {
            let choices = timeframes();
            let labels: Vec<String> = choices.iter().map(|(_, label)| label.clone()).collect();
            let selected = choices.iter().position(|(stored, _)| stored == value);
            let shown = labels_with_current(&labels, selected, value);
            let width = picker_width(ui, &shown);
            crate::ui::kit::menu_picker(ui, width, &shown, selected.unwrap_or(labels.len()), true)
                .and_then(|index| choices.get(index))
                .map(|(stored, _)| InputValue::String((*stored).to_owned()))
        }
        (_, InputValue::String(value)) if input.control == InputControl::TextArea => {
            let mut text = value.clone();
            let response = ui.add(
                crate::ui::kit::TextEdit::multiline(&mut text)
                    .hint_text(title)
                    .desired_rows(3)
                    .desired_width(220.0)
                    .margin(Margin::symmetric(6, 4)),
            );
            // What is typed here is taken as typed: Esc only leaves the field, and is spent.
            crate::ui::kit::focus::left_by_escape(&response);
            response.changed().then_some(InputValue::String(text))
        }
        (_, InputValue::String(value)) => {
            let mut text = value.clone();
            // A session that is not one reads in red, as the script would find it unusable.
            let invalid = input.control == InputControl::Session && !session_is_valid(value);
            let hint = match input.control {
                InputControl::Symbol => "EXCHANGE:SYMBOL",
                InputControl::Session => "0930-1600",
                _ => title,
            };
            let mut edit = crate::ui::kit::TextEdit::singleline(&mut text)
                .hint_text(hint)
                .desired_width(140.0)
                .margin(Margin::symmetric(6, 4));
            if invalid {
                edit = edit.text_color(theme::LOSS);
            }
            let response = ui.add(edit);
            crate::ui::kit::focus::left_by_escape(&response);
            if invalid {
                response.clone().on_hover_text(
                    tr!("Not a session. Write it as 0930-1600, with days after a colon (0930-1600:23456) or 24x7."),
                );
            }
            response.changed().then_some(InputValue::String(text))
        }
        (_, InputValue::Color(value)) => crate::ui::kit::color_well(
            ui,
            vec2(44.0, 24.0),
            title,
            color_from_rgba(*value),
            egui::color_picker::Alpha::OnlyBlend,
        )
        .map(|color| InputValue::Color(rgba_from_color(color))),
        (_, InputValue::Source(value)) => {
            let names = SOURCES;
            let labels: Vec<String> = names.iter().map(|name| capitalized(name)).collect();
            let width = picker_width(ui, &labels);
            let selected = names.iter().position(|name| name == value).unwrap_or(3);
            crate::ui::kit::menu_picker(ui, width, &labels, selected, true)
                .map(|index| InputValue::Source(names[index].to_owned()))
        }
    }
}

/// The sources `input.source` offers: the bar's prices and their averages, and the volume.
const SOURCES: [&str; 9] = [
    "open", "high", "low", "close", "hl2", "hlc3", "ohlc4", "hlcc4", "volume",
];

/// The timeframes `input.timeframe` offers when the script lists none, as Pine writes them and as
/// they read; the empty string is the chart's own.
fn timeframes() -> Vec<(&'static str, String)> {
    vec![
        ("", tr_c!("input timeframe", "Chart").to_owned()),
        ("1", tr_n!(1, "{count} minute", "{count} minutes")),
        ("3", tr_n!(3, "{count} minute", "{count} minutes")),
        ("5", tr_n!(5, "{count} minute", "{count} minutes")),
        ("15", tr_n!(15, "{count} minute", "{count} minutes")),
        ("30", tr_n!(30, "{count} minute", "{count} minutes")),
        ("45", tr_n!(45, "{count} minute", "{count} minutes")),
        ("60", tr_n!(1, "{count} hour", "{count} hours")),
        ("120", tr_n!(2, "{count} hour", "{count} hours")),
        ("180", tr_n!(3, "{count} hour", "{count} hours")),
        ("240", tr_n!(4, "{count} hour", "{count} hours")),
        ("1D", tr_n!(1, "{count} day", "{count} days")),
        ("1W", tr_n!(1, "{count} week", "{count} weeks")),
        ("1M", tr_n!(1, "{count} month", "{count} months")),
        ("3M", tr_n!(3, "{count} month", "{count} months")),
    ]
}

/// Whether a session input holds a session Pine can read (an empty one is the chart's own).
fn session_is_valid(text: &str) -> bool {
    text.is_empty() || degenview_pine::time::trading_session::TradingSession::parse(text).is_some()
}

/// `labels`, plus `current` when it matches none of them, so the picker has something to show.
fn labels_with_current(labels: &[String], selected: Option<usize>, current: &str) -> Vec<String> {
    let mut shown = labels.to_vec();
    if selected.is_none() {
        shown.push(current.to_owned());
    }
    shown
}

/// A `.menu` picker's natural width: its widest choice, the chevrons and the padding.
fn picker_width(ui: &Ui, labels: &[String]) -> f32 {
    let widest = labels
        .iter()
        .map(|label| {
            crate::ui::kit::galley(
                ui,
                label,
                crate::ui::kit::size::BODY,
                crate::ui::kit::REGULAR,
                theme::text_primary(),
                f32::INFINITY,
            )
            .size()
            .x
        })
        .fold(0.0, f32::max);
    (widest + 40.0).max(72.0)
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// How far one arrow press moves a number: a step, ten steps with ⇧, a tenth of a step with ⌥.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stride {
    Fine,
    Normal,
    Coarse,
}

impl Stride {
    fn from_modifiers(modifiers: egui::Modifiers) -> Self {
        if modifiers.shift {
            Self::Coarse
        } else if modifiers.alt {
            Self::Fine
        } else {
            Self::Normal
        }
    }
}

/// What a numeric input (integer or float) knows about its own values; [`number_field`] drives
/// the editing around it.
trait NumberKind {
    type Value: Copy + PartialEq;

    fn format(&self, value: Self::Value) -> String;
    /// The number a buffer holds, or `None` when it is not one.
    fn parse(&self, text: &str) -> Option<Self::Value>;
    fn contains(&self, value: Self::Value) -> bool;
    fn clamp(&self, value: Self::Value) -> Self::Value;
    /// `value` moved one `stride` in `direction`, within the limits.
    fn nudge(&self, value: Self::Value, direction: Direction, stride: Stride) -> Self::Value;
    /// The tooltip for a field with declared limits.
    fn hint(&self) -> Option<String>;
}

/// What an integer input accepts: its declared `minval`/`maxval` (open when absent) and the step
/// of its arrows.
struct IntBounds {
    min: Option<i64>,
    max: Option<i64>,
    step: i64,
}

impl IntBounds {
    fn of(input: &InputDefinition) -> Self {
        Self {
            min: input.min_value.map(|v| v as i64),
            max: input.max_value.map(|v| v as i64),
            step: input.step.map_or(1, |s| (s as i64).max(1)),
        }
    }
}

impl NumberKind for IntBounds {
    type Value = i64;

    fn format(&self, value: i64) -> String {
        value.to_string()
    }

    fn parse(&self, text: &str) -> Option<i64> {
        parse_int(text)
    }

    fn contains(&self, value: i64) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }

    fn clamp(&self, value: i64) -> i64 {
        value.clamp(self.min.unwrap_or(i64::MIN), self.max.unwrap_or(i64::MAX))
    }

    /// A whole number has no finer step than one, so `Fine` moves like `Normal`.
    fn nudge(&self, value: i64, direction: Direction, stride: Stride) -> i64 {
        let step = match stride {
            Stride::Coarse => self.step.saturating_mul(10),
            Stride::Normal | Stride::Fine => self.step,
        };
        let moved = match direction {
            Direction::Up => value.saturating_add(step),
            Direction::Down => value.saturating_sub(step),
        };
        self.clamp(moved)
    }

    fn hint(&self) -> Option<String> {
        limits_hint(self.min, self.max)
    }
}

/// What a float input accepts: its declared `minval`/`maxval` (open when absent) and the step of
/// its arrows — the declared `step`, else one unit of the default's last decimal place (1 for a
/// whole default, as Pine does).
struct FloatBounds {
    min: Option<f64>,
    max: Option<f64>,
    step: f64,
}

/// Decimals beyond this are float noise, not something a person types.
const MAX_PLACES: usize = 10;

impl FloatBounds {
    fn of(input: &InputDefinition) -> Self {
        let step = input
            .step
            .filter(|step| step.is_finite() && *step > 0.0)
            .unwrap_or_else(|| match &input.default_value {
                InputValue::Float(default) => 10f64.powi(-(places_of(*default) as i32)),
                _ => 1.0,
            });
        Self {
            min: input.min_value,
            max: input.max_value,
            step,
        }
    }
}

impl NumberKind for FloatBounds {
    type Value = f64;

    /// Always with a decimal part (`2.0`, not `2`), so a float reads as one beside an integer, and
    /// with at least as many places as the step needs so stepping keeps one format (`2.00 → 2.05`).
    /// Digits the value really has are never cut.
    fn format(&self, value: f64) -> String {
        let have = trim_float(value)
            .split_once('.')
            .map_or(0, |(_, fraction)| fraction.len());
        let places = have.max(places_of(self.step)).max(1);
        format!("{value:.places$}")
    }

    fn parse(&self, text: &str) -> Option<f64> {
        parse_float(text)
    }

    fn contains(&self, value: f64) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }

    fn clamp(&self, value: f64) -> f64 {
        let value = self.min.map_or(value, |min| value.max(min));
        self.max.map_or(value, |max| value.min(max))
    }

    /// Moves by the step relative to `value` (a typed 2.37 stays off the step's grid), rounded to
    /// the finer of the two decimal resolutions so `0.1 + 0.2` reads `0.3`.
    fn nudge(&self, value: f64, direction: Direction, stride: Stride) -> f64 {
        let (factor, extra_places) = match stride {
            Stride::Fine => (0.1, 1),
            Stride::Normal => (1.0, 0),
            Stride::Coarse => (10.0, 0),
        };
        let step_places = (places_of(self.step) + extra_places).min(MAX_PLACES);
        let amount = round_to(self.step * factor, step_places);
        let moved = match direction {
            Direction::Up => value + amount,
            Direction::Down => value - amount,
        };
        self.clamp(round_to(moved, step_places.max(places_of(value))))
    }

    fn hint(&self) -> Option<String> {
        limits_hint(self.min.map(trim_float), self.max.map(trim_float))
    }
}

/// "2 to 200", "2 or more", "200 or less": a limits tooltip for whatever formats as text.
fn limits_hint<T: std::fmt::Display>(min: Option<T>, max: Option<T>) -> Option<String> {
    match (min, max) {
        (Some(min), Some(max)) => Some(tr!("{min} to {max}", min = min, max = max)),
        (Some(min), None) => Some(tr!("{min} or more", min = min)),
        (None, Some(max)) => Some(tr!("{max} or less", max = max)),
        (None, None) => None,
    }
}

/// A whole number typed into an integer field: optional sign, digits, and `20.0` style text for
/// a whole value. Anything else (empty, `1.5`, `abc`) is not a number.
fn parse_int(text: &str) -> Option<i64> {
    let text = text.trim();
    text.parse::<i64>().ok().or_else(|| {
        let parsed = text.parse::<f64>().ok()?;
        (parsed.is_finite() && parsed.fract() == 0.0 && parsed.abs() < 9.0e15)
            .then_some(parsed as i64)
    })
}

/// A decimal number typed into a float field; a comma works as the decimal point. Not a number
/// when empty, malformed, or infinite.
fn parse_float(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|parsed| parsed.is_finite())
}

/// Decimal places in `value`'s shortest text (`0.25` → 2, `3.0` → 0), capped at [`MAX_PLACES`].
fn places_of(value: f64) -> usize {
    format!("{value}")
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
        .min(MAX_PLACES)
}

fn round_to(value: f64, places: usize) -> f64 {
    let scale = 10f64.powi(places as i32);
    (value * scale).round() / scale
}

/// The arrow key (↑/↓) pressed this frame and how far it moves: one step, ten with ⇧, a tenth
/// with ⌥. The key is consumed so the text field does not also act on it.
fn arrow_key(ui: &Ui) -> Option<(Direction, Stride)> {
    use egui::{Key, Modifiers};
    ui.input_mut(|input| {
        // Most specific first: a plain `NONE` pattern also matches while ⇧ or ⌥ is held.
        for (modifiers, stride) in [
            (Modifiers::SHIFT, Stride::Coarse),
            (Modifiers::ALT, Stride::Fine),
            (Modifiers::NONE, Stride::Normal),
        ] {
            if input.consume_key(modifiers, Key::ArrowUp) {
                return Some((Direction::Up, stride));
            }
            if input.consume_key(modifiers, Key::ArrowDown) {
                return Some((Direction::Down, stride));
            }
        }
        None
    })
}

fn number_well_wanted_width(ui: &Ui, text: &str) -> f32 {
    let number = crate::ui::kit::galley(
        ui,
        text,
        crate::ui::kit::size::BODY,
        crate::ui::kit::REGULAR,
        theme::text_primary(),
        f32::INFINITY,
    );
    NUMBER_WELL_WIDTH.max(number.size().x.ceil() + 2.0 * NUMBER_WELL_INSET + 2.0)
}

/// The numeric text field shared by the integer and float inputs: right-aligned digits in a
/// rounded well as tall as the stepper, ringed in the accent while focused and in red when
/// `invalid`.
fn number_well(ui: &mut Ui, edit_id: Id, text: &mut String, invalid: bool) -> egui::Response {
    let well = ui.painter().add(egui::Shape::Noop);
    // A long number (a price picked off a chart) widens the well rather than being cut, as far
    // as the row has room; past that the field scrolls within it.
    let wanted = number_well_wanted_width(ui, text);
    // Drawn first in a right-to-left row, so already spent; after the well otherwise.
    let stepper_reserve = if ui.layout().main_dir() == egui::Direction::RightToLeft {
        0.0
    } else {
        ui.spacing().item_spacing.x + crate::ui::kit::STEPPER_SIZE.x
    };
    let room = (ui.available_width() - stepper_reserve).max(NUMBER_WELL_WIDTH);
    let width = wanted.min(room);
    let (rect, area) =
        ui.allocate_exact_size(vec2(width, NUMBER_WELL_HEIGHT), egui::Sense::click());
    // The text is inset by hand: egui does not apply a margin to right-aligned text. Place it in
    // an unallocated child UI so its inset rect does not pull the parent row's cursor back inside
    // the well.
    let inner = rect.shrink2(vec2(NUMBER_WELL_INSET, 0.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    let response = child.add(
        crate::ui::kit::TextEdit::singleline(text)
            .id(edit_id)
            .frame(egui::Frame::NONE)
            .font(FontId::proportional(crate::ui::kit::size::BODY))
            .text_color(theme::text_primary())
            .align(egui::Align2::RIGHT_CENTER)
            .desired_width(inner.width())
            .min_size(inner.size())
            .margin(Margin::symmetric(0, 3)),
    );
    // The padding is part of the field: a click there focuses it too.
    if area.clicked() && !response.has_focus() {
        response.request_focus();
    }
    area.on_hover_cursor(egui::CursorIcon::Text);
    let hovered = response.hovered() || ui.rect_contains_pointer(rect);
    let ring = if invalid {
        theme::with_alpha(crate::ui::kit::RED, 0.7)
    } else if response.has_focus() {
        theme::with_alpha(theme::text_secondary(), 0.7)
    } else {
        theme::ink(if hovered { 40 } else { 30 })
    };
    ui.painter().set(
        well,
        egui::epaint::RectShape::new(
            rect,
            6.0,
            theme::quaternary(0.45),
            egui::Stroke::new(1.0, ring),
            egui::StrokeKind::Inside,
        ),
    );
    response
}

/// The stepper's height, so the field and its arrows line up; wide enough for six digits, and
/// the least width of the well.
const NUMBER_WELL_HEIGHT: f32 = 22.0;
const NUMBER_WELL_WIDTH: f32 = 68.0;
const NUMBER_WELL_INSET: f32 = 9.0;

/// A numeric input: a typed field with the macOS stepper beside it.
///
/// The field edits a buffer (kept only while it has focus) and commits on Return or when it
/// loses focus, clamped to the input's limits; Escape drops the edit, and ↑/↓ (⇧ for ten steps,
/// ⌥ for a tenth) move the value as the stepper does. A buffer that is not a number, or lies
/// outside the limits, rings the field red until it is fixed.
fn number_field<K: NumberKind>(
    ui: &mut Ui,
    kind: &K,
    id: Id,
    title: &str,
    value: K::Value,
) -> Option<K::Value> {
    let edit_id = id.with("edit");
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
    ui.spacing_mut().item_spacing.x = 6.0;

    let step = |ui: &mut Ui| {
        crate::ui::kit::stepper_arrows(ui, id.with("stepper"))
            .map(|direction| {
                let stride = ui.input(|input| Stride::from_modifiers(input.modifiers));
                kind.nudge(value, direction, stride)
            })
            .filter(|next| *next != value)
    };

    // Keep the stepper to the right of the well in both layout directions: right-to-left draws
    // the stepper first, left-to-right draws the well first.
    let mut result = if rtl { step(ui) } else { None };

    let editing = ui.memory(|memory| memory.has_focus(edit_id));
    let mut text = ui
        .data_mut(|data| data.get_temp::<String>(id))
        .unwrap_or_else(|| kind.format(value));
    if editing && let Some((direction, stride)) = arrow_key(ui) {
        let next = kind.nudge(kind.parse(&text).unwrap_or(value), direction, stride);
        text = kind.format(next);
        if next != value {
            result = Some(next);
        }
    }
    let invalid = editing
        && kind
            .parse(&text)
            .is_none_or(|parsed| !kind.contains(parsed));

    let response = number_well(ui, edit_id, &mut text, invalid);
    let response = crate::ui::accessibility::label(response, title);
    if let Some(hint) = kind.hint() {
        response.clone().on_hover_text(hint);
    }
    if !rtl && let Some(stepped) = step(ui) {
        result = Some(stepped);
    }

    if response.gained_focus() && ui.input(|input| input.key_pressed(egui::Key::Tab)) {
        // Tabbing in selects the whole number, as a native field does.
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
            let end = egui::text::CCursor::new(text.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    end,
                )));
            state.store(ui.ctx(), edit_id);
        }
    }
    let cancelled = crate::ui::kit::focus::left_by_escape(&response);
    if response.lost_focus()
        && !cancelled
        && result.is_none()
        && let Some(parsed) = kind.parse(&text)
    {
        let next = kind.clamp(parsed);
        if next != value {
            result = Some(next);
        }
    }
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    } else {
        ui.data_mut(|data| data.remove::<String>(id));
    }
    result
}

/// The id of an input's field, its own in each form that draws it: the drawer's Inputs tab and a
/// script's popover show the same inputs at once, and a shared id would type into both.
fn field_id(ui: &Ui, kind: &str, input: &InputDefinition) -> Id {
    ui.scope_id().with((kind, &input.id))
}

fn int_field(ui: &mut Ui, input: &InputDefinition, title: &str, value: i64) -> Option<InputValue> {
    let id = field_id(ui, "input-int", input);
    number_field(ui, &IntBounds::of(input), id, title, value).map(InputValue::Int)
}

fn float_field(
    ui: &mut Ui,
    input: &InputDefinition,
    title: &str,
    value: f64,
) -> Option<InputValue> {
    let id = field_id(ui, "input-float", input);
    number_field(ui, &FloatBounds::of(input), id, title, value).map(InputValue::Float)
}

fn trim_float(value: f64) -> String {
    let text = format!("{value}");
    text
}

// MARK: Time input

/// `2024-03-09 14:30` in the chart's time zone: what the time axis and a point's tag read.
pub fn format_time(ms: i64) -> String {
    let secs = (ms + crate::model::timezone::effective_offset_secs(ms) * 1000).div_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

pub fn parse_time(text: &str) -> Option<i64> {
    let (date, time) = text
        .trim()
        .split_once(' ')
        .unwrap_or((text.trim(), "00:00"));
    let mut d = date.split('-');
    let (y, m, day) = (
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
    );
    let mut t = time.split(':');
    let (h, min) = (
        t.next()?.parse::<i64>().ok()?,
        t.next()?.parse::<i64>().ok()?,
    );
    if !(1..=12).contains(&m)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&h)
        || !(0..60).contains(&min)
    {
        return None;
    }
    let local_ms = (days_from_civil(y, m, day) * 86_400 + h * 3600 + min * 60) * 1000;
    let offset = |at: i64| crate::model::timezone::effective_offset_secs(at) * 1000;
    // The offset in force at the instant meant, not at the wall time read as UTC: they differ
    // within hours of a daylight saving change.
    Some(local_ms - offset(local_ms - offset(local_ms)))
}

fn time_field(ui: &mut Ui, input: &InputDefinition, ms: i64) -> Option<InputValue> {
    let id = field_id(ui, "input-time", input);
    let mut text = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| format_time(ms));
    let response = ui.add(
        crate::ui::kit::TextEdit::singleline(&mut text)
            .id(id.with("edit"))
            .desired_width(130.0)
            .hint_text("YYYY-MM-DD HH:MM")
            .margin(Margin::symmetric(6, 4)),
    );
    crate::ui::kit::focus::left_by_escape(&response);
    let mut result = None;
    if response.changed()
        && let Some(parsed) = parse_time(&text)
    {
        result = Some(InputValue::Int(parsed));
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_field_reads_and_writes_the_charts_time_zone() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        with_timezone(ChartTimezone::Tokyo, || {
            assert_eq!(format_time(0), "1970-01-01 09:00");
            assert_eq!(parse_time("1970-01-01 09:00"), Some(0));
        });
        with_timezone(ChartTimezone::NewYork, || {
            // Either side of the change to daylight saving time.
            for text in ["2026-03-08 01:30", "2026-03-08 03:30", "2026-07-01 12:00"] {
                let ms = parse_time(text).expect(text);
                assert_eq!(format_time(ms), text);
            }
        });
    }

    fn def(id: &str, kind: ValueType, default: InputValue, group: Option<&str>) -> InputDefinition {
        InputDefinition {
            id: id.into(),
            kind,
            control: InputControl::Standard,
            default_value: default,
            title: None,
            tooltip: None,
            group: group.map(str::to_owned),
            inline: None,
            confirm: false,
            min_value: None,
            max_value: None,
            step: None,
            options: None,
            option_titles: None,
            display: degenview_pine::outputs::DISPLAY_ALL,
            active: None,
        }
    }

    #[test]
    fn sections_keep_first_appearance_order_and_an_ungrouped_input_joins_the_latest_group() {
        let inputs = [
            def("a", ValueType::Int, InputValue::Int(1), Some("B")),
            def("b", ValueType::Int, InputValue::Int(1), None),
            def("c", ValueType::Int, InputValue::Int(1), Some("B")),
            def("d", ValueType::Int, InputValue::Int(1), Some("A")),
        ];
        assert_eq!(
            layout(&inputs),
            vec![
                (Some("B"), vec![vec!["a"], vec!["c"], vec!["b"]]),
                (Some("A"), vec![vec!["d"]]),
            ]
        );
    }

    #[test]
    fn option_titles_fall_back_to_the_value_and_long_titles_cap_the_menu() {
        let mut input = def("m", ValueType::String, InputValue::String("a".into()), None);
        input.options = Some(vec![
            InputValue::String("a".into()),
            InputValue::String("b".into()),
        ]);
        input.option_titles = Some(vec!["Alpha".into()]);
        assert_eq!(
            option_titles(&input),
            [("a".into(), "Alpha".into()), ("b".into(), "b".into())]
        );
        assert_eq!(menu_width(&["short".into()]), None);
        assert_eq!(menu_width(&["x".repeat(21)]), Some(95.0));
    }

    #[test]
    fn the_cache_round_trips_and_forgets_empty_maps() {
        let dir = std::env::temp_dir().join(format!("degenview-inputs-{}", std::process::id()));
        let path = dir.join("script_preview_inputs.json");
        let mut store = InputsStore::open(Some(path.clone()));
        let mut values = InputValues::new();
        values.insert("len".into(), InputValue::Int(30));
        values.insert("c".into(), InputValue::Color(0xff00_00ff));
        store.set_inputs("s1", &values);
        assert_eq!(InputsStore::open(Some(path.clone())).inputs("s1"), values);
        store.set_inputs("s1", &InputValues::new());
        assert!(InputsStore::open(Some(path)).inputs("s1").is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn swift_inputs_are_read_and_never_replace_existing_values() {
        let json = br#"{"A":{"colorCandles":{"bool":{"_0":true}},"n":{"int":{"_0":3}},
            "x":{"float":{"_0":1.5}},"p":{"string":{"_0":"Top left"}},"c":{"color":{"_0":255}},
            "s":{"source":{"_0":"close"}},"odd":{"matrix":{"_0":1}}},"B":{"k":{"int":{"_0":1}}}}"#;
        let parsed = parse_swift_inputs(json);
        let a = &parsed["A"];
        assert_eq!(a.len(), 6, "the unknown case is skipped");
        assert_eq!(a["colorCandles"], InputValue::Bool(true));
        assert_eq!(a["x"], InputValue::Float(1.5));
        assert_eq!(a["c"], InputValue::Color(255));
        assert!(parse_swift_inputs(b"not json").is_empty());

        let mut store = InputsStore::open(None);
        let mut own = InputValues::new();
        own.insert("k".into(), InputValue::Int(9));
        store.set_inputs("B", &own);
        let added = store.import_missing(parsed);
        assert_eq!(added, 1);
        assert_eq!(store.inputs("B"), own, "an existing entry stays");
        assert_eq!(store.inputs("A").len(), 6);
    }

    #[test]
    fn typed_integers_parse_whole_numbers_only() {
        assert_eq!(parse_int("14"), Some(14));
        assert_eq!(parse_int("  -3 "), Some(-3));
        assert_eq!(parse_int("+7"), Some(7));
        assert_eq!(parse_int("20.0"), Some(20));
        assert_eq!(parse_int("1.5"), None);
        assert_eq!(parse_int(""), None);
        assert_eq!(parse_int("-"), None);
        assert_eq!(parse_int("abc"), None);
        assert_eq!(parse_int("NaN"), None);
        assert_eq!(parse_int("1e30"), None);
    }

    #[test]
    fn integer_bounds_clamp_to_the_declared_limits_only() {
        let mut input = def("len", ValueType::Int, InputValue::Int(14), None);
        let open = IntBounds::of(&input);
        assert_eq!(
            open.clamp(1_000_000),
            1_000_000,
            "undeclared limits are open"
        );
        assert_eq!(open.clamp(-40), -40);
        assert_eq!(open.hint(), None);
        assert_eq!(open.step, 1);

        input.min_value = Some(2.0);
        input.max_value = Some(200.0);
        input.step = Some(5.0);
        let bounded = IntBounds::of(&input);
        assert_eq!(bounded.clamp(0), 2);
        assert_eq!(bounded.clamp(999), 200);
        assert!(bounded.contains(2) && bounded.contains(200) && !bounded.contains(201));
        assert_eq!(bounded.hint().as_deref(), Some("2 to 200"));
        assert_eq!(bounded.step, 5);
    }

    fn float_input(default: f64, min: Option<f64>, step: Option<f64>) -> InputDefinition {
        let mut input = def("mult", ValueType::Float, InputValue::Float(default), None);
        input.min_value = min;
        input.step = step;
        input
    }

    #[test]
    fn typed_floats_take_a_comma_and_reject_non_numbers() {
        assert_eq!(parse_float("2.75"), Some(2.75));
        assert_eq!(parse_float(" 2,75 "), Some(2.75));
        assert_eq!(parse_float("-0.5"), Some(-0.5));
        assert_eq!(parse_float("3"), Some(3.0));
        for bad in ["", "-", "abc", "NaN", "inf", "-infinity", "1.2.3"] {
            assert_eq!(parse_float(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_float_steps_by_its_declared_step_else_its_default_s_last_decimal() {
        let step = |default, declared| FloatBounds::of(&float_input(default, None, declared)).step;
        assert_eq!(step(2.0, Some(0.5)), 0.5, "declared wins");
        assert_eq!(step(0.5, None), 0.1);
        assert_eq!(step(0.05, None), 0.01);
        assert_eq!(step(2.0, None), 1.0, "a whole default steps by Pine's 1");
        assert_eq!(step(2.0, Some(0.0)), 1.0, "a non-positive step is ignored");
        assert_eq!(step(2.0, Some(f64::NAN)), 1.0);
    }

    #[test]
    fn float_arrows_do_not_drift_and_move_relative_to_the_value() {
        let bounds = FloatBounds::of(&float_input(0.1, None, None));
        let up = |value| bounds.nudge(value, Direction::Up, Stride::Normal);
        assert_eq!(up(0.2), 0.3, "0.1 + 0.2 style drift is rounded away");
        assert_eq!(up(0.7), 0.8);
        assert_eq!(bounds.nudge(0.3, Direction::Down, Stride::Normal), 0.2);
        assert_eq!(bounds.nudge(0.3, Direction::Up, Stride::Coarse), 1.3);
        assert_eq!(bounds.nudge(0.3, Direction::Up, Stride::Fine), 0.31);

        // A typed value off the step's grid is moved by the step, not snapped to the grid.
        let half = FloatBounds::of(&float_input(2.0, None, Some(0.5)));
        assert_eq!(half.nudge(2.37, Direction::Up, Stride::Normal), 2.87);
        // The finer of the two resolutions is kept.
        assert_eq!(half.nudge(2.375, Direction::Up, Stride::Normal), 2.875);
    }

    #[test]
    fn a_float_always_shows_a_decimal_part_and_the_steps_places() {
        let shown =
            |value, default, step| FloatBounds::of(&float_input(default, None, step)).format(value);
        assert_eq!(shown(2.0, 2.0, Some(0.1)), "2.0");
        assert_eq!(shown(2.0, 2.0, None), "2.0", "whole default, step 1");
        assert_eq!(shown(2.5, 2.0, Some(0.5)), "2.5");
        assert_eq!(shown(2.0, 2.0, Some(0.05)), "2.00");
        assert_eq!(shown(2.1, 2.0, Some(0.05)), "2.10");
        assert_eq!(
            shown(0.125, 2.0, Some(0.1)),
            "0.125",
            "digits are never cut"
        );
        assert_eq!(shown(-3.0, 2.0, Some(0.1)), "-3.0");
        assert_eq!(shown(0.0, 0.5, None), "0.0");
        assert_eq!(shown(1.0e-12, 2.0, None), "0.000000000001");
        // What is shown reads back as the same number.
        let bounds = FloatBounds::of(&float_input(2.0, None, Some(0.05)));
        for value in [2.0, 2.05, -0.5, 0.125, 1234.5] {
            assert_eq!(bounds.parse(&bounds.format(value)), Some(value));
        }
    }

    #[test]
    fn float_limits_clamp_and_the_arrows_stop_at_them() {
        let mut input = float_input(2.0, Some(0.5), Some(0.5));
        input.max_value = Some(4.0);
        let bounds = FloatBounds::of(&input);
        assert_eq!(bounds.nudge(0.5, Direction::Down, Stride::Normal), 0.5);
        assert_eq!(bounds.nudge(4.0, Direction::Up, Stride::Normal), 4.0);
        assert_eq!(bounds.nudge(3.0, Direction::Up, Stride::Coarse), 4.0);
        assert!(bounds.contains(0.5) && bounds.contains(4.0) && !bounds.contains(4.1));
        assert_eq!(bounds.clamp(0.1), 0.5);
        assert_eq!(bounds.hint().as_deref(), Some("0.5 to 4"));
        assert_eq!(FloatBounds::of(&float_input(2.0, None, None)).hint(), None);
    }

    #[test]
    fn integer_arrows_scale_with_the_stride() {
        let mut input = def("len", ValueType::Int, InputValue::Int(14), None);
        input.min_value = Some(1.0);
        input.step = Some(2.0);
        let bounds = IntBounds::of(&input);
        assert_eq!(bounds.nudge(14, Direction::Up, Stride::Normal), 16);
        assert_eq!(bounds.nudge(14, Direction::Up, Stride::Coarse), 34);
        assert_eq!(
            bounds.nudge(14, Direction::Up, Stride::Fine),
            16,
            "no finer than a step"
        );
        assert_eq!(
            bounds.nudge(3, Direction::Down, Stride::Coarse),
            1,
            "clamped to minval"
        );
        assert_eq!(
            bounds.nudge(i64::MAX, Direction::Up, Stride::Coarse),
            i64::MAX
        );
    }

    #[test]
    fn time_text_round_trips() {
        let ms = parse_time("2024-03-09 14:30").unwrap();
        assert_eq!(format_time(ms), "2024-03-09 14:30");
        assert_eq!(parse_time("1970-01-01 00:00"), Some(0));
        assert_eq!(parse_time("2024-13-01 00:00"), None);
        assert_eq!(parse_time("nonsense"), None);
    }

    #[test]
    fn rgba_converts_both_ways() {
        // Opaque colours round-trip exactly; translucent ones lose at most a unit to premultiplying.
        assert_eq!(
            rgba_from_color(color_from_rgba(0x11_22_33_ff)),
            0x11_22_33_ff
        );
        let c = color_from_rgba(0x11_22_33_80);
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        assert_eq!(a, 0x80);
        assert!(r.abs_diff(0x11) <= 1 && g.abs_diff(0x22) <= 1 && b.abs_diff(0x33) <= 1);
    }

    #[test]
    fn a_session_input_is_valid_when_pine_can_read_it() {
        for text in ["", "0930-1600", "0930-1600:23456", "24x7", "1800-0600"] {
            assert!(session_is_valid(text), "{text}");
        }
        for text in ["nine to five", "0930", "2500-1600", "0930-1600:9"] {
            assert!(!session_is_valid(text), "{text}");
        }
    }

    #[test]
    fn the_standard_timeframes_are_pine_strings_and_none_repeats() {
        let mut stored: Vec<&str> = timeframes().iter().map(|(stored, _)| *stored).collect();
        for text in &stored {
            assert!(
                text.is_empty() || degenview_pine::time::seconds_of_timeframe(text).is_some(),
                "{text}"
            );
        }
        let count = stored.len();
        stored.sort_unstable();
        stored.dedup();
        assert_eq!(stored.len(), count);
        // The chart's own is first, so it is what an empty value shows.
        assert_eq!(timeframes()[0], ("", "Chart".to_owned()));
    }

    #[test]
    fn every_source_input_offers_resolves_as_a_series() {
        for name in SOURCES {
            assert!(
                degenview_pine::check::builtin_types::identifier(name)
                    .kind()
                    .is_some(),
                "{name}"
            );
        }
    }

    fn string_input(control: InputControl, default: &str) -> InputDefinition {
        InputDefinition {
            control,
            ..def(
                "s",
                ValueType::String,
                InputValue::String(default.into()),
                None,
            )
        }
    }

    /// Draws `schema` on a headless frame and returns the edits it asked for (none, with no user).
    fn drawn(schema: &InputSchema) -> usize {
        let ctx = egui::Context::default();
        let mut edits = 0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            edits = show(ui, schema, &InputValues::default()).len();
        });
        output.textures_delta.clear();
        edits
    }

    #[test]
    fn every_kind_of_input_draws() {
        let schema = InputSchema {
            inputs: vec![
                string_input(InputControl::Symbol, "BINANCE:BTCUSDT"),
                string_input(InputControl::Timeframe, "60"),
                string_input(InputControl::Timeframe, "7"),
                string_input(InputControl::Session, "0930-1600"),
                string_input(InputControl::Session, "garbage"),
                string_input(InputControl::TextArea, "line one\nline two"),
                InputDefinition {
                    control: InputControl::Price,
                    ..def("p", ValueType::Float, InputValue::Float(1.5), None)
                },
                def(
                    "src",
                    ValueType::Float,
                    InputValue::Source("hl2".into()),
                    None,
                ),
            ],
        };
        assert_eq!(drawn(&schema), 0, "nobody touched anything");
    }

    /// Clicks where a card's switch sits (its right end, mid-height) and returns the edits asked for.
    fn clicked_switch(schema: &InputSchema, values: &InputValues) -> Vec<InputEdit> {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(480.0, 200.0));
        let frame = |events: Vec<egui::Event>, edits: &mut Vec<InputEdit>| {
            let mut used = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                *edits = cards(ui, schema, values, false, |_| true);
                used = ui.min_rect();
            });
            output.textures_delta.clear();
            used
        };
        let mut ignored = Vec::new();
        let card_rect = frame(Vec::new(), &mut ignored);
        let at = egui::pos2(card_rect.right() - 14.0 - 18.0, card_rect.center().y);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at)], &mut ignored);
        frame(vec![button(true)], &mut ignored);
        let mut edits = Vec::new();
        frame(vec![button(false)], &mut edits);
        edits
    }

    #[test]
    fn a_greyed_out_input_cannot_be_changed_and_an_active_one_can() {
        let switch = |active: Option<degenview_pine::syntax::ast::Expression>| InputSchema {
            inputs: vec![InputDefinition {
                active,
                ..def("flag", ValueType::Bool, InputValue::Bool(true), None)
            }],
        };
        let locked = degenview_pine::syntax::ast::Expression::Literal(
            degenview_pine::syntax::ast::Literal::Bool(false),
            degenview_pine::syntax::token::SourceRange::ZERO,
        );
        let values = InputValues::default();
        assert_eq!(
            clicked_switch(&switch(None), &values),
            vec![InputEdit::Set("flag".into(), InputValue::Bool(false))],
            "the click lands on the switch"
        );
        assert_eq!(
            clicked_switch(&switch(Some(locked)), &values),
            Vec::<InputEdit>::new(),
            "the same click on a greyed-out input changes nothing"
        );
    }

    /// A field that takes what is typed as it is typed still keeps Esc from the popover around
    /// it, which would otherwise close and drop every edit in it.
    #[test]
    fn escape_out_of_a_text_or_time_field_goes_no_further() {
        for (kind, control, value) in [
            (
                ValueType::String,
                InputControl::Standard,
                InputValue::String("a".into()),
            ),
            (
                ValueType::String,
                InputControl::Symbol,
                InputValue::String("A:B".into()),
            ),
            (
                ValueType::String,
                InputControl::TextArea,
                InputValue::String("a".into()),
            ),
            (ValueType::Time, InputControl::Standard, InputValue::Int(0)),
        ] {
            let input = InputDefinition {
                control,
                ..def("field", kind, value.clone(), None)
            };
            let left_over = crate::ui::kit::focus::testing::tab_then_escape(|ui| {
                super::control(ui, &input, "Field", &value);
            });
            assert!(!left_over, "{control:?} {kind:?}");
        }
    }

    /// The id of the field of `input` in a form drawn under `form` in any context's root `Ui`.
    fn edit_id(input: &InputDefinition, form: Option<&str>) -> Id {
        let mut edit = None;
        let mut output = egui::Context::default().run_ui(Default::default(), |ui| {
            let mut find = |ui: &mut Ui| edit = Some(field_id(ui, "input-int", input).with("edit"));
            match form {
                Some(form) => drop(ui.push_id(form, find)),
                None => find(ui),
            }
        });
        output.textures_delta.clear();
        edit.expect("the frame ran")
    }

    fn type_then_press(typed: &str, key: egui::Key) -> (Vec<InputValue>, bool) {
        let input = def("len", ValueType::Int, InputValue::Int(14), None);
        let edit = edit_id(&input, None);
        crate::ui::kit::focus::testing::type_then_press(edit, Some(typed), key, |ui| {
            int_field(ui, &input, "Length", 14)
        })
    }

    #[test]
    fn a_number_typed_in_one_of_two_forms_is_not_typed_into_the_other() {
        let input = def("len", ValueType::Int, InputValue::Int(14), None);
        let (made, _) = crate::ui::kit::focus::testing::type_then_press(
            edit_id(&input, Some("popover")),
            Some("30"),
            egui::Key::Enter,
            |ui| {
                let mut entered = None;
                for form in ["popover", "tab"] {
                    ui.push_id(form, |ui| {
                        entered = entered.take().or(int_field(ui, &input, "Length", 14));
                    });
                }
                entered
            },
        );
        assert_eq!(made, [InputValue::Int(30)]);
    }

    #[test]
    fn return_keeps_a_typed_number_and_escape_drops_it() {
        let kept = type_then_press("30", egui::Key::Enter);
        assert_eq!(kept, (vec![InputValue::Int(30)], false));
        let dropped = type_then_press("30", egui::Key::Escape);
        assert_eq!(
            dropped,
            (Vec::new(), false),
            "and the field spends the press"
        );
    }

    fn inline_def(
        id: &str,
        title: Option<&str>,
        kind: ValueType,
        default: InputValue,
        group: Option<&str>,
        inline: Option<&str>,
    ) -> InputDefinition {
        InputDefinition {
            title: title.map(str::to_owned),
            inline: inline.map(str::to_owned),
            ..def(id, kind, default, group)
        }
    }

    #[test]
    fn inline_rows_combine_non_empty_keys_within_each_group_in_first_appearance_order() {
        let schema = InputSchema {
            inputs: vec![
                inline_def(
                    "show",
                    Some("MA 1"),
                    ValueType::Bool,
                    InputValue::Bool(true),
                    Some("G"),
                    Some("ma1"),
                ),
                inline_def(
                    "other",
                    Some("Other"),
                    ValueType::Int,
                    InputValue::Int(10),
                    Some("G"),
                    None,
                ),
                inline_def(
                    "len",
                    Some(""),
                    ValueType::Int,
                    InputValue::Int(20),
                    Some("G"),
                    Some("ma1"),
                ),
                inline_def(
                    "blank_a",
                    Some("A"),
                    ValueType::Int,
                    InputValue::Int(1),
                    Some("G"),
                    Some(""),
                ),
                inline_def(
                    "blank_b",
                    Some("B"),
                    ValueType::Int,
                    InputValue::Int(2),
                    Some("G"),
                    Some(""),
                ),
                inline_def(
                    "col",
                    Some(""),
                    ValueType::Color,
                    InputValue::Color(0x2962_ffff),
                    Some("G"),
                    Some("ma1"),
                ),
                inline_def(
                    "other_group",
                    Some("Other G"),
                    ValueType::Int,
                    InputValue::Int(5),
                    Some("H"),
                    Some("ma1"),
                ),
            ],
        };
        assert_eq!(
            layout(&schema.inputs),
            vec![
                (
                    Some("G"),
                    vec![
                        vec!["show", "len", "col"],
                        vec!["other"],
                        vec!["blank_a"],
                        vec!["blank_b"],
                    ]
                ),
                (Some("H"), vec![vec!["other_group"]]),
            ]
        );
    }

    /// What `sections` makes of `inputs`: each block's heading and the ids of its rows.
    fn layout(inputs: &[InputDefinition]) -> Vec<(Option<&str>, Vec<Vec<&str>>)> {
        sections(inputs, |_| true)
            .into_iter()
            .map(|section| {
                let rows = section
                    .rows
                    .into_iter()
                    .map(|row| row.into_iter().map(|input| input.id.as_str()).collect())
                    .collect();
                (section.title, rows)
            })
            .collect()
    }

    /// An int input of the given id, `group` and `inline` key.
    fn int_in(id: &str, group: Option<&str>, inline: Option<&str>) -> InputDefinition {
        inline_def(
            id,
            Some(id),
            ValueType::Int,
            InputValue::Int(0),
            group,
            inline,
        )
    }

    // The three scripts below were probed on TradingView on 2026-12-15 (its Inputs tab, ids as
    // the inputs' titles); the expected layouts are what it showed.

    #[test]
    fn inline_keys_join_rows_across_inputs_between_them_and_only_within_a_declared_group() {
        let g1 = Some("G1");
        let inputs = [
            int_in("a1", g1, Some("x")),
            int_in("b1", g1, None),
            int_in("c1", g1, Some("x")),
            int_in("d1", g1, Some("y")),
            int_in("e1", g1, Some("z")),
            int_in("f1", g1, Some("y")),
            int_in("a2", Some("G2"), Some("x")),
            int_in("b2", None, Some("x")),
            int_in("c2", None, Some("x")),
            int_in("e2", None, Some("")),
            int_in("f2", None, Some("")),
        ];
        assert_eq!(
            layout(&inputs),
            vec![
                (
                    Some("G1"),
                    vec![vec!["a1", "c1"], vec!["b1"], vec!["d1", "f1"], vec!["e1"]]
                ),
                (
                    Some("G2"),
                    vec![vec!["a2"], vec!["b2", "c2"], vec!["e2"], vec!["f2"]]
                ),
            ]
        );
    }

    #[test]
    fn a_group_met_again_joins_its_section_and_an_ungrouped_key_joins_across_sections() {
        let inputs = [
            int_in("u1", None, Some("x")),
            int_in("a1", Some("G1"), None),
            int_in("g2a", Some("G2"), None),
            int_in("a2", Some("G1"), None),
            int_in("u2", None, Some("x")),
            int_in("u3", None, None),
        ];
        assert_eq!(
            layout(&inputs),
            vec![
                (None, vec![vec!["u1", "u2"]]),
                (Some("G1"), vec![vec!["a1"], vec!["a2"]]),
                (Some("G2"), vec![vec!["g2a"], vec!["u3"]]),
            ]
        );
    }

    #[test]
    fn titles_and_keys_match_exactly_and_an_empty_group_is_no_group() {
        // Probed on TradingView on 2026-12-16: `G1` and `g1` are two sections, `X`, `x` and `x `
        // three keys, and `group = ""` is no group: C and D sit under `g1` with no heading of
        // their own.
        let inputs = [
            int_in("a", Some("G1"), None),
            int_in("b", Some("g1"), None),
            int_in("c", Some(""), None),
            int_in("d", None, None),
            int_in("e", Some("H"), Some("X")),
            int_in("f", Some("H"), Some("x")),
            int_in("g", Some("H"), Some("x ")),
        ];
        assert_eq!(
            layout(&inputs),
            vec![
                (Some("G1"), vec![vec!["a"]]),
                (Some("g1"), vec![vec!["b"], vec!["c"], vec!["d"]]),
                (Some("H"), vec![vec!["e"], vec!["f"], vec!["g"]]),
            ]
        );
    }

    #[test]
    fn what_is_left_out_does_not_move_the_inputs_that_stay() {
        // As the Confirm Inputs sheet lists only `confirm` inputs: the group that has none still
        // holds the ungrouped one after it.
        let mut confirmed = int_in("keep", None, None);
        confirmed.confirm = true;
        let inputs = [
            int_in("t0", None, None),
            int_in("a1", Some("G1"), None),
            confirmed,
            int_in("g2a", Some("G2"), None),
        ];
        let kept: Vec<_> = sections(&inputs, |input| input.confirm)
            .into_iter()
            .map(|section| {
                let rows: Vec<Vec<&str>> = section
                    .rows
                    .iter()
                    .map(|row| row.iter().map(|input| input.id.as_str()).collect())
                    .collect();
                (section.title, rows)
            })
            .collect();
        // Not at the top, where leaving G1 out would have put it.
        assert_eq!(kept, vec![(Some("G1"), vec![vec!["keep"]])]);
    }

    #[test]
    fn ungrouped_inputs_after_a_group_join_the_group_most_recently_started() {
        let inputs = [
            int_in("t0", None, None),
            int_in("a1", Some("G1"), None),
            int_in("u1", None, None),
            int_in("g2a", Some("G2"), None),
            int_in("u2", None, None),
            int_in("a2", Some("G1"), None),
            int_in("u3", None, Some("k")),
            int_in("u4", None, Some("k")),
        ];
        assert_eq!(
            layout(&inputs),
            vec![
                (None, vec![vec!["t0"]]),
                (Some("G1"), vec![vec!["a1"], vec!["a2"], vec!["u1"]]),
                (Some("G2"), vec![vec!["g2a"], vec!["u2"], vec!["u3", "u4"]]),
            ]
        );
    }

    // Probed on TradingView on 2026-12-16 (its Inputs tab): one key used in two groups and with no
    // group, and ungrouped inputs between and after them. It showed G1: [A1 A2], I1; G2: B1, G2,
    // C0, D0, [F0 H0]. The ungrouped `k` did not join either group's `k` row.
    #[test]
    fn one_inline_key_in_two_groups_and_none_makes_three_rows() {
        let inputs = [
            int_in("a1", Some("G1"), Some("k")),
            int_in("b1", Some("G2"), Some("k")),
            int_in("c0", None, Some("k")),
            int_in("d0", None, None),
            int_in("a2", Some("G1"), Some("k")),
            int_in("f0", None, Some("m")),
            int_in("g2", Some("G2"), None),
            int_in("h0", None, Some("m")),
            int_in("i1", Some("G1"), None),
        ];
        assert_eq!(
            layout(&inputs),
            vec![
                (Some("G1"), vec![vec!["a1", "a2"], vec!["i1"]]),
                (
                    Some("G2"),
                    vec![
                        vec!["b1"],
                        vec!["g2"],
                        vec!["c0"],
                        vec!["d0"],
                        vec!["f0", "h0"]
                    ]
                ),
            ]
        );
    }

    #[test]
    fn wrap_inline_items_packs_lines_without_exceeding_width() {
        assert_eq!(
            wrap_inline_items(&[], 300.0, 12.0, 0.0),
            Vec::<std::ops::Range<usize>>::new()
        );
        assert_eq!(
            wrap_inline_items(&[80.0, 90.0, 44.0], 300.0, 12.0, 0.0),
            vec![0..3]
        );
        assert_eq!(
            wrap_inline_items(&[150.0, 150.0, 80.0], 300.0, 12.0, 0.0),
            vec![0..1, 1..3]
        );
        // Even an item wider than the row gets its own line without looping or panicking.
        assert_eq!(
            wrap_inline_items(&[400.0, 50.0], 200.0, 12.0, 0.0),
            vec![0..1, 1..2]
        );
        // TradingView's measured row: 510 wide, wrapped lines hang 12 in.
        let measured = [77.0, 161.0, 93.0, 143.0, 144.0, 161.0, 133.0, 167.0];
        assert_eq!(
            wrap_inline_items(&measured, 510.0, 12.0, 12.0),
            vec![0..4, 4..7, 7..8]
        );
        // A wrapped line has `hang` less room: 100 + 12 + 100 fits 212, not 211.
        assert_eq!(
            wrap_inline_items(&[300.0, 100.0, 100.0], 300.0, 12.0, 12.0),
            vec![0..1, 1..3]
        );
        assert_eq!(
            wrap_inline_items(&[300.0, 100.0, 100.0], 211.0, 12.0, 12.0),
            vec![0..1, 1..2, 2..3]
        );
    }

    #[test]
    fn inline_inputs_share_one_card_and_stay_within_its_width() {
        use crate::ui::render_tests::Screen;
        let inline_schema = InputSchema {
            inputs: vec![
                inline_def(
                    "show",
                    Some("MA 1"),
                    ValueType::Bool,
                    InputValue::Bool(true),
                    None,
                    Some("ma1"),
                ),
                inline_def(
                    "len",
                    Some(""),
                    ValueType::Int,
                    InputValue::Int(20),
                    None,
                    Some("ma1"),
                ),
                inline_def(
                    "col",
                    Some(""),
                    ValueType::Color,
                    InputValue::Color(0x2962_ffff),
                    None,
                    Some("ma1"),
                ),
            ],
        };
        let stacked_schema = InputSchema {
            inputs: inline_schema
                .inputs
                .iter()
                .map(|i| InputDefinition {
                    inline: None,
                    ..i.clone()
                })
                .collect(),
        };
        let measure = |schema: &InputSchema, width: f32, compact: bool| {
            let mut screen = Screen::new(vec2(width, 400.0));
            let mut rect = egui::Rect::NOTHING;
            for _ in 0..3 {
                screen.run(Vec::new(), |ui| {
                    ui.set_width(width);
                    cards(ui, schema, &InputValues::default(), compact, |_| true);
                    rect = ui.min_rect();
                });
            }
            rect
        };
        for compact in [false, true] {
            let inline_rect = measure(&inline_schema, 406.0, compact);
            let stacked_rect = measure(&stacked_schema, 406.0, compact);
            assert!(
                inline_rect.height() < stacked_rect.height() * 0.6,
                "compact={compact}: inline row should be one card ({inline_rect:?}) vs three stacked ({stacked_rect:?})"
            );
            assert!(
                inline_rect.right() <= 406.5,
                "compact={compact}: inline row stays within card width: {inline_rect:?}"
            );
            // At a narrow width the row wraps onto a second line instead of overflowing horizontally.
            let narrow_rect = measure(&inline_schema, 220.0, compact);
            assert!(
                narrow_rect.right() <= 220.5,
                "compact={compact}: wrapped inline row stays within narrow width: {narrow_rect:?}"
            );
            assert!(
                narrow_rect.height() > inline_rect.height(),
                "compact={compact}: narrow width wrapped onto another line: narrow={narrow_rect:?} wide={inline_rect:?}"
            );
        }
    }

    #[test]
    fn inline_row_honors_per_input_active_state() {
        let locked = degenview_pine::syntax::ast::Expression::Literal(
            degenview_pine::syntax::ast::Literal::Bool(false),
            degenview_pine::syntax::token::SourceRange::ZERO,
        );
        let schema = InputSchema {
            inputs: vec![
                inline_def(
                    "first",
                    Some("On"),
                    ValueType::Bool,
                    InputValue::Bool(true),
                    None,
                    Some("row"),
                ),
                InputDefinition {
                    active: Some(locked),
                    ..inline_def(
                        "second",
                        Some("Off"),
                        ValueType::Bool,
                        InputValue::Bool(true),
                        None,
                        Some("row"),
                    )
                },
            ],
        };
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(440.0, 200.0));
        let click_at = |x: f32, y: f32| {
            let at = egui::pos2(x, y);
            let run = |events: Vec<egui::Event>| {
                let mut edits = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        edits = cards(ui, &schema, &InputValues::default(), false, |_| true);
                    },
                );
                output.textures_delta.clear();
                edits
            };
            run(vec![egui::Event::PointerMoved(at)]);
            run(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            run(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }])
        };
        // Warm up layout.
        let mut used = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                cards(ui, &schema, &InputValues::default(), false, |_| true);
                used = ui.min_rect();
            },
        );
        output.textures_delta.clear();

        // Sweep horizontally across the card center: only `first` can be toggled, never `second`.
        let mut toggled = Vec::new();
        let mut x = used.left() + 40.0;
        while x < used.right() - 10.0 {
            toggled.extend(click_at(x, used.center().y));
            x += 12.0;
        }
        assert!(
            toggled
                .iter()
                .any(|edit| matches!(edit, InputEdit::Set(id, _) if id == "first")),
            "active input in inline row should be clickable: {toggled:?}"
        );
        assert!(
            toggled
                .iter()
                .all(|edit| !matches!(edit, InputEdit::Set(id, _) if id == "second")),
            "inactive input in inline row must stay disabled: {toggled:?}"
        );
    }

    #[test]
    fn an_inline_row_of_every_kind_of_control_never_overflows_its_card() {
        use crate::ui::render_tests::Screen;
        let source = r#"//@version=6
indicator("Every kind")
a = input.bool(true, "On", inline = "r", group = "G")
b = input.int(20, "Length", inline = "r", group = "G")
c = input.float(1.5, "Mult", inline = "r", group = "G")
d = input.string("Two", "Mode", options = ["One", "Two", "A rather long choice"], inline = "r", group = "G")
e = input.time(1709994600000, "Start", inline = "r", group = "G")
f = input.timeframe("60", "TF", inline = "r", group = "G")
g = input.source(close, "Src", inline = "r", group = "G")
h = input.color(color.blue, "", inline = "r", group = "G")
i = input.string("text", "Text", inline = "r", group = "G")
plot(close)
"#;
        let program = degenview_pine::compiler::compile(
            source,
            degenview_pine::syntax::token::Limits::default(),
            &degenview_pine::compiler::NoLibraries,
        );
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        for compact in [false, true] {
            // Narrower than its widest control, a row cannot fit: that control overflows.
            for width in [340.0, 420.0, 560.0, 800.0] {
                let mut screen = Screen::new(vec2(width, 800.0));
                let mut rect = egui::Rect::NOTHING;
                for _ in 0..4 {
                    screen.run(Vec::new(), |ui| {
                        ui.set_width(width);
                        cards(
                            ui,
                            &program.input_schema,
                            &InputValues::default(),
                            compact,
                            |_| true,
                        );
                        rect = ui.min_rect();
                    });
                }
                assert!(
                    rect.right() <= width + 0.5,
                    "compact={compact} width={width}: the row spilled out of its card: {rect:?}"
                );
            }
        }
    }

    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_inline_inputs() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let source = r#"//@version=6
indicator("Inline Gallery")
show1 = input.bool(true, "MA 1", inline = "ma1", group = "Moving Averages")
len1  = input.int(20, "", minval = 1, inline = "ma1", group = "Moving Averages")
col1  = input.color(color.blue, "", inline = "ma1", group = "Moving Averages")
show2 = input.bool(false, "MA 2", inline = "ma2", group = "Moving Averages")
len2  = input.int(50, "", minval = 1, inline = "ma2", group = "Moving Averages", active = show2)
col2  = input.color(color.orange, "", inline = "ma2", group = "Moving Averages", active = show2, tooltip = "Secondary moving average length and color.")
src   = input.source(close, "Source", group = "Moving Averages")
t     = input.time(1709994600000, "Start", inline = "pt", group = "Anchor")
p     = input.price(100.5, "Price", inline = "pt", group = "Anchor")
plot(close)
"#;
        let program = degenview_pine::compiler::compile(
            source,
            degenview_pine::syntax::token::Limits::default(),
            &degenview_pine::compiler::NoLibraries,
        );
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        for (theme_name, app_theme) in [
            ("dark", theme::AppTheme::Dark),
            ("light", theme::AppTheme::Light),
        ] {
            for (size_name, width) in [("default", 430.0), ("narrow", 300.0)] {
                let mut screen = Screen::new(vec2(width, 460.0));
                theme::apply(&screen.ctx, app_theme);
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        egui::Frame::new()
                            .fill(theme::background())
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                cards(
                                    ui,
                                    &program.input_schema,
                                    &InputValues::default(),
                                    false,
                                    |_| true,
                                );
                            });
                    }));
                }
                screen.save(
                    &format!("inline-inputs-{size_name}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}
