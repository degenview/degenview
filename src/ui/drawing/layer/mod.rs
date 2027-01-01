//! The drawing layer of a chart card: projects anchors onto the plot, hit-tests, runs the draw and
//! edit gestures and paints. It never mutates the drawing model; it reports changes as
//! `DrawingCommand`s in a `DrawingFrame` that the workspace applies through its undo stack.
//!
//! One interaction controller serves every tool. A tool's [`Placement`] says how its anchors
//! arrive (a freehand drag, one click, a fixed number of points, or any number finished by a
//! gesture); its [`Caps`](crate::model::Caps) say which style controls it has. Nothing below
//! branches on the tool for pointer handling.

mod content;
mod draw;
mod edit;
mod erase;
mod fib_shapes;
#[cfg(test)]
mod fib_tests;
mod forecast_shapes;
#[cfg(test)]
mod forecast_tests;
mod gann_shapes;
#[cfg(test)]
mod gann_tests;
mod keys;
#[cfg(test)]
mod label_wrap_tests;
mod line_shapes;
#[cfg(test)]
mod line_tests;
mod marquee;
mod measure;
mod menu;
mod note_shapes;
mod nudge;
mod paint;
mod pattern_shapes;
#[cfg(test)]
mod pattern_tests;
mod pick;
mod projection;
mod shape;
mod snap;
mod table_shapes;
#[cfg(test)]
mod tests;
mod text;
mod text_edit;
#[cfg(test)]
mod text_gap_tests;
mod volume_shapes;

use super::geometry as geo;
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::synced::{FIRST_ID, Reach, SyncedDrawing};
use crate::model::drawings::template::TemplateBook;
use crate::model::{
    Anchor, Caps, CursorMode, Drawing, DrawingCommand, Geometry, MAX_POINTS, MagnetMode, Placement,
    Tool,
};
use crate::ui::chart::canvas::Backdrop;
use crate::ui::kit::click;
use crate::ui::theme;
use content::{placed_card_rect, placed_rect};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use edit::Part;
use eframe::egui::{self, CursorIcon, PointerButton, Pos2, Rect, Response};
pub(in crate::ui) use menu::toolbar_layer;
pub(in crate::ui) use paint::Pass;
use pick::Hit;
pub(in crate::ui) use projection::Projection;
use projection::ProjectionKey;
use shape::Screen;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
pub(in crate::ui) use text::TextMeasure;

/// Brush samples closer than this (px) to the previous one are dropped. TradingView takes one every
/// 2 px (measured 2026-12-05); just under, so that a 2 px move still counts after the trip through
/// the price and back.
const BRUSH_MIN_STEP: f32 = 1.99;
/// A drag shorter than this (px) starts a click-move-click draft instead.
const MIN_DRAG: f32 = 4.0;
/// A drawing whose anchors all lie within this many px of its first is not made.
const MIN_EXTENT: f32 = 2.0;
/// A click this near (px) the first vertex of an open shape closes it.
const CLOSE_RADIUS: f32 = 9.0;
/// The reach (px) of a table's row or column border.
const DIVIDER_REACH: f32 = 4.0;

/// Per-frame exchange between the workspace and one chart card's drawing layer.
/// The workspace fills the inputs and applies the outputs after the card draws.
pub struct DrawingFrame<'a> {
    // Inputs.
    pub drawings: Cow<'a, [Drawing]>,
    pub tool: Tool,
    /// The selected drawings, only those that belong to this chart.
    pub selected: Vec<u64>,
    /// First unused id; the layer increments it for every drawing it creates.
    pub next_id: u64,
    /// First unused id of the chart's own drawings: `next_id` unless new drawings are shared.
    pub own_next_id: u64,
    /// The chart's timeframe: a drawing shows only on the ones it is visible on.
    pub timeframe: Timeframe,
    pub magnet: MagnetMode,
    /// Every drawing is out of sight (and out of reach) while this is on.
    pub hide_all: bool,
    /// Stay on the tool after a drawing is committed; off returns to the crosshair.
    pub keep_drawing: bool,
    /// A chart of the tab holds a Ruler measurement, this one or another.
    pub ruler_on_tab: bool,
    /// Per-tool styles that replace the built-in defaults.
    pub defaults: Option<&'a HashMap<Tool, DrawingStyle>>,
    /// The saved drawing templates, for the toolbar's Templates menu; `None` offers no menu.
    pub templates: Option<&'a TemplateBook>,
    /// The style the user copied, for the menu's Paste style.
    pub style_clipboard: Option<(Tool, DrawingStyle)>,
    /// A dialog or sheet has the keyboard: Return, Delete and the duplicate shortcut are its.
    pub keys_blocked: bool,
    /// A drawing shown in place of the stored one with its id: the properties dialog's live
    /// preview of an edit not yet committed.
    pub preview: Option<&'a Drawing>,
    /// The cursor the pointer rests on: the Eraser erases instead of picking, moving or drawing,
    /// and a cursor that marks the chart (Demonstration) leaves the drawings alone.
    pub cursor: CursorMode,
    /// The values tooltip has the press, so the long touch that follows it is not also a
    /// right-click. Set by the card, which knows whether it does.
    pub long_press_values: bool,
    /// The step between two prices where it is known of the market; else the arrow keys work it
    /// out from the chart.
    pub price_step: Option<f64>,
    /// The chart's grid when its bars are days or longer: what is copied off them keeps their
    /// trading dates.
    pub daily: Option<Grid>,
    /// The script pane the layer is working on for now (its instance id), `None` for the price
    /// plot. The layer sets it before it reads or paints a pane: what a drawing shows, and what
    /// the pointer can reach, is what is on that pane.
    pub pane: Option<u64>,
    /// What the chart is painted on, which handles and selection marks are read against.
    pub backdrop: Backdrop,
    // Outputs.
    pub commands: Vec<DrawingCommand>,
    /// `Some(x)` means set the selection to `x` (`Some(vec![])` clears it).
    pub select: Option<Vec<u64>>,
    /// An Escape press was spent cancelling a draft, edit or measurement on this card.
    pub escape_consumed: bool,
    /// The held tool is to be put down, back to the crosshair: a drawing was committed with
    /// `keep_drawing` off, or the chart was right-clicked.
    pub put_down: bool,
    /// A middle click was the drawings': one was under it, so nothing beneath answers it.
    pub middle_claimed: bool,
    /// The user asked to edit this drawing's properties (double-click or Enter).
    pub open_properties: Option<u64>,
    /// The toolbar's "Save as template…": the drawing whose look the workspace asks to name.
    pub save_template: Option<Drawing>,
    /// A style was copied from a drawing (menu).
    pub style_copied: Option<(Tool, DrawingStyle)>,
    /// The menu's Copy: the workspace copies the selected drawings.
    pub copy_requested: bool,
    /// The menu's sync rows: share these drawings this far (`None`, not at all).
    pub share_requested: Option<(Vec<u64>, Option<Reach>)>,
    /// A removal of several drawings, some locked: the workspace asks about those.
    pub remove_requested: Option<Vec<u64>>,
    /// A right-click on empty chart (no drawing under it, nothing else claiming it): the chart's
    /// own menu opens there.
    pub background_click: Option<Pos2>,
    /// A right-click on a script pane landed on one of its drawings: the drawing's menu opens, and
    /// the pane's own (the indicator's) does not.
    pub pane_drawing_menu: bool,
    /// A drawing was placed while every drawing was hidden: show them again, or it would vanish.
    pub reveal_all: bool,
    /// What was chosen and waits for a click to place it (a picture), while its tool is armed.
    pub pending_content: Option<crate::model::annotation::image_content::Content>,
    /// The content was placed: the workspace forgets it, and the tool disarms.
    pub content_used: bool,
    /// Place the waiting content now, in the middle of the plot, without a click: set on the
    /// focused chart when a picture arrives by a drop or a paste.
    pub place_pending: bool,
    /// A picture to put in place of the one drawing `id` shows, from the workspace's pick.
    pub replace_with: Option<(u64, crate::model::annotation::image_content::ImageContent)>,
    /// The user asked to replace the picture of this drawing: the workspace asks for a new one.
    pub replace_request: Option<u64>,
    /// The user asked to copy the picture with this name.
    pub copy_image: Option<String>,
    /// The user asked for something of a link card: the workspace opens the link, copies it,
    /// asks for another, or fetches the preview.
    pub link_request: Option<(u64, LinkRequest)>,
    /// The user asked for a price alert at this price (a horizontal line's); the workspace opens
    /// the alert editor for them to review.
    pub alert_price: Option<f64>,
}

/// What can be asked of a Post card that only the workspace can do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkRequest {
    /// Open the link in the browser: always a deliberate click.
    Open,
    Copy,
    /// Choose another link for the card.
    Replace,
    /// Fetch the preview the service offers.
    Fetch,
}

impl<'a> DrawingFrame<'a> {
    /// Removes `ids`. A single locked drawing stays; several with a locked one among them are
    /// left for the workspace to ask about, so that nothing is half done meanwhile.
    pub(super) fn remove(&mut self, ids: &[u64]) {
        let locked = |id: &u64| self.drawings.iter().any(|d| d.id() == *id && d.locked());
        if ids.len() > 1 && ids.iter().any(locked) {
            self.remove_requested = Some(ids.to_vec());
            return;
        }
        let gone: Vec<u64> = ids.iter().copied().filter(|id| !locked(id)).collect();
        if gone.is_empty() {
            return;
        }
        self.commands
            .extend(gone.into_iter().map(DrawingCommand::Remove));
        self.select = Some(Vec::new());
    }

    pub fn new(drawings: &'a [Drawing], tool: Tool, selected: Option<u64>, next_id: u64) -> Self {
        Self {
            drawings: Cow::Borrowed(drawings),
            tool,
            selected: selected.into_iter().collect(),
            next_id,
            own_next_id: next_id,
            timeframe: Timeframe::DAY_1,
            magnet: MagnetMode::Off,
            hide_all: false,
            keep_drawing: true,
            ruler_on_tab: false,
            defaults: None,
            templates: None,
            style_clipboard: None,
            keys_blocked: false,
            price_step: None,
            pane: None,
            backdrop: Backdrop::flat(theme::chart_surface()),
            preview: None,
            cursor: CursorMode::Cross,
            long_press_values: false,
            daily: None,
            commands: Vec::new(),
            select: None,
            escape_consumed: false,
            put_down: false,
            middle_claimed: false,
            open_properties: None,
            style_copied: None,
            copy_requested: false,
            share_requested: None,
            remove_requested: None,
            background_click: None,
            pane_drawing_menu: false,
            reveal_all: false,
            pending_content: None,
            content_used: false,
            place_pending: false,
            replace_with: None,
            replace_request: None,
            copy_image: None,
            link_request: None,
            alert_price: None,
            save_template: None,
        }
    }

    pub fn with_templates(mut self, templates: &'a TemplateBook) -> Self {
        self.templates = Some(templates);
        self
    }

    /// Where the chart's own ids go on, while new drawings take shared ones.
    pub fn with_own_ids(mut self, own_next_id: u64) -> Self {
        self.own_next_id = own_next_id;
        self
    }

    /// The id for a copy of the drawing `of`, which is shared as far as that one is.
    fn copy_id(&mut self, of: u64) -> u64 {
        if of >= FIRST_ID {
            return SyncedDrawing::new_id();
        }
        let next = if self.next_id < FIRST_ID {
            &mut self.next_id
        } else {
            &mut self.own_next_id
        };
        *next += 1;
        *next - 1
    }

    pub fn with_selection(mut self, selected: Vec<u64>) -> Self {
        self.selected = selected;
        self
    }

    pub fn with_view(mut self, timeframe: Timeframe, hide_all: bool) -> Self {
        self.timeframe = timeframe;
        self.hide_all = hide_all;
        self
    }

    pub fn with_behavior(mut self, magnet: MagnetMode, keep_drawing: bool) -> Self {
        self.magnet = magnet;
        self.keep_drawing = keep_drawing;
        self
    }

    pub fn with_ruler_on_tab(mut self, ruler_on_tab: bool) -> Self {
        self.ruler_on_tab = ruler_on_tab;
        self
    }

    pub fn with_defaults(mut self, defaults: &'a HashMap<Tool, DrawingStyle>) -> Self {
        self.defaults = Some(defaults);
        self
    }

    pub fn with_style_clipboard(mut self, clipboard: Option<(Tool, DrawingStyle)>) -> Self {
        self.style_clipboard = clipboard;
        self
    }

    pub fn with_keys_blocked(mut self, blocked: bool) -> Self {
        self.keys_blocked = blocked;
        self
    }

    pub fn with_pending_content(
        mut self,
        content: Option<crate::model::annotation::image_content::Content>,
    ) -> Self {
        self.pending_content = content;
        self
    }

    pub fn with_picture_work(
        mut self,
        place_pending: bool,
        replace_with: Option<(u64, crate::model::annotation::image_content::ImageContent)>,
    ) -> Self {
        self.place_pending = place_pending;
        self.replace_with = replace_with;
        self
    }

    pub fn with_preview(mut self, preview: Option<&'a Drawing>) -> Self {
        self.preview = preview;
        self
    }

    /// Stores a move and shows it for the rest of the frame: a press read in the same frame
    /// lands on what is on screen.
    fn store_move(&mut self, moved: Vec<(Drawing, Drawing)>) {
        if moved.is_empty() {
            return;
        }
        let command = DrawingCommand::ReplaceUnchanged(moved);
        crate::model::drawings::apply_commands(self.drawings.to_mut(), vec![command.clone()]);
        self.commands.push(command);
    }

    /// The drawings as this frame leaves them: what was stored earlier in it may not be in
    /// `drawings` yet. A move starts from these.
    fn drawings_after_commands(&self) -> Vec<Drawing> {
        let mut drawings = self.drawings.to_vec();
        crate::model::drawings::apply_commands(&mut drawings, self.commands.clone());
        drawings
    }

    pub fn with_price_step(mut self, price_step: Option<f64>) -> Self {
        self.price_step = price_step;
        self
    }

    pub fn with_daily(mut self, daily: Option<Grid>) -> Self {
        self.daily = daily;
        self
    }

    pub fn with_cursor(mut self, cursor: CursorMode) -> Self {
        self.cursor = cursor;
        self
    }

    /// Whether `response` is a right-click the chart is to answer. A long touch is egui's
    /// right-click, and when it shows the values it is not also a menu.
    pub(in crate::ui) fn is_menu_click(&self, response: &Response) -> bool {
        response.secondary_clicked() && !(self.long_press_values && response.long_touched())
    }

    /// The pointer erases drawings.
    fn erases(&self) -> bool {
        self.cursor.caps().erases
    }

    /// The pointer neither picks nor erases: the drawings are out of its reach.
    fn is_inert(&self) -> bool {
        let caps = self.cursor.caps();
        !caps.edits_drawings && !caps.erases
    }

    /// The style a new drawing of `tool` starts with.
    fn style_for(&self, tool: Tool) -> DrawingStyle {
        self.defaults
            .and_then(|defaults| defaults.get(&tool))
            .copied()
            .unwrap_or_else(|| tool.default_style())
    }

    /// Whether the drawing is shown and can be picked, on the pane being worked on.
    fn shows(&self, drawing: &Drawing) -> bool {
        !self.hide_all && drawing.is_visible(self.timeframe) && self.on_pane(drawing)
    }

    /// Whether the drawing is on the pane being worked on: its own, or a line across every pane.
    fn on_pane(&self, drawing: &Drawing) -> bool {
        drawing.pane() == self.pane
            || matches!(drawing.tool(), Some(Tool::VerticalLine | Tool::Crossline))
    }

    /// A crossline seen from a pane that is not its own: only its vertical line reaches here, to
    /// be seen and never picked (its horizontal one has a price that means nothing in this pane).
    fn is_seen_across(&self, drawing: &Drawing) -> bool {
        drawing.pane() != self.pane && drawing.tool() == Some(Tool::Crossline)
    }

    /// The id the next drawing made on `pane` takes. A pane's drawings are the chart's own, never
    /// shared, whatever the chart does with new ones.
    pub(super) fn id_for(&self, pane: Option<u64>) -> u64 {
        if pane.is_some() && self.next_id >= FIRST_ID {
            self.own_next_id
        } else {
            self.next_id
        }
    }

    /// Takes the id [`Self::id_for`] gave.
    pub(super) fn id_used(&mut self, pane: Option<u64>) {
        if pane.is_some() && self.next_id >= FIRST_ID {
            self.own_next_id += 1;
        } else {
            self.next_id += 1;
        }
    }

    fn is_selected(&self, id: u64) -> bool {
        self.selected.contains(&id)
    }
}

/// How things stood when the button went down. A click or a drag is read from this and not from
/// the frame that tells them apart: by then the pointer has wandered, a key may be up again, and
/// the press has already changed the selection.
struct Press {
    point: Pos2,
    modifiers: egui::Modifiers,
    selected: Vec<u64>,
    /// What the cursor pressed on.
    hit: Option<Hit>,
}

/// A drawing being placed.
struct Draft {
    tool: Tool,
    /// The anchors placed so far (for a freehand stroke, every sample).
    placed: Vec<Anchor>,
    /// Where the next anchor would land: follows the pointer.
    rubber: Anchor,
    /// The button is held from the press that began this draft.
    dragging: bool,
    /// Where the button went down, while it is still the press that began this draft.
    opening_press: Option<Pos2>,
}

/// Whether a press at `press` that is let go at `release` drew from `from` to `to`: the pointer
/// travelled, and the two ends are apart. Ends stand on bars, so their distance alone would take
/// a wobble over the edge between two bars for a drag.
fn dragged_apart(press: Pos2, release: Pos2, from: Anchor, to: Anchor, proj: &Projection) -> bool {
    press.distance(release) >= MIN_DRAG && proj.point(from).distance(proj.point(to)) >= MIN_DRAG
}

/// What a move changed, each drawing as it started and as it ends.
fn moved(originals: Vec<Drawing>, currents: Vec<Drawing>) -> Vec<(Drawing, Drawing)> {
    originals
        .into_iter()
        .zip(currents)
        .filter(|(from, to)| from != to)
        .collect()
}

/// A placed drawing being moved or reshaped. Every drawing it touches commits together, so a
/// move of several is one undo step.
struct Edit {
    originals: Vec<Drawing>,
    currents: Vec<Drawing>,
    part: Part,
    press: Pos2,
    /// Dragged with Command (Ctrl) held: `originals` are copies, added where they are let go.
    copies: bool,
}

enum Gesture {
    Draft(Draft),
    Edit(Edit),
    /// The box being dragged to select drawings.
    Marquee(marquee::Marquee),
    /// The selection moving while an arrow key is held.
    Nudge(nudge::Nudge),
}

impl Gesture {
    /// A press on the plot is held on it. An edit lasts exactly as long as its press; a draft
    /// also waits between clicks, holding nothing.
    fn holds_press(&self) -> bool {
        match self {
            Self::Draft(draft) => draft.dragging,
            Self::Edit(_) | Self::Marquee(_) => true,
            Self::Nudge(_) => false,
        }
    }
}

struct CacheEntry {
    drawing: Drawing,
    key: ProjectionKey,
    screen: Option<Arc<Screen>>,
}

#[derive(Default)]
pub(in crate::ui) struct DrawingLayer {
    gesture: Option<Gesture>,
    /// A measurement made with Shift from the cursor: view state, never a drawing.
    measure: Option<measure::Measure>,
    /// The Eraser's sweep: what the pointer has passed over since the press.
    sweep: Option<erase::Sweep>,
    /// The Eraser is over a locked drawing, which it leaves alone.
    erase_blocked: bool,
    hover: Option<Hit>,
    /// The primary button's press, until the click or the drag it turns into has read it.
    pressed: Option<Press>,
    /// Escape cancelled a gesture mid-drag; keep the plot from panning until release.
    cancelled_drag: bool,
    cache: HashMap<(u64, Option<u64>), CacheEntry>,
    /// The pane (`None`: the price plot) a gesture, measurement or sweep began on: it stays on
    /// that pane until it ends, wherever the pointer goes.
    engaged: Option<Option<u64>>,
    /// Where each drawing's text was laid out last frame, for finding it with a click.
    text_boxes: HashMap<u64, draw::TextBox>,
    /// Where each drawing's labels and statistics were last painted. They pick the drawing too,
    /// and like its text only the painter can size them.
    plates: HashMap<u64, Vec<Rect>>,
    /// The axis tags of the drawings painted this frame, for the frame's label pass.
    tags: Vec<(Option<u64>, shape::Tag)>,
    /// What the selected drawing covers of the axes, as painted this frame.
    bands: Vec<shape::AxisBand>,
    /// The text being edited in place.
    text_edit: Option<text_edit::TextEditing>,
    /// The drawings whose note is open (a pin's): view state, never saved or synced.
    open_notes: HashSet<u64>,
    /// The selected cell of the selected table, as `(drawing, row, column)`: view state too.
    table_cell: Option<(u64, usize, usize)>,
    /// A table just placed, to start editing its first cell once it is on the chart.
    pending_cell: Option<(u64, u8)>,
    /// The pictures painted, as textures.
    textures: draw::Textures,
    /// Where the pointer was on the plot last frame, for the picture waiting to be placed.
    pointer: Option<Pos2>,
    /// Drawings asked to be duplicated from outside the chart.
    pending_clone: Option<Vec<u64>>,
    /// The right-click menu, while it is open.
    menu: Option<menu::MenuState>,
    /// The frame the layer last ran on: a gap means the card was not shown, and a gesture
    /// begun before it must not wait for a pointer that is long gone.
    last_frame: u64,
}

// MARK: Gestures

/// The tools whose second anchor Shift holds on a multiple of 45 degrees around the first: the
/// lines and the baseline of a channel. TradingView holds neither a pitchfork nor a regression
/// trend (fitted to the bars between its ends), so neither is held here.
pub(super) fn snaps_angle(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::TrendLine
            | Tool::Ray
            | Tool::InfoLine
            | Tool::ExtendedLine
            | Tool::TrendAngle
            | Tool::Arrow
            | Tool::ArrowMarker
            | Tool::ParallelChannel
            | Tool::FlatChannel
            | Tool::DisjointChannel
    )
}

/// The point [`held`] measures from: the first anchor, while the second is being placed. Later
/// anchors (a channel's width, a pitchfork's third point) are free.
fn baseline(placed: &[Anchor], proj: &Projection) -> Option<Pos2> {
    match placed {
        [first] => Some(proj.point(*first)),
        _ => None,
    }
}

/// Where a second anchor is held to keep a shape: a box under Shift square, a line under Shift on
/// a multiple of 45 degrees. `None` where the pointer is free.
fn held(tool: Tool, first: Option<Pos2>, pointer: Pos2, shift: bool) -> Option<Pos2> {
    let first = first?;
    // A signpost's plate is straight above or below its anchor, whatever the modifiers.
    if tool == Tool::Signpost {
        return Some(Pos2::new(first.x, pointer.y));
    }
    // A fixed Gann square is always square on the screen, and is placed so.
    if tool == Tool::GannSquareFixed {
        return Some(geo::constrained_corner(first, pointer, true));
    }
    if !shift {
        return None;
    }
    match tool {
        // The trend line of circles at 45 degrees is the one that makes them round.
        Tool::Rectangle | Tool::Ellipse | Tool::FibCircles => {
            Some(geo::constrained_corner(first, pointer, true))
        }
        tool if snaps_angle(tool) => Some(geo::snap_angle(first, pointer)),
        _ => None,
    }
}

/// `pointer`, or where [`held`] keeps it, on the bar that takes it: the shape holds there too.
fn constrained(
    tool: Tool,
    first: Option<Pos2>,
    pointer: Pos2,
    shift: bool,
    proj: &Projection,
) -> Pos2 {
    match (first, held(tool, first, pointer, shift)) {
        (Some(from), Some(shaped)) => proj.on_column(from, shaped),
        _ => pointer,
    }
}

/// Where the primary button was pressed or released and with which modifiers, when that was this
/// frame. The frame's own are its last state: a key let go just after the button, within the same
/// frame, is already gone from them.
fn button_event(ui: &egui::Ui, pressed: bool) -> Option<(Pos2, egui::Modifiers)> {
    ui.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: down,
                modifiers,
            } if *down == pressed => Some((*pos, *modifiers)),
            _ => None,
        })
    })
}

impl DrawingLayer {
    /// Whether the press being held is the drawings', so the card must not act on its drag.
    /// Something waiting for its next click holds none: the axes and panes stay draggable.
    pub(in crate::ui) fn claims_drag(&self) -> bool {
        self.gesture.as_ref().is_some_and(Gesture::holds_press)
            || self.measure_holds_press()
            || self.sweep.is_some()
            || self.cancelled_drag
    }

    /// A drawing or a measurement is being placed: the pointer, its button held or not between
    /// two clicks, is where its next point goes.
    pub(in crate::ui) fn is_placing(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Draft(_))) || self.is_measuring()
    }

    /// The pointer is over a drawing it could pick (last frame's hover).
    pub(in crate::ui) fn is_over_drawing(&self) -> bool {
        self.hover.is_some()
    }

    /// The drawings whose note is open, in no particular order.
    pub(in crate::ui) fn open_notes(&self) -> Vec<u64> {
        self.open_notes.iter().copied().collect()
    }

    /// Opens the notes of these drawings: a snapshot shows a pin as it stands on the chart.
    pub(in crate::ui) fn set_open_notes(&mut self, ids: &[u64]) {
        self.open_notes = ids.iter().copied().collect();
    }

    /// Forgets the hovered drawing (input is bypassed this frame).
    pub(in crate::ui) fn clear_hover(&mut self) {
        self.hover = None;
    }

    /// Drops everything in progress on the drawings shown, committing nothing: the gesture, an
    /// inline text edit (a draft too, so keeping it later adds nothing), the table cell being
    /// started or selected, a measurement and the open menu. For a chart that shows another
    /// market, whose drawings these are not.
    pub(in crate::ui) fn abandon(&mut self) {
        self.abort();
        self.measure = None;
        self.sweep = None;
        self.text_edit = None;
        self.pending_cell = None;
        self.table_cell = None;
        self.menu = None;
        // Nothing holds the chart to a pane now: the one it was on may be gone.
        self.engaged = None;
    }

    /// Ends a move under way before an undo or redo, and returns what to store first: a held
    /// arrow's move, so that it is the step taken back. A drag is dropped, so that letting go
    /// of it later does not count as a new edit and empty Redo.
    pub(in crate::ui) fn end_move_for_history(&mut self) -> Option<DrawingCommand> {
        match self.gesture.take_if(|g| !matches!(g, Gesture::Draft(_)))? {
            Gesture::Nudge(nudge) => {
                let moved = nudge.into_moved();
                (!moved.is_empty()).then_some(DrawingCommand::ReplaceUnchanged(moved))
            }
            _ => {
                // The press is still down, and must not go on to pan the plot.
                self.cancelled_drag = true;
                None
            }
        }
    }

    /// Drops whatever gesture is in progress without committing anything.
    fn abort(&mut self) {
        self.gesture = None;
    }

    /// Whether the drawings a move started from have changed since: an undo, another Mac or an
    /// MCP client. Storing the move would put back what was changed.
    fn move_is_overtaken(&self, frame: &DrawingFrame) -> bool {
        let originals = match &self.gesture {
            Some(Gesture::Edit(edit)) if !edit.copies => &edit.originals,
            Some(Gesture::Nudge(nudge)) => &nudge.originals,
            _ => return false,
        };
        originals
            .iter()
            .any(|original| !frame.drawings.contains(original))
    }

    /// The pane a gesture, measurement or sweep in progress is on (`Some(None)`: the price plot),
    /// or `None` while nothing is. The card runs [`Self::update`] on that pane until it ends, and
    /// otherwise on the pane under the pointer.
    pub(in crate::ui) fn engaged_pane(&self) -> Option<Option<u64>> {
        self.engaged
    }

    /// Runs the layer's input on one pane's projection. The card calls it once a frame, on
    /// [`Self::engaged_pane`] or else the pane the pointer is over. Returns whether the plot drag is
    /// claimed.
    pub(in crate::ui) fn update(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        proj: &Projection,
        frame: &mut DrawingFrame,
    ) -> bool {
        frame.pane = proj.pane;
        let claims = if proj.pane.is_some() && frame.tool.reads_candles() {
            self.refuse_on_pane(ui, response)
        } else {
            self.update_pane(ui, response, proj, frame)
        };
        // A press waits to be read as a click or a drag only while the button is down.
        let busy = self.gesture.is_some()
            || self.measure.is_some()
            || self.sweep.is_some()
            || (self.pressed.is_some() && ui.input(|input| input.pointer.any_down()));
        self.engaged = busy.then(|| self.engaged.unwrap_or(proj.pane));
        claims
    }

    /// A tool that works from the candles (a VWAP, a volume profile, a position) over a script
    /// pane, which has none: nothing is placed, and the pointer says so.
    fn refuse_on_pane(&mut self, ui: &egui::Ui, response: &Response) -> bool {
        self.abort();
        self.hover = None;
        self.measure = None;
        self.sweep = None;
        self.pressed = None;
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
        }
        false
    }

    fn update_pane(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        proj: &Projection,
        frame: &mut DrawingFrame,
    ) -> bool {
        let plot = proj.plot;
        let (pointer, press, modifiers, focused) = ui.input(|input| {
            (
                input.pointer.latest_pos(),
                input.pointer.press_origin(),
                input.modifiers,
                input.focused,
            )
        });

        self.pointer = pointer.filter(|point| plot.contains(*point));
        // A gesture must not outlive the conditions it began under: the card going unseen
        // (another tab), the window losing focus, or the tool being switched.
        let frame_nr = ui.ctx().cumulative_frame_nr();
        let unseen = frame_nr > self.last_frame + 1;
        if unseen {
            self.abort();
        }
        if self.move_is_overtaken(frame) {
            // A drag let go of this way must not go on to pan the plot.
            self.cancelled_drag = response.dragged();
            self.abort();
        }
        self.settle_nudge(ui, frame);
        if !focused {
            self.abort();
        }
        self.last_frame = frame_nr;
        if matches!(&self.gesture, Some(Gesture::Draft(draft)) if draft.tool != frame.tool) {
            self.abort();
        }
        // A measurement is the cursor's: another tool, a cursor that does not pick, or a window
        // that loses focus while it is being made ends it.
        if frame.tool != Tool::Cursor
            || frame.erases()
            || frame.is_inert()
            || (!focused && self.is_measuring())
        {
            self.measure = None;
        }
        if !frame.is_inert()
            && response.middle_clicked()
            && let Some(point) = click::position(ui, response, PointerButton::Middle)
                .filter(|point| plot.contains(*point))
        {
            self.middle_click(point, frame, proj);
        }
        if frame.erases() {
            self.update_eraser(ui, response, proj, frame, pointer, unseen);
            self.set_cursor(ui, pointer.filter(|_| response.hovered()), frame, plot);
            return self.claims_drag();
        }
        self.sweep = None;
        self.erase_blocked = false;
        if frame.is_inert() {
            self.update_inert(response, proj, frame, pointer);
            return false;
        }
        // A cell is selected only while its table is the one thing selected.
        if let Some((id, ..)) = self.table_cell
            && frame.selected != [id]
        {
            self.table_cell = None;
        }
        if self.table_cell.is_some() {
            crate::ui::mark_table_cell_selected(ui.ctx());
        }
        self.place_waiting_content(frame, proj);
        self.replace_picture(frame);
        self.handle_table_keys(ui, frame, proj);
        self.handle_nudge_keys(ui, frame, proj);
        self.handle_keys(ui, response, frame, proj);

        self.hover = None;
        // A drawing tool in hand picks nothing up, so nothing lights up under it.
        if self.gesture.is_none()
            && frame.tool == Tool::Cursor
            && !self.is_measuring()
            && response.hovered()
            && let Some(point) = pointer.filter(|point| plot.contains(*point))
        {
            self.hover = self.hit_test(frame, point, proj, true);
        }

        let primary = PointerButton::Primary;
        if ui.input(|input| input.pointer.primary_pressed()) {
            self.pressed = None;
            // A press and release read in one frame holds nothing down any more: it is a click.
            if (response.is_pointer_button_down_on() || response.clicked())
                && let Some((point, held)) = button_event(ui, true)
                && plot.contains(point)
            {
                self.press(point, held, frame, proj);
            }
        }
        // Only a drag begun on the plot is the drawings': one on an axis or a pane is the chart's.
        if response.drag_started_by(primary)
            && let Some(point) = press.filter(|point| plot.contains(*point))
        {
            self.begin_drag(point, modifiers, frame, proj);
        }
        if (response.dragged_by(primary) || response.drag_stopped_by(primary))
            && let Some(point) = pointer
        {
            self.measure_to(proj.clamp(point), modifiers, frame, proj);
            self.continue_drag(proj.clamp(point), modifiers, frame, proj);
        }
        if response.drag_stopped_by(primary) {
            self.cancelled_drag = false;
            let at = pointer.map(|point| proj.clamp(point));
            let held = button_event(ui, false).map_or(modifiers, |(_, held)| held);
            self.measure_drag_stopped(at, held, frame, proj);
            self.finish_drag(at, held, frame, proj);
        }
        if response.clicked()
            && let Some(point) = click::position(ui, response, primary)
                .or(pointer)
                .filter(|point| plot.contains(*point))
        {
            // A fast third click (egui counts it as a triple) is still the second click of a double.
            let double = response.double_clicked() || response.triple_clicked();
            let held = button_event(ui, false).map_or(modifiers, |(_, held)| held);
            if !self.measure_click(point, held, frame, proj) {
                self.click(point, held, double, frame, proj);
            }
        }
        if frame.is_menu_click(response)
            && let Some(point) = click::position(ui, response, PointerButton::Secondary)
                .or(pointer)
                .filter(|point| plot.contains(*point))
        {
            // A right-click takes a measurement off and opens no menu.
            if self.measure.take().is_none() {
                self.secondary_click(point, frame, proj);
            }
        }

        // A measurement started by a click follows the pointer.
        if let Some(point) = pointer.filter(|point| plot.contains(*point)) {
            self.measure_to(point, modifiers, frame, proj);
        }

        // A draft follows the pointer between clicks.
        if let Some(Gesture::Draft(draft)) = &mut self.gesture
            && !draft.dragging
            && let Some(point) = pointer.filter(|point| plot.contains(*point))
        {
            let first = baseline(&draft.placed, proj);
            let point = constrained(draft.tool, first, point, modifiers.shift, proj);
            draft.rubber = Self::anchor_for(draft.tool, point, modifiers, frame, proj);
        }

        self.set_cursor(ui, pointer.filter(|_| response.hovered()), frame, plot);
        self.claims_drag()
    }

    /// The magnet the next point placed or dragged at `point` takes, for the crosshair to show
    /// where it lands. Off where a click or drag there would snap nothing, so that ⌘/Ctrl never
    /// jerks a resting crosshair.
    pub(in crate::ui) fn hover_magnet(
        &mut self,
        frame: &DrawingFrame,
        point: Pos2,
        modifiers: egui::Modifiers,
        proj: &Projection,
    ) -> MagnetMode {
        if frame.erases() || frame.is_inert() {
            return MagnetMode::Off;
        }
        if self.is_measuring()
            || (self.gesture.is_none() && self.shift_measures(point, modifiers, frame, proj))
        {
            return Self::measure_magnet(modifiers, frame);
        }
        match &self.gesture {
            Some(Gesture::Edit(edit)) if edit.part != Part::Body => {
                Self::point_magnet(Tool::Cursor, modifiers, frame)
            }
            _ if frame.tool == Tool::Cursor => MagnetMode::Off,
            _ => Self::point_magnet(frame.tool, modifiers, frame),
        }
    }

    /// The magnet a drawing's point takes: inverted while the invert key is held; Shift holds it
    /// off, and a freehand stroke never takes it.
    fn point_magnet(tool: Tool, modifiers: egui::Modifiers, frame: &DrawingFrame) -> MagnetMode {
        if tool.spec().placement == Placement::Freehand || modifiers.shift {
            MagnetMode::Off
        } else {
            frame.magnet.inverted(modifiers.command)
        }
    }

    /// The anchor a placed or dragged point lands on: on the bar under the pointer, its price
    /// snapped by [`Self::point_magnet`].
    fn anchor_for(
        tool: Tool,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> Anchor {
        proj.bar_anchor(point, Self::point_magnet(tool, modifiers, frame))
            .0
    }

    /// The button went down on the plot with the cursor in hand: selection answers the press,
    /// not the release, so a drag of empty chart lets go of what was selected.
    fn press(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let hit = (frame.tool == Tool::Cursor)
            .then(|| self.hit_test(frame, point, proj, true))
            .flatten();
        self.pressed = Some(Press {
            point,
            modifiers,
            selected: frame.selected.clone(),
            hit,
        });
        if frame.tool != Tool::Cursor
            || self.gesture.is_some()
            || (self.measure.is_some() && !modifiers.shift)
            // The text place and the cells of the one selected drawing are part of it,
            // wherever they reach.
            || self.text_at(frame, point).is_some()
            || self.table_cell_at(frame, point, proj).is_some()
        {
            return;
        }
        let measures = self.shift_measures(point, modifiers, frame, proj);
        match hit.filter(|_| !measures) {
            Some(hit) if !frame.is_selected(hit.id) => {
                let mut selection = if modifiers.command {
                    frame.selected.clone()
                } else {
                    Vec::new()
                };
                selection.push(hit.id);
                frame.select = Some(selection);
            }
            // Even with none of this chart's selected: another chart's may be.
            None if !modifiers.command => {
                frame.select = Some(Vec::new());
            }
            _ => {}
        }
    }

    fn begin_drag(
        &mut self,
        press: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        // A drag is never followed by a click: the press ends here.
        let pressed = self.pressed.take();
        let modifiers = pressed.as_ref().map_or(modifiers, |press| press.modifiers);
        if Self::ends_measurement(frame) {
            return;
        }
        if let Some(Gesture::Draft(_)) = &self.gesture {
            // A press while a draft waits for its next anchor: the anchor lands at release.
            self.begin_press_in_draft();
            return;
        }
        if self.measure_drag_started(press, modifiers, frame, proj) {
            return;
        }
        if frame.tool == Tool::Cursor {
            let Some(hit) = pressed.and_then(|press| press.hit) else {
                // Command (Ctrl) and a drag of empty chart selects with a box; else it pans.
                if modifiers.command {
                    self.gesture = Some(Gesture::Marquee(marquee::Marquee::new(
                        press,
                        proj.pane,
                        frame.selected.clone(),
                    )));
                }
                return;
            };
            // Pressing a drawing outside the selection selects it alone, or with Command adds
            // it; inside, the selection moves together.
            let selection = if frame.is_selected(hit.id) {
                frame.selected.clone()
            } else {
                let mut selection = if modifiers.command {
                    frame.selected.clone()
                } else {
                    Vec::new()
                };
                selection.push(hit.id);
                frame.select = Some(selection.clone());
                selection
            };
            // Reshaping is of one drawing, which is left as the only one selected.
            if hit.part != Part::Body && selection != [hit.id] {
                frame.select = Some(vec![hit.id]);
            }
            if hit.locked {
                return;
            }
            let moving = hit.part == Part::Body;
            let copies = moving && modifiers.command;
            let mut originals: Vec<Drawing> = frame
                .drawings_after_commands()
                .into_iter()
                .filter(|drawing| {
                    if moving {
                        selection.contains(&drawing.id())
                            && !drawing.locked()
                            && !(copies && drawing.is_ruler())
                    } else {
                        drawing.id() == hit.id
                    }
                })
                .collect();
            if copies {
                originals = originals
                    .into_iter()
                    .map(|drawing| {
                        let id = frame.copy_id(drawing.id());
                        drawing.with_id(id)
                    })
                    .collect();
            }
            if !originals.is_empty() {
                self.gesture = Some(Gesture::Edit(Edit {
                    currents: originals.clone(),
                    originals,
                    part: hit.part,
                    press,
                    copies,
                }));
            }
            return;
        }
        Self::replace_measurement(frame);
        let tool = frame.tool;
        let anchor = Self::anchor_for(tool, press, modifiers, frame, proj);
        self.gesture = Some(Gesture::Draft(Draft {
            tool,
            placed: vec![anchor],
            rubber: anchor,
            dragging: true,
            opening_press: Some(press),
        }));
    }

    /// With Keep drawing off a tool is one-shot. The ruler's result is read after it is placed, so
    /// its one-shot ends at the next press: the measurement stays up until then, and the press
    /// puts the tool down (the workspace takes the measurement with it) instead of starting
    /// another. Reports whether it did.
    fn ends_measurement(frame: &mut DrawingFrame) -> bool {
        let ends = frame.tool == Tool::Ruler
            && !frame.keep_drawing
            && (frame.ruler_on_tab || frame.drawings.iter().any(Drawing::is_ruler));
        frame.put_down |= ends;
        ends
    }

    /// One measurement at a time, as on TradingView: with Keep drawing on, the press that starts
    /// the ruler's next measurement takes the last one off the chart.
    fn replace_measurement(frame: &mut DrawingFrame) {
        if frame.tool != Tool::Ruler {
            return;
        }
        let measured = frame.drawings.iter().filter(|drawing| drawing.is_ruler());
        frame
            .commands
            .extend(measured.map(|ruler| DrawingCommand::Remove(ruler.id())));
    }

    fn begin_press_in_draft(&mut self) {
        if let Some(Gesture::Draft(draft)) = &mut self.gesture {
            draft.dragging = true;
            draft.opening_press = None;
        }
    }

    fn continue_drag(
        &mut self,
        pointer: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        // Lifted out: what the box touches is read from the layer.
        if let Some(Gesture::Marquee(_)) = &self.gesture
            && let Some(Gesture::Marquee(mut marquee)) = self.gesture.take()
        {
            self.drag_marquee(&mut marquee, pointer, frame, proj);
            self.gesture = Some(Gesture::Marquee(marquee));
            return;
        }
        match &mut self.gesture {
            Some(Gesture::Edit(edit)) => {
                let target = match edit.part {
                    Part::Body => proj.anchor(pointer),
                    _ => Self::anchor_for(Tool::Cursor, pointer, modifiers, frame, proj),
                };
                edit.currents = edit
                    .originals
                    .iter()
                    .map(|original| {
                        let edited = edit::edited(
                            original,
                            edit.part,
                            edit.press,
                            pointer,
                            target,
                            proj,
                            modifiers.shift,
                        );
                        // Shift holds a Gann square's ratio of price to time while a corner moves.
                        if modifiers.shift {
                            edit::keep_ratio(original, edited, edit.part, proj)
                        } else {
                            edited
                        }
                    })
                    .collect();
            }
            Some(Gesture::Draft(draft)) if draft.dragging => {
                let tool = draft.tool;
                if tool.spec().placement == Placement::Freehand {
                    let anchor = Self::anchor_for(tool, pointer, modifiers, frame, proj);
                    draft.rubber = anchor;
                    // Measured sample to sample: a pointer resting beside its bar's middle
                    // adds nothing.
                    let far_enough = draft.placed.last().is_none_or(|last| {
                        proj.point(*last).distance(proj.point(anchor)) >= BRUSH_MIN_STEP
                    });
                    if far_enough && draft.placed.len() < MAX_POINTS {
                        draft.placed.push(anchor);
                    }
                } else {
                    let first = baseline(&draft.placed, proj);
                    let point = constrained(tool, first, pointer, modifiers.shift, proj);
                    draft.rubber = Self::anchor_for(tool, point, modifiers, frame, proj);
                }
            }
            _ => {}
        }
    }

    fn finish_drag(
        &mut self,
        at: Option<Pos2>,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        match self.gesture.take() {
            // The selection followed the box; letting go only takes the box away.
            Some(Gesture::Marquee(_)) => {}
            Some(Gesture::Edit(edit)) if edit.copies => {
                frame.select = Some(edit.currents.iter().map(Drawing::id).collect());
                for mut copy in edit.currents {
                    copy.set_locked(false);
                    frame.commands.push(DrawingCommand::Add(copy));
                }
            }
            Some(Gesture::Edit(edit)) => frame.store_move(moved(edit.originals, edit.currents)),
            Some(Gesture::Draft(mut draft)) if draft.dragging => {
                draft.dragging = false;
                let tool = draft.tool;
                let placement = tool.spec().placement;
                if placement == Placement::Freehand {
                    self.commit_draft(draft, false, frame, proj);
                    return;
                }
                if placement == Placement::Single {
                    // Pressed and let go (with a wobble): the anchor is where it was pressed.
                    self.commit_draft(draft, false, frame, proj);
                    return;
                }
                let first = baseline(&draft.placed, proj);
                let release = at.map(|point| {
                    let point = constrained(tool, first, point, modifiers.shift, proj);
                    Self::anchor_for(tool, point, modifiers, frame, proj)
                });
                let opening = draft.opening_press;
                let dragged_far =
                    opening
                        .zip(at.zip(release))
                        .is_some_and(|(press, (at, anchor))| {
                            dragged_apart(press, at, draft.placed[0], anchor, proj)
                        });
                if let Some(anchor) = release
                    && (dragged_far || opening.is_none())
                {
                    draft.placed.push(anchor);
                }
                draft.rubber = release.unwrap_or(draft.rubber);
                self.after_placement(draft, frame, proj);
            }
            other => self.gesture = other,
        }
    }

    /// A draft has gained anchors: commit it if it is complete, else keep waiting.
    fn after_placement(&mut self, draft: Draft, frame: &mut DrawingFrame, proj: &Projection) {
        match draft.tool.spec().placement {
            Placement::Points(count) if draft.placed.len() >= usize::from(count) => {
                self.commit_draft(draft, false, frame, proj);
            }
            Placement::Open { .. } if draft.placed.len() >= MAX_POINTS => {
                self.commit_draft(draft, false, frame, proj);
            }
            _ => self.gesture = Some(Gesture::Draft(draft)),
        }
    }

    fn click(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        double: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        if Self::ends_measurement(frame) {
            return;
        }
        // A click while a draft waits for its next anchor.
        if let Some(Gesture::Draft(mut draft)) = self.gesture.take() {
            let tool = draft.tool;
            if is_open(tool) {
                if double {
                    // The first click of the double click already placed the last vertex.
                    self.finish_open(draft, false, frame, proj);
                    return;
                }
                // A click on the first vertex lands on it, however wide the bar it stands on.
                let landing = proj.point(Self::anchor_for(tool, point, modifiers, frame, proj));
                let closes = matches!(tool.spec().placement, Placement::Open { closable: true })
                    && draft.placed.len() >= 3
                    && draft.placed.first().is_some_and(|first| {
                        let first = proj.point(*first);
                        first.distance(point).min(first.distance(landing)) <= CLOSE_RADIUS
                    });
                if closes {
                    self.finish_open(draft, true, frame, proj);
                    return;
                }
            }
            let first = baseline(&draft.placed, proj);
            let point = constrained(tool, first, point, modifiers.shift, proj);
            draft
                .placed
                .push(Self::anchor_for(tool, point, modifiers, frame, proj));
            draft.dragging = false;
            self.after_placement(draft, frame, proj);
            return;
        }
        match frame.tool {
            Tool::Cursor => {
                let Some(press) = self.pressed.take() else {
                    return;
                };
                let (point, modifiers, before) = (press.point, press.modifiers, press.selected);
                // A click on a cell of the table that was already the one selected selects it;
                // a second edits it.
                if !modifiers.command
                    && let Some((id, row, column)) = self.table_cell_at(frame, point, proj)
                    && before == [id]
                {
                    self.table_cell = Some((id, row, column));
                    if double {
                        self.begin_cell_edit(id, row, column, None, frame, proj);
                    }
                    return;
                }
                // A click on the text place of the drawing that was already the one selected
                // edits its text, ahead of whatever line the text sits on.
                if !modifiers.command
                    && let Some(id) = self.text_at(frame, point)
                    && before == [id]
                    && self.begin_text_edit(id, frame, proj)
                {
                    return;
                }
                let hit = press.hit;
                if !modifiers.command {
                    self.toggle_notes(hit, point, frame, proj);
                }
                // Command (Ctrl) adds and takes away; a plain click, with Shift or not, selects
                // the one drawing.
                let selection = match (hit, modifiers.command) {
                    (Some(hit), true) => {
                        let mut selection = before;
                        if let Some(index) = selection.iter().position(|id| *id == hit.id) {
                            selection.remove(index);
                        } else {
                            selection.push(hit.id);
                        }
                        Some(selection)
                    }
                    (Some(hit), false) => Some(vec![hit.id]),
                    // Command on empty chart keeps the selection, whichever chart it is on.
                    (None, true) => None,
                    (None, false) => Some(Vec::new()),
                };
                if let Some(selection) = selection {
                    frame.select = Some(selection);
                }
                if double
                    && let Some(hit) = hit
                    && !hit.locked
                {
                    // A pin's note is written where it opens; the rest open their properties.
                    let in_place = frame.drawings.iter().any(|drawing| {
                        drawing.id() == hit.id
                            && drawing.edits_text_in_place()
                            && drawing
                                .tool()
                                .is_some_and(|tool| tool.caps().has(Caps::COLLAPSIBLE))
                    });
                    if !(in_place && self.begin_text_edit(hit.id, frame, proj)) {
                        frame.open_properties = Some(hit.id);
                    }
                }
            }
            tool => {
                Self::replace_measurement(frame);
                let anchor = Self::anchor_for(tool, point, modifiers, frame, proj);
                let draft = Draft {
                    tool,
                    placed: vec![anchor],
                    rubber: anchor,
                    dragging: false,
                    opening_press: None,
                };
                match tool.spec().placement {
                    // One click is the whole gesture for a dot and for a marker.
                    Placement::Freehand | Placement::Single => {
                        self.commit_draft(draft, false, frame, proj);
                    }
                    _ => self.gesture = Some(Gesture::Draft(draft)),
                }
            }
        }
    }

    /// A click on a pin opens its note, or shuts it when it is open; a click anywhere else shuts
    /// every note, except on the open note itself.
    fn toggle_notes(
        &mut self,
        hit: Option<Hit>,
        point: Pos2,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        let pin = hit.and_then(|hit| {
            frame
                .drawings
                .iter()
                .find(|drawing| drawing.id() == hit.id)
                .filter(|drawing| {
                    drawing
                        .tool()
                        .is_some_and(|tool| tool.caps().has(Caps::COLLAPSIBLE))
                })
        });
        let Some(pin) = pin else {
            self.open_notes.clear();
            return;
        };
        let id = pin.id();
        let was_open = self.open_notes.contains(&id);
        let on_note = was_open
            && self
                .screen(pin, proj)
                .and_then(|screen| screen.popup.as_ref().map(|popup| popup.rect))
                .is_some_and(|rect| rect.contains(point));
        self.open_notes.clear();
        if was_open == on_note {
            // Opened, or the note itself was clicked and stays as it is.
            self.open_notes.insert(id);
        }
    }

    fn secondary_click(&mut self, point: Pos2, frame: &mut DrawingFrame, proj: &Projection) {
        self.open_menu(point, frame, proj);
    }

    /// Removes the drawing under the pointer, or the whole selection when it is part of it, as
    /// TradingView does, whatever tool is held. A locked drawing is not a target. Not while a drag or an Eraser sweep holds the drawings.
    fn middle_click(&mut self, point: Pos2, frame: &mut DrawingFrame, proj: &Projection) {
        if self.sweep.is_some() || matches!(self.gesture, Some(Gesture::Edit(_))) {
            frame.middle_claimed = true;
            return;
        }
        let hit = self.hit_test(frame, point, proj, true);
        frame.middle_claimed = hit.is_some();
        let Some(hit) = hit.filter(|hit| !hit.locked) else {
            return;
        };
        let ids = if frame.is_selected(hit.id) {
            frame.selected.clone()
        } else {
            vec![hit.id]
        };
        frame.remove(&ids);
    }

    /// The held tool is being put down (a right-click on the plot or a script pane): an open
    /// shape (a polyline's documented alternative to a double-click) with two or more vertices
    /// is finished, and anything else half placed is let go.
    pub(in crate::ui) fn release(&mut self, frame: &mut DrawingFrame, proj: &Projection) {
        if let Some(Gesture::Draft(draft)) = self.gesture.take()
            && is_open(draft.tool)
            && draft.placed.len() >= 2
        {
            self.finish_open(draft, false, frame, proj);
        }
    }

    /// Finishes a path or polyline: commits it when it has enough vertices, else drops it.
    fn finish_open(
        &mut self,
        mut draft: Draft,
        closed: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        // A double-click lands two clicks on one spot; keep one vertex.
        if let [.., previous, last] = draft.placed[..]
            && proj.point(previous).distance(proj.point(last)) < 2.0
        {
            draft.placed.pop();
        }
        self.commit_draft(draft, closed, frame, proj);
    }

    /// Turns a draft into a committed drawing (one command, one undo step), or drops it when
    /// its anchors make no shape.
    fn commit_draft(
        &mut self,
        draft: Draft,
        closed: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        self.gesture = None;
        let tool = draft.tool;
        let anchors = draft.placed;
        // Anchors that all land within a couple of pixels of the first make a shape nobody
        // can see or grab: treat the gesture as a mis-click.
        let spec = tool.spec();
        if matches!(
            spec.placement,
            Placement::Points(_) | Placement::Open { .. }
        ) && let Some(first) = anchors.first().map(|anchor| proj.point(*anchor))
            && anchors
                .iter()
                .all(|anchor| proj.point(*anchor).distance(first) < MIN_EXTENT)
        {
            return;
        }
        let id = frame.id_for(proj.pane);
        let built = if tool.caps().has(Caps::CONTENT) {
            // What was chosen is dropped where the click was: a picture at its own size, brought
            // to fit the plot.
            let Some(content) = frame.pending_content.clone() else {
                return;
            };
            // A dropped or pasted one is put in the plot's middle, not on a bar.
            let Some(first) = anchors.first().map(|anchor| proj.exact_point(*anchor)) else {
                return;
            };
            // Where its top-left corner goes, and (for a picture) the size the plot allows it.
            let (corner, content) = match content {
                crate::model::annotation::image_content::Content::Image(mut picture) => {
                    let rect = placed_rect(&picture, first, proj.plot);
                    picture.size = [rect.width(), rect.height()];
                    (
                        proj.anchor(rect.left_top()),
                        crate::model::annotation::image_content::Content::Image(picture),
                    )
                }
                crate::model::annotation::image_content::Content::Link(card) => {
                    let rect = placed_card_rect(&card, first, proj.plot);
                    (
                        proj.anchor(rect.left_top()),
                        crate::model::annotation::image_content::Content::Link(card),
                    )
                }
            };
            Drawing::build_with(tool, id, &[corner], frame.style_for(tool), &content)
        } else if tool.caps().has(Caps::POSITION) && anchors.len() == 1 {
            // A position is a click: its target, stop and width come from what is on screen.
            forecast_shapes::sized_position(tool, anchors[0], proj)
                .and_then(|sized| Drawing::build(tool, id, &sized, frame.style_for(tool)))
        } else if tool.caps().has(Caps::BARS) {
            // A bars pattern copies the bars the chart draws between its first two clicks and sets
            // them down at the third.
            forecast_shapes::captured_pattern(&anchors, frame.daily, proj)
                .and_then(|geometry| Drawing::from_geometry(id, geometry, frame.style_for(tool)))
        } else {
            Drawing::build(tool, id, &anchors, frame.style_for(tool))
        };
        let Some(mut drawing) = built else {
            return;
        };
        drawing.smooth_stroke();
        drawing.set_pane(proj.pane);
        if closed && let Some(Geometry::Polyline { closed, .. }) = drawing.geometry_mut() {
            *closed = true;
        }
        frame.id_used(proj.pane);
        if tool.caps().has(Caps::TEXT_FIRST) {
            // Nothing without its text: the editor opens, and the drawing is added with what is
            // typed. Escape leaves nothing behind.
            self.begin_draft_text_edit(drawing, frame, proj);
        } else {
            frame.commands.push(DrawingCommand::Add(drawing));
            frame.select = Some(vec![id]);
            if tool.caps().has(Caps::TABLE) {
                // Its first cell takes the keyboard as soon as the table is on the chart.
                self.pending_cell = Some((id, 0));
            }
        }
        if frame.hide_all {
            frame.reveal_all = true;
        }
        if tool.caps().has(Caps::CONTENT) {
            // What was chosen is used up: the next one is chosen again.
            frame.content_used = true;
            frame.put_down = true;
        } else if !frame.keep_drawing && tool != Tool::Ruler {
            // The ruler is read once placed, so its one-shot ends at the next press instead
            // (`ends_measurement`).
            frame.put_down = true;
        }
    }
}

/// Whether a tool collects any number of vertices (a path or polyline).
fn is_open(tool: Tool) -> bool {
    matches!(tool.spec().placement, Placement::Open { .. })
}
