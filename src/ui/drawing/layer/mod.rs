//! The drawing layer of a chart card: projects anchors onto the plot, hit-tests, runs the draw and
//! edit gestures and paints. It never mutates the drawing model; it reports changes as
//! `DrawingCommand`s in a `DrawingFrame` that the workspace applies through its undo stack.
//!
//! One interaction controller serves every tool. A tool's [`Placement`] says how its anchors
//! arrive (a freehand drag, one click, a fixed number of points, or any number finished by a
//! gesture); its [`Caps`](crate::model::Caps) say which style controls it has. Nothing below
//! branches on the tool for pointer handling.

mod actions;
mod aim;
mod arrow_shapes;
mod content;
mod draft;
mod drag;
mod draw;
mod edit;
mod erase;
mod fib_shapes;
#[cfg(test)]
mod fib_tests;
mod figure_shapes;
mod forecast_shapes;
#[cfg(test)]
mod forecast_tests;
mod freehand_shapes;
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
mod select;
mod shape;
mod snap;
mod style_controls;
mod table_shapes;
#[cfg(test)]
mod tests;
mod text;
mod text_edit;
#[cfg(test)]
mod text_gap_tests;
mod toolbar;
mod volume_shapes;

use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::synced::{FIRST_ID, Reach, SyncedDrawing};
use crate::model::drawings::template::TemplateBook;
use crate::model::{Anchor, CursorMode, Drawing, DrawingCommand, MagnetMode, Tool};
use crate::ui::chart::canvas::Backdrop;
use crate::ui::kit::click;
use crate::ui::theme;
use aim::{constrained, dragged_apart, snaps_angle};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use draft::{Draft, MIN_EXTENT, ends_measurement, is_open};
use drag::{Edit, moved};
use eframe::egui::{self, CursorIcon, PointerButton, Pos2, Rect, Response};
pub(in crate::ui) use paint::Pass;
use pick::Hit;
pub(in crate::ui) use projection::Projection;
use projection::ProjectionKey;
use select::Press;
use shape::Screen;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
pub(in crate::ui) use text::TextMeasure;
pub(in crate::ui) use toolbar::toolbar_layer;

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
    /// Where each drawing's text and labels were last painted, for finding them with a click.
    painted: HashMap<u64, draw::Painted>,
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

/// The pointer as this frame's input leaves it.
struct Pointer {
    at: Option<Pos2>,
    /// `at`, while it is over the plot.
    on_plot: Option<Pos2>,
    /// Where the button held went down.
    press: Option<Pos2>,
    modifiers: egui::Modifiers,
    /// The window has the focus.
    focused: bool,
}

impl Pointer {
    fn read(ui: &egui::Ui, plot: Rect) -> Self {
        ui.input(|input| {
            let at = input.pointer.latest_pos();
            Self {
                at,
                on_plot: at.filter(|point| plot.contains(*point)),
                press: input.pointer.press_origin(),
                modifiers: input.modifiers,
                focused: input.focused,
            }
        })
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
        let pointer = Pointer::read(ui, proj.plot);
        let hovering = pointer.at.filter(|_| response.hovered());
        self.pointer = pointer.on_plot;
        let unseen = self.drop_stale_gestures(ui, response, frame);
        self.drop_stale_measure(pointer.focused, frame);
        if !frame.is_inert()
            && response.middle_clicked()
            && let Some(point) = click::position(ui, response, PointerButton::Middle)
                .filter(|point| proj.plot.contains(*point))
        {
            self.middle_click(point, frame, proj);
        }
        if frame.erases() {
            self.update_eraser(ui, response, proj, frame, pointer.at, unseen);
            self.set_cursor(ui, hovering, frame, proj.plot);
            return self.claims_drag();
        }
        self.sweep = None;
        self.erase_blocked = false;
        if frame.is_inert() {
            self.update_inert(response, proj, frame, pointer.at);
            return false;
        }
        self.keep_table_cell(ui, frame);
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
            && let Some(point) = pointer.on_plot
        {
            self.hover = self.hit_test(frame, point, proj, true);
        }

        self.read_press(ui, response, frame, proj);
        self.read_drag(ui, response, &pointer, frame, proj);
        self.read_click(ui, response, &pointer, frame, proj);
        self.read_menu_click(ui, response, &pointer, frame, proj);
        self.follow_pointer(&pointer, frame, proj);
        self.set_cursor(ui, hovering, frame, proj.plot);
        self.claims_drag()
    }

    /// A gesture must not outlive the conditions it began under: the card going unseen (another
    /// tab), the window losing focus, its drawings changing, or the tool being switched. Returns
    /// whether the card was unseen since it last ran.
    fn drop_stale_gestures(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        frame: &mut DrawingFrame,
    ) -> bool {
        let frame_nr = ui.ctx().cumulative_frame_nr();
        let unseen = frame_nr > self.last_frame + 1;
        self.last_frame = frame_nr;
        if unseen {
            self.abort();
        }
        if self.move_is_overtaken(frame) {
            // A drag let go of this way must not go on to pan the plot.
            self.cancelled_drag = response.dragged();
            self.abort();
        }
        self.settle_nudge(ui, frame);
        if !ui.input(|input| input.focused) {
            self.abort();
        }
        if matches!(&self.gesture, Some(Gesture::Draft(draft)) if draft.tool != frame.tool) {
            self.abort();
        }
        unseen
    }

    /// A measurement is the cursor's: another tool, a cursor that does not pick, or a window that
    /// loses focus while it is being made ends it.
    fn drop_stale_measure(&mut self, focused: bool, frame: &DrawingFrame) {
        if frame.tool != Tool::Cursor
            || frame.erases()
            || frame.is_inert()
            || (!focused && self.is_measuring())
        {
            self.measure = None;
        }
    }

    /// A cell is selected only while its table is the one thing selected.
    fn keep_table_cell(&mut self, ui: &egui::Ui, frame: &DrawingFrame) {
        self.table_cell = self.table_cell.filter(|(id, ..)| frame.selected == [*id]);
        if self.table_cell.is_some() {
            crate::ui::mark_table_cell_selected(ui.ctx());
        }
    }

    /// The primary button going down on the plot.
    fn read_press(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        if !ui.input(|input| input.pointer.primary_pressed()) {
            return;
        }
        self.pressed = None;
        // A press and release read in one frame holds nothing down any more: it is a click.
        if (response.is_pointer_button_down_on() || response.clicked())
            && let Some((point, held)) = button_event(ui, true)
            && proj.plot.contains(point)
        {
            self.press(point, held, frame, proj);
        }
    }

    /// The primary button's drag: its start, each move and letting go, which may all be read in
    /// one frame.
    fn read_drag(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        pointer: &Pointer,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let primary = PointerButton::Primary;
        let modifiers = pointer.modifiers;
        let at = pointer.at.map(|point| proj.clamp(point));
        // Only a drag begun on the plot is the drawings': one on an axis or a pane is the chart's.
        if response.drag_started_by(primary)
            && let Some(point) = pointer.press.filter(|point| proj.plot.contains(*point))
        {
            self.begin_drag(point, modifiers, frame, proj);
        }
        let stopped = response.drag_stopped_by(primary);
        if (response.dragged_by(primary) || stopped)
            && let Some(point) = at
        {
            self.measure_to(point, modifiers, frame, proj);
            self.continue_drag(point, modifiers, frame, proj);
        }
        if stopped {
            self.cancelled_drag = false;
            let held = button_event(ui, false).map_or(modifiers, |(_, held)| held);
            self.measure_drag_stopped(at, held, frame, proj);
            self.finish_drag(at, held, frame, proj);
        }
    }

    /// The primary button's click: a measurement's, the draft's next anchor, the cursor's or a
    /// tool's first anchor, in that order.
    fn read_click(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        pointer: &Pointer,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        if !response.clicked() {
            return;
        }
        let Some(point) = click::position(ui, response, PointerButton::Primary)
            .or(pointer.at)
            .filter(|point| proj.plot.contains(*point))
        else {
            return;
        };
        // A fast third click (egui counts it as a triple) is still the second click of a double.
        let double = response.double_clicked() || response.triple_clicked();
        let held = button_event(ui, false).map_or(pointer.modifiers, |(_, held)| held);
        if self.measure_click(point, held, frame, proj) || ends_measurement(frame) {
            return;
        }
        match self.gesture.take() {
            Some(Gesture::Draft(draft)) => {
                self.click_next_anchor(draft, point, held, double, frame, proj);
            }
            _ if frame.tool == Tool::Cursor => self.click_cursor(double, frame, proj),
            _ => self.click_first_anchor(point, held, frame, proj),
        }
    }

    fn read_menu_click(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        pointer: &Pointer,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        if frame.is_menu_click(response)
            && let Some(point) = click::position(ui, response, PointerButton::Secondary)
                .or(pointer.at)
                .filter(|point| proj.plot.contains(*point))
            // A right-click takes a measurement off and opens no menu.
            && self.measure.take().is_none()
        {
            self.open_menu(point, frame, proj);
        }
    }

    /// A measurement started by a click and a draft follow the pointer between clicks.
    fn follow_pointer(&mut self, pointer: &Pointer, frame: &DrawingFrame, proj: &Projection) {
        let Some(point) = pointer.on_plot else {
            return;
        };
        self.measure_to(point, pointer.modifiers, frame, proj);
        if let Some(Gesture::Draft(draft)) = &mut self.gesture
            && !draft.dragging
        {
            draft.follow(point, pointer.modifiers, frame, proj);
        }
    }
}
