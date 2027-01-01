//! Placing a drawing: the draft that follows the pointer, and turning it into a drawing.

use super::aim::{anchor_for, baseline, constrained, dragged_apart};
use super::content::{placed_card_rect, placed_rect};
use super::{DrawingFrame, DrawingLayer, Gesture, Projection, forecast_shapes};
use crate::model::annotation::image_content::Content;
use crate::model::{Anchor, Caps, Drawing, DrawingCommand, Geometry, MAX_POINTS, Placement, Tool};
use eframe::egui::{self, Pos2};

/// Brush samples closer than this (px) to the previous one are dropped. TradingView takes one every
/// 2 px (measured 2026-12-05); just under, so that a 2 px move still counts after the trip through
/// the price and back.
const BRUSH_MIN_STEP: f32 = 1.99;
/// A click this near (px) the first vertex of an open shape closes it.
pub(super) const CLOSE_RADIUS: f32 = 9.0;
/// A drawing whose anchors all lie within this many px of its first is not made.
pub(super) const MIN_EXTENT: f32 = 2.0;

/// A drawing being placed.
pub(super) struct Draft {
    pub(super) tool: Tool,
    /// The anchors placed so far (for a freehand stroke, every sample).
    pub(super) placed: Vec<Anchor>,
    /// Where the next anchor would land: follows the pointer.
    pub(super) rubber: Anchor,
    /// The button is held from the press that began this draft.
    pub(super) dragging: bool,
    /// Where the button went down, while it is still the press that began this draft.
    opening_press: Option<Pos2>,
}

impl Draft {
    /// A draft that begins at `anchor`. `press` is where the button went down, when a drag may
    /// still come of it; `None` for a click.
    pub(super) fn new(tool: Tool, anchor: Anchor, press: Option<Pos2>) -> Self {
        Self {
            tool,
            placed: vec![anchor],
            rubber: anchor,
            dragging: press.is_some(),
            opening_press: press,
        }
    }

    /// The anchor `point` gives this draft, its shape held by Shift.
    fn aim(
        &self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> Anchor {
        let first = baseline(&self.placed, proj);
        let point = constrained(self.tool, first, point, modifiers.shift, proj);
        anchor_for(self.tool, point, modifiers, frame, proj)
    }

    /// A press while the draft waits for its next anchor: the anchor lands at release.
    pub(super) fn press_next(&mut self) {
        self.dragging = true;
        self.opening_press = None;
    }

    /// The next anchor follows the pointer.
    pub(super) fn follow(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        self.rubber = self.aim(point, modifiers, frame, proj);
    }

    /// A freehand stroke takes the spot it has reached. Measured sample to sample: a pointer
    /// resting beside its bar's middle adds nothing.
    pub(super) fn sample(&mut self, proj: &Projection) {
        let far_enough = self.placed.last().is_none_or(|last| {
            proj.point(*last).distance(proj.point(self.rubber)) >= BRUSH_MIN_STEP
        });
        if far_enough && self.placed.len() < MAX_POINTS {
            self.placed.push(self.rubber);
        }
    }

    pub(super) fn is_freehand(&self) -> bool {
        self.tool.spec().placement == Placement::Freehand
    }

    /// Whether a click at `point`, whose anchor is `landing`, closes the shape. A click on the
    /// first vertex lands on it, however wide the bar it stands on.
    fn closes_at(&self, point: Pos2, landing: Anchor, proj: &Projection) -> bool {
        matches!(
            self.tool.spec().placement,
            Placement::Open { closable: true }
        ) && self.placed.len() >= 3
            && self.placed.first().is_some_and(|first| {
                let first = proj.point(*first);
                let landing = proj.point(landing);
                first.distance(point).min(first.distance(landing)) <= CLOSE_RADIUS
            })
    }

    /// Whether the anchors all land within a couple of pixels of the first: a shape nobody can
    /// see or grab, so the gesture was a mis-click.
    fn is_speck(&self, proj: &Projection) -> bool {
        matches!(
            self.tool.spec().placement,
            Placement::Points(_) | Placement::Open { .. }
        ) && self.placed.first().is_some_and(|first| {
            let first = proj.point(*first);
            self.placed
                .iter()
                .all(|anchor| proj.point(*anchor).distance(first) < MIN_EXTENT)
        })
    }

    /// The drawing the anchors make, or `None` when they make none.
    fn build(&self, id: u64, frame: &DrawingFrame, proj: &Projection) -> Option<Drawing> {
        let (tool, style) = (self.tool, frame.style_for(self.tool));
        let caps = tool.caps();
        if caps.has(Caps::CONTENT) {
            let (corner, content) = self.place_content(frame, proj)?;
            Drawing::build_with(tool, id, &[corner], style, &content)
        } else if caps.has(Caps::POSITION) && self.placed.len() == 1 {
            // A position is a click: its target, stop and width come from what is on screen.
            let sized = forecast_shapes::sized_position(tool, self.placed[0], proj)?;
            Drawing::build(tool, id, &sized, style)
        } else if caps.has(Caps::BARS) {
            // A bars pattern copies the bars the chart draws between its first two clicks and
            // sets them down at the third.
            let bars = forecast_shapes::captured_pattern(&self.placed, frame.daily, proj)?;
            Drawing::from_geometry(id, bars, style)
        } else {
            Drawing::build(tool, id, &self.placed, style)
        }
    }

    /// What was chosen is dropped where the click was: the anchor of its top-left corner, and the
    /// content itself, a picture at its own size brought to fit the plot.
    fn place_content(&self, frame: &DrawingFrame, proj: &Projection) -> Option<(Anchor, Content)> {
        let mut content = frame.pending_content.clone()?;
        // A dropped or pasted one is put in the plot's middle, not on a bar.
        let at = proj.exact_point(*self.placed.first()?);
        let rect = match &mut content {
            Content::Image(picture) => {
                let rect = placed_rect(picture, at, proj.plot);
                picture.size = [rect.width(), rect.height()];
                rect
            }
            Content::Link(card) => placed_card_rect(card, at, proj.plot),
        };
        Some((proj.anchor(rect.left_top()), content))
    }
}

/// Whether a tool collects any number of vertices (a path or polyline).
pub(super) fn is_open(tool: Tool) -> bool {
    matches!(tool.spec().placement, Placement::Open { .. })
}

/// With Keep drawing off a tool is one-shot. The ruler's result is read after it is placed, so
/// its one-shot ends at the next press: the measurement stays up until then, and the press
/// puts the tool down (the workspace takes the measurement with it) instead of starting
/// another. Reports whether it did.
pub(super) fn ends_measurement(frame: &mut DrawingFrame) -> bool {
    let ends = frame.tool == Tool::Ruler
        && !frame.keep_drawing
        && (frame.ruler_on_tab || frame.drawings.iter().any(Drawing::is_ruler));
    frame.put_down |= ends;
    ends
}

/// One measurement at a time, as on TradingView: with Keep drawing on, the press that starts
/// the ruler's next measurement takes the last one off the chart.
pub(super) fn replace_measurement(frame: &mut DrawingFrame) {
    if frame.tool != Tool::Ruler {
        return;
    }
    let measured = frame.drawings.iter().filter(|drawing| drawing.is_ruler());
    frame
        .commands
        .extend(measured.map(|ruler| DrawingCommand::Remove(ruler.id())));
}

impl DrawingLayer {
    /// A press on the plot with a tool in hand begins a draft there.
    pub(super) fn press_first_anchor(
        &mut self,
        press: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        replace_measurement(frame);
        let anchor = anchor_for(frame.tool, press, modifiers, frame, proj);
        self.gesture = Some(Gesture::Draft(Draft::new(frame.tool, anchor, Some(press))));
    }

    /// A click with a tool in hand places the first anchor.
    pub(super) fn click_first_anchor(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        replace_measurement(frame);
        let tool = frame.tool;
        let draft = Draft::new(tool, anchor_for(tool, point, modifiers, frame, proj), None);
        match tool.spec().placement {
            // One click is the whole gesture for a dot and for a marker.
            Placement::Freehand | Placement::Single => {
                self.commit_draft(draft, false, frame, proj);
            }
            _ => self.gesture = Some(Gesture::Draft(draft)),
        }
    }

    /// A click while a draft waits for its next anchor.
    pub(super) fn click_next_anchor(
        &mut self,
        mut draft: Draft,
        point: Pos2,
        modifiers: egui::Modifiers,
        double: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let landing = draft.aim(point, modifiers, frame, proj);
        if double && is_open(draft.tool) {
            // The first click of the double click already placed the last vertex.
            self.finish_open(draft, false, frame, proj);
        } else if draft.closes_at(point, landing, proj) {
            self.finish_open(draft, true, frame, proj);
        } else {
            draft.placed.push(landing);
            draft.dragging = false;
            self.after_placement(draft, frame, proj);
        }
    }

    /// The button came up, at `at`, from the drag that was placing an anchor of `draft`.
    pub(super) fn drop_anchor(
        &mut self,
        mut draft: Draft,
        at: Option<Pos2>,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        draft.dragging = false;
        if matches!(
            draft.tool.spec().placement,
            Placement::Freehand | Placement::Single
        ) {
            // A stroke has its samples. A single anchor pressed and let go (with a wobble) is
            // where it was pressed.
            self.commit_draft(draft, false, frame, proj);
            return;
        }
        if let Some(at) = at {
            let release = draft.aim(at, modifiers, frame, proj);
            // The press that began the draft places a second anchor only if it went somewhere.
            let places = draft
                .opening_press
                .is_none_or(|press| dragged_apart(press, at, draft.placed[0], release, proj));
            if places {
                draft.placed.push(release);
            }
            draft.rubber = release;
        }
        self.after_placement(draft, frame, proj);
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
    pub(super) fn finish_open(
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
    pub(super) fn commit_draft(
        &mut self,
        draft: Draft,
        closed: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        self.gesture = None;
        if draft.is_speck(proj) {
            return;
        }
        let id = frame.id_for(proj.pane);
        let Some(mut drawing) = draft.build(id, frame, proj) else {
            return;
        };
        drawing.smooth_stroke();
        drawing.set_pane(proj.pane);
        if closed && let Some(Geometry::Polyline { closed, .. }) = drawing.geometry_mut() {
            *closed = true;
        }
        frame.id_used(proj.pane);
        let caps = draft.tool.caps();
        if caps.has(Caps::TEXT_FIRST) {
            // Nothing without its text: the editor opens, and the drawing is added with what is
            // typed. Escape leaves nothing behind.
            self.begin_draft_text_edit(drawing, frame, proj);
        } else {
            frame.commands.push(DrawingCommand::Add(drawing));
            frame.select = Some(vec![id]);
            if caps.has(Caps::TABLE) {
                // Its first cell takes the keyboard as soon as the table is on the chart.
                self.pending_cell = Some((id, 0));
            }
        }
        if frame.hide_all {
            frame.reveal_all = true;
        }
        if caps.has(Caps::CONTENT) {
            // What was chosen is used up: the next one is chosen again.
            frame.content_used = true;
            frame.put_down = true;
        } else if !frame.keep_drawing && draft.tool != Tool::Ruler {
            // The ruler is read once placed, so its one-shot ends at the next press instead
            // (`ends_measurement`).
            frame.put_down = true;
        }
    }
}
