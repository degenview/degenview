//! Painting a pane's drawings, what is being worked on, and the marks they put on the axes.

use super::draft::CLOSE_RADIUS;
use super::edit::Part;
use super::pick::ruler_rect;
use super::{
    Draft, DrawingFrame, DrawingLayer, Gesture, Projection, draw, forecast_shapes, shape, text_edit,
};
use crate::model::{Anchor, Caps, Drawing, Geometry, Placement, Tool};
use crate::ui::chart::canvas::Backdrop;
use crate::ui::chart::{price_text, time_tag};
use crate::ui::drawing::render::{self, RulerReadout};
use crate::ui::theme;
use eframe::egui::{self, Painter, Rect};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What a call to paint a pane's drawings paints.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui) enum Pass {
    /// Everything: the price plot, whose drawings go over its candles.
    All,
    /// The shapes alone, for a script pane to paint its plots over.
    Under,
    /// What goes over a script's plots: handles, the draft, the measurement.
    Over,
}

/// How a drawing is painted: lit by hover or selection, with its handles, or as a draft.
#[derive(Clone, Copy)]
struct Marks {
    emphasized: bool,
    with_handles: bool,
    draft: bool,
}

/// The pane being painted and the pass over it.
#[derive(Clone, Copy)]
struct Stage<'a> {
    /// Clipped to the plot.
    painter: &'a Painter,
    proj: &'a Projection<'a>,
    pass: Pass,
    backdrop: Backdrop,
}

impl Stage<'_> {
    /// What a selected or hovered drawing is held by: its handles, or a frame when it is locked.
    fn grips(&self, screen: &shape::Screen, locked: bool) {
        if locked {
            draw::paint_locked_frame(self.painter, screen.bounds, self.backdrop);
        } else {
            draw::paint_handles(self.painter, screen, self.backdrop);
        }
    }
}

impl DrawingLayer {
    /// Asks for a tag on an axis. A price on one pane, and a time, are each tagged once.
    fn add_tag(&mut self, pane: Option<u64>, tag: shape::Tag) {
        let known = self.tags.iter().any(|(_, known)| match (known, &tag) {
            (shape::Tag::Time { time_ms: a, .. }, shape::Tag::Time { time_ms: b, .. }) => a == b,
            _ => false,
        }) || matches!(tag, shape::Tag::Price { price, .. } if self.tags.iter().any(|(on, known)| {
            *on == pane && matches!(known, shape::Tag::Price { price: known, .. } if *known == price)
        }));
        if !known {
            self.tags.push((pane, tag));
        }
    }

    /// Marks the selected drawing's points on the axes: a tag for each price and time, and the
    /// stretch between them. Taken from the points, so it stays with the drawing scrolled out
    /// of sight.
    pub(super) fn mark_axes(&mut self, proj: &Projection, drawing: &Drawing) {
        let color = drawing.style().map_or_else(
            || theme::text_secondary().to_array(),
            |style| style.stroke.color,
        );
        let color = [color[0], color[1], color[2], u8::MAX];
        let (times, prices) = drawing.axis_values();
        let span = |values: &[f32]| {
            let low = values.iter().copied().fold(f32::INFINITY, f32::min);
            let high = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            (high > low).then_some((low, high))
        };
        let on_bars = drawing.stands_on_bars();
        let mut xs = Vec::with_capacity(times.len());
        for time_ms in times {
            let x = proj
                .place(
                    Anchor {
                        time_ms,
                        price: 0.0,
                    },
                    on_bars,
                )
                .x;
            // A point on a bar is named after that bar, as a line's own tag is.
            let time_ms = if on_bars {
                proj.times.open_of(time_ms)
            } else {
                time_ms
            };
            xs.push(x);
            if x >= proj.plot.left() && x <= proj.plot.right() {
                self.add_tag(proj.pane, shape::Tag::Time { x, time_ms, color });
            }
        }
        let mut ys = Vec::with_capacity(prices.len());
        for price in prices {
            let y = proj.scale.y(price);
            ys.push(y);
            if y >= proj.plot.top() && y <= proj.plot.bottom() {
                self.add_tag(proj.pane, shape::Tag::Price { y, price, color });
            }
        }
        self.bands.push(shape::AxisBand {
            pane: proj.pane,
            times: span(&xs),
            prices: span(&ys),
            color,
        });
    }

    /// Starts a frame's painting: what the passes of every pane add up, until [`Self::end_paint`].
    pub(in crate::ui) fn begin_paint(&mut self) {
        self.tags.clear();
        self.bands.clear();
        self.textures.begin();
    }

    /// Ends a frame's painting: forgets what belongs to drawings that are gone.
    pub(in crate::ui) fn end_paint(&mut self, frame: &DrawingFrame) {
        let mut live: HashSet<u64> = HashSet::new();
        // Input queues commands before painting; the workspace persists them after the frame.
        let drawings = if frame.commands.is_empty() {
            Cow::Borrowed(&*frame.drawings)
        } else {
            Cow::Owned(frame.drawings_after_commands())
        };
        live.extend(drawings.iter().map(Drawing::id));
        if let Some(Gesture::Edit(edit)) = &self.gesture
            && edit.copies
        {
            live.extend(edit.currents.iter().map(Drawing::id));
        }
        self.cache.retain(|(id, _), _| live.contains(id));
        self.painted.retain(|id, _| live.contains(id));
        self.textures.end();
    }

    /// A frame of the price plot alone: its drawings (the ones being edited at their live
    /// position) and any draft.
    #[cfg(test)]
    pub(in crate::ui) fn paint(
        &mut self,
        painter: &Painter,
        proj: &Projection,
        frame: &DrawingFrame,
    ) {
        self.begin_paint();
        self.paint_pane(painter, proj, frame, Pass::All);
        self.end_paint(frame);
    }

    /// Paints one pane's drawings. A script pane paints them in two passes, around what the
    /// script draws: the shapes under it ([`Pass::Under`]), as on TradingView, and over it
    /// whatever is being worked on ([`Pass::Over`]): handles, a draft, a measurement.
    pub(in crate::ui) fn paint_pane(
        &mut self,
        painter: &Painter,
        proj: &Projection,
        frame: &DrawingFrame,
        pass: Pass,
    ) {
        debug_assert_eq!(frame.pane, proj.pane, "the frame works on the pane painted");
        let clipped = painter.with_clip_rect(proj.plot);
        let stage = Stage {
            painter: &clipped,
            proj,
            pass,
            backdrop: frame.backdrop,
        };
        // The gesture is borrowed while painting, so it is lifted out and put back.
        let gesture = self.gesture.take();
        self.paint_stored(stage, frame, gesture.as_ref());
        // The copies being dragged are not among the drawings until they are let go.
        if let Some(Gesture::Edit(edit)) = &gesture
            && edit.copies
            && edit.currents.iter().all(|copy| copy.pane() == proj.pane)
        {
            let marks = Marks {
                emphasized: true,
                with_handles: false,
                draft: false,
            };
            for copy in &edit.currents {
                self.paint_drawing(stage, copy, marks);
            }
        }
        // What is being made goes over the script's plots, never under them.
        if pass != Pass::Under {
            let stage = Stage {
                pass: Pass::All,
                ..stage
            };
            self.paint_in_progress(stage, frame, gesture.as_ref());
        }
        self.gesture = gesture;
    }

    /// The chart's drawings, those a gesture is moving where it has them now.
    fn paint_stored(&mut self, stage: Stage, frame: &DrawingFrame, gesture: Option<&Gesture>) {
        let Stage { proj, pass, .. } = stage;
        let moving: &[Drawing] = match gesture {
            Some(Gesture::Edit(edit)) => &edit.currents,
            Some(Gesture::Nudge(nudge)) => &nudge.currents,
            _ => &[],
        };
        let editing: HashMap<u64, &Drawing> = moving
            .iter()
            .map(|drawing| (drawing.id(), drawing))
            .collect();
        let hovered = self.hover.map(|hit| hit.id);
        let single = frame.selected.len() == 1;
        // What a sweep has passed over is about to go: drawn faint.
        let mut faint = stage.painter.clone();
        faint.set_opacity(0.3);
        // Input queues commands before painting; the workspace persists them after the frame.
        // Paint that same resulting state so completing an edit is visually continuous.
        let drawings = if frame.commands.is_empty() {
            Cow::Borrowed(&*frame.drawings)
        } else {
            Cow::Owned(frame.drawings_after_commands())
        };
        for stored in drawings.iter() {
            if !frame.shows(stored) {
                if stored.pane() == proj.pane {
                    self.painted.remove(&stored.id());
                }
                continue;
            }
            let drawing = match (editing.get(&stored.id()), frame.preview) {
                (Some(current), _) => *current,
                (None, Some(preview)) if preview.id() == stored.id() => preview,
                _ => stored,
            };
            let id = drawing.id();
            let selected = frame.is_selected(id);
            let stage = if self.is_marked_for_erasing(id) {
                Stage {
                    painter: &faint,
                    ..stage
                }
            } else {
                stage
            };
            let marks = Marks {
                emphasized: selected || hovered == Some(id),
                with_handles: selected && single,
                draft: false,
            };
            self.paint_drawing(stage, drawing, marks);
            // After the drawing, whose own tag wins at a price both name.
            if selected && single && pass != Pass::Over && drawing.pane() == proj.pane {
                self.mark_axes(proj, drawing);
            }
        }
    }

    /// What is being made and is not among the drawings yet, over them all.
    fn paint_in_progress(&mut self, stage: Stage, frame: &DrawingFrame, gesture: Option<&Gesture>) {
        let Stage { painter, proj, .. } = stage;
        match gesture {
            Some(Gesture::Draft(draft)) => self.paint_draft(stage, frame, draft),
            Some(Gesture::Marquee(marquee)) => marquee.paint(painter, proj, frame),
            _ => {}
        }
        if let Some(measure) = self.measure_drawing()
            && measure.pane() == proj.pane
        {
            let marks = Marks {
                emphasized: false,
                with_handles: false,
                draft: self.is_measuring(),
            };
            self.paint_drawing(stage, &measure, marks);
        }
        self.paint_waiting_content(painter, frame, proj);
        // A drawing waiting for its text is shown as it will be, growing as it is typed into.
        if let Some(preview) = self
            .text_edit
            .as_ref()
            .and_then(text_edit::TextEditing::preview)
            && preview.pane() == proj.pane
        {
            let marks = Marks {
                emphasized: true,
                with_handles: true,
                draft: true,
            };
            self.paint_drawing(stage, &preview, marks);
        }
    }

    /// Tints what the selected drawing covers of `proj`'s price axis and of the time axis. Goes
    /// under the axes' tags.
    pub(in crate::ui) fn paint_axis_bands(
        &self,
        painter: &Painter,
        rect: Rect,
        plot: Rect,
        proj: &Projection,
        style: &crate::ui::chart::canvas::CanvasStyle,
    ) {
        for band in self.bands.iter().filter(|band| band.pane == proj.pane) {
            draw::paint_axis_band(painter, *band, rect, plot, proj.plot, style);
        }
    }

    /// Paints the tags the drawings painted this frame asked for on the price and time axes.
    /// `proj` is the pane whose tags these are, written in its own scale; a time tag is painted
    /// by the pane that first painted its line, and once.
    pub(in crate::ui) fn paint_tags(
        &self,
        painter: &Painter,
        rect: Rect,
        plot: Rect,
        proj: &Projection,
        style: &crate::ui::chart::canvas::CanvasStyle,
        time_text: &dyn Fn(i64) -> String,
    ) {
        let mut prices = Vec::new();
        for (_, tag) in self.tags.iter().filter(|(pane, _)| *pane == proj.pane) {
            match *tag {
                shape::Tag::Price { y, price, color } => {
                    prices.push((y, crate::ui::chart::series::color(color).to_opaque(), price));
                }
                shape::Tag::Time { x, time_ms, color } => time_tag::paint(
                    painter,
                    plot,
                    rect,
                    x,
                    time_text(time_ms),
                    crate::ui::chart::series::color(color).to_opaque(),
                    style,
                ),
            }
        }
        // Prices close together move apart, as the axis' other tags do.
        for (y, fill, price) in price_text::stack(prices, style.tag_half_height(), proj.plot) {
            draw::paint_price_tag(painter, y, price, fill, rect, plot, proj, style);
        }
    }

    fn paint_draft(&mut self, stage: Stage, frame: &DrawingFrame, draft: &Draft) {
        let proj = stage.proj;
        let tool = draft.tool;
        let Some(mut preview) = draft.preview(frame, proj) else {
            return;
        };
        preview.smooth_stroke();
        let marks = Marks {
            emphasized: true,
            // Handles on the placed anchors, except for a freehand stroke, which has none.
            with_handles: tool.spec().placement != Placement::Freehand,
            draft: true,
        };
        self.paint_drawing(stage, &preview, marks);
        // A closable shape shows where a click would close it.
        if matches!(tool.spec().placement, Placement::Open { closable: true })
            && draft.placed.len() >= 3
        {
            let first = proj.point(draft.placed[0]);
            if proj.point(draft.rubber).distance(first) <= CLOSE_RADIUS {
                let ring = egui::Stroke::new(1.5, render::mark_color(stage.backdrop.at(first.y)));
                stage.painter.circle_stroke(first, CLOSE_RADIUS, ring);
            }
        }
    }

    fn paint_drawing(&mut self, stage: Stage, drawing: &Drawing, marks: Marks) {
        match drawing {
            Drawing::Ruler { a, b, .. } if stage.pass != Pass::Over => {
                paint_ruler(stage, *a, *b, marks);
            }
            Drawing::Brush { .. } | Drawing::Shape { .. } => {
                self.paint_shape(stage, drawing, marks);
            }
            Drawing::Ruler { .. } | Drawing::Unreadable(_) => {}
        }
    }

    fn paint_shape(&mut self, stage: Stage, drawing: &Drawing, marks: Marks) {
        let Stage {
            painter,
            proj,
            pass,
            ..
        } = stage;
        let draft = marks.draft;
        // A draft is rebuilt every frame as it grows; a placed drawing is cached.
        let screen = if draft {
            shape::build(drawing, proj).map(Arc::new)
        } else {
            self.screen(drawing, proj)
        };
        // The text and labels a click can find are those of the pane the drawing is on: a line
        // across the panes is only seen from the others.
        let keeps_words = !draft && drawing.pane() == proj.pane;
        let Some(screen) = screen.filter(|screen| screen.shows_on(proj.plot)) else {
            // Nothing showing means nothing to click: forget where the text was.
            if keeps_words {
                self.painted.remove(&drawing.id());
            }
            return;
        };
        if pass != Pass::Over {
            if !draft {
                for tag in &screen.tags {
                    self.add_tag(proj.pane, *tag);
                }
            }
            let emphasis = self.emphasis(drawing, marks);
            let words = draw::paint(
                painter,
                &screen,
                drawing,
                proj,
                emphasis,
                &mut self.textures,
            );
            if keeps_words {
                self.painted.insert(drawing.id(), words);
            }
        }
        // Hovered and selected drawings show their handles, on a pane over the script's plots.
        if pass != Pass::Under && (marks.with_handles || (marks.emphasized && !draft)) {
            stage.grips(&screen, drawing.locked());
        }
    }

    /// How `drawing` is painted this frame, from its marks and what is open or selected in it.
    fn emphasis(&self, drawing: &Drawing, marks: Marks) -> draw::Emphasis {
        let id = drawing.id();
        let placed = !marks.draft;
        let text = if (self.text_edit.as_ref()).is_some_and(|editing| editing.id == id) {
            draw::TextMode::Editing
        } else if marks.with_handles && placed && !drawing.locked() && drawing.edits_text_in_place()
        {
            draw::TextMode::Invite
        } else {
            draw::TextMode::Text
        };
        draw::Emphasis {
            emphasized: marks.emphasized && placed,
            selected: marks.with_handles,
            text,
            open: placed && self.open_notes.contains(&id),
            cell: self
                .table_cell
                .filter(|(table, ..)| placed && *table == id)
                .map(|(_, row, column)| (row, column)),
            divider: self
                .hover
                .filter(|hit| placed && hit.id == id)
                .map(|hit| hit.part)
                .filter(|part| matches!(part, Part::Column(_) | Part::Row(_))),
        }
    }
}

fn paint_ruler(stage: Stage, a: Anchor, b: Anchor, marks: Marks) {
    let proj = stage.proj;
    let readout = RulerReadout::new(
        a.price,
        b.price,
        proj.times.bars_between(a.time_ms, b.time_ms),
        (b.time_ms - a.time_ms) / 1000,
    );
    render::draw_ruler(
        stage.painter,
        proj.plot,
        ruler_rect(a, b, proj),
        &readout,
        proj.format,
        marks.draft,
        (marks.emphasized && !marks.draft).then_some(stage.backdrop),
    );
}

impl Draft {
    /// The drawing it would make if its next anchor landed where the pointer is.
    fn preview(&self, frame: &DrawingFrame, proj: &Projection) -> Option<Drawing> {
        let tool = self.tool;
        let mut anchors = self.placed.clone();
        if tool.spec().placement != Placement::Freehand {
            anchors.push(self.rubber);
        }
        let geometry = match tool {
            Tool::Ruler => {
                return Some(Drawing::Ruler {
                    id: 0,
                    a: self.placed[0],
                    b: self.rubber,
                    pane: proj.pane,
                });
            }
            Tool::Brush => return Drawing::build(tool, 0, &anchors, frame.style_for(tool)),
            // Sized from the view as it will be when placed.
            _ if tool.caps().has(Caps::POSITION) => anchors
                .last()
                .and_then(|last| forecast_shapes::sized_position(tool, *last, proj))
                .and_then(|sized| Geometry::from_anchors(tool, &sized)),
            _ if tool.caps().has(Caps::BARS) => forecast_shapes::bars_preview(&anchors, proj),
            _ => Geometry::preview(tool, &anchors),
        }?;
        Some(Drawing::Shape {
            id: 0,
            geometry,
            style: frame.style_for(tool),
            text: String::new(),
            locked: false,
            hidden: false,
            visibility: Default::default(),
            filing: Default::default(),
        })
    }
}
