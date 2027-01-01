//! The drawings' side of the grid: what every chart's drawing layer is told this frame, and what
//! the layers ask the workspace to do.

use crate::model::cursor::CursorMode;
use crate::model::drawings::synced::Reach;
use crate::model::drawings::template::TemplateBook;
use crate::model::{Drawing, DrawingCommand, DrawingStyle, MagnetMode, Tool};
use crate::ui::{ChartCard, DrawingFrame, LinkRequest};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::drawing_sets::ChartDrawings;
use crate::workspace::drawing::content::PictureWork;
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use eframe::egui;
use std::collections::HashMap;

/// What the drawing layers of all charts are told: a copy taken before the first is drawn.
pub(super) struct DrawingInputs {
    hand: Hand,
    /// The selected drawings and their chart.
    selected: Option<(u64, Vec<u64>)>,
    hide_all: bool,
    /// The Ruler's measurement is the tab's, not one chart's: with Keep drawing off, the next
    /// press on any plot puts the tool down.
    ruler_on_tab: bool,
    style_clipboard: Option<(Tool, DrawingStyle)>,
    /// A dialog or sheet has the keyboard.
    keys_blocked: bool,
    content: PictureWork,
    /// The drawing the properties dialog edits, as it would look, and its chart.
    preview: Option<(u64, Drawing)>,
    defaults: HashMap<Tool, DrawingStyle>,
    templates: TemplateBook,
}

/// What the pointer holds.
struct Hand {
    tool: Tool,
    zoom_armed: bool,
    cursor: CursorMode,
    values_tooltip: bool,
    magnet: MagnetMode,
    keep_drawing: bool,
}

/// The bars a chart's drawings lie on.
pub(super) struct DrawnBars {
    pub(super) timeframe: Timeframe,
    /// The chart's grid when its bars are days or longer.
    pub(super) daily: Option<Grid>,
    pub(super) price_step: Option<f64>,
}

impl DrawingInputs {
    /// Puts the pointer of `card` on the cursor in hand. A chart a script's point is being picked
    /// on answers with a crosshair.
    pub(super) fn give_cursor(&self, card: &mut ChartCard, asked_for_point: bool) {
        card.set_zoom_armed(self.hand.zoom_armed);
        card.set_cursor_mode(if asked_for_point {
            CursorMode::Cross
        } else {
            self.hand.cursor
        });
        card.set_values_tooltip(self.hand.values_tooltip);
    }

    pub(super) fn frame<'a>(
        &'a self,
        chart_id: u64,
        drawings: &'a ChartDrawings,
        bars: &DrawnBars,
    ) -> DrawingFrame<'a> {
        let selected = self
            .selected
            .as_ref()
            .filter(|(chart, _)| *chart == chart_id)
            .map(|(_, drawings)| drawings.clone())
            .unwrap_or_default();
        let preview = self
            .preview
            .as_ref()
            .filter(|(chart, _)| *chart == chart_id)
            .map(|(_, draft)| draft);
        let (pending, place_now, replace_with) = self.content.for_chart(chart_id);
        DrawingFrame::new(drawings, self.hand.tool, None, drawings.next_id())
            .with_own_ids(drawings.own_next_id())
            .with_pending_content(pending)
            .with_picture_work(place_now, replace_with)
            .with_selection(selected)
            .with_view(bars.timeframe, self.hide_all)
            .with_behavior(self.hand.magnet, self.hand.keep_drawing)
            .with_ruler_on_tab(self.ruler_on_tab)
            .with_style_clipboard(self.style_clipboard)
            .with_keys_blocked(self.keys_blocked)
            .with_price_step(bars.price_step)
            .with_daily(bars.daily)
            .with_cursor(self.hand.cursor)
            .with_defaults(&self.defaults)
            .with_templates(&self.templates)
            .with_preview(preview)
    }
}

/// What the drawing layers asked for. Each part is one step after the cards are drawn; of two
/// charts that ask for the same thing in one frame, the one drawn last has it.
#[derive(Default)]
pub(super) struct DrawingRequests {
    pub(super) edits: Edits,
    pub(super) hold: Hold,
    pub(super) content: ContentRequests,
    pub(super) menu: MenuRequests,
    /// An Esc was spent on a draft, an edit or a measurement.
    pub(super) escape_taken: bool,
}

/// Changes to the drawings themselves.
#[derive(Default)]
pub(super) struct Edits {
    /// The drawing whose look is to become a template.
    save_template: Option<Drawing>,
    /// Every chart's own, in the order the charts were drawn.
    commands: Vec<(u64, Vec<DrawingCommand>)>,
}

/// What stays selected and in hand after the edits.
#[derive(Default)]
pub(super) struct Hold {
    select: Option<(u64, Vec<u64>)>,
    put_down: bool,
}

/// What pictures and Post cards need of the workspace.
#[derive(Default)]
pub(super) struct ContentRequests {
    /// The content that waited was placed.
    used: bool,
    /// The chart and drawing whose picture is to be replaced.
    replace: Option<(u64, u64)>,
    /// The name of the picture to copy.
    copy: Option<String>,
    link: Option<(u64, u64, LinkRequest)>,
}

/// What a drawing's menu and toolbar offer that only the workspace can do.
#[derive(Default)]
pub(super) struct MenuRequests {
    reveal_all: bool,
    copy: bool,
    share: Option<(u64, Vec<u64>, Option<Reach>)>,
    remove: Option<(u64, Vec<u64>)>,
    alert: Option<(u64, f64)>,
    copied_style: Option<(Tool, DrawingStyle)>,
    properties: Option<(u64, u64)>,
}

/// Keeps the latest request: one made by this chart goes over that of a chart drawn before.
fn latest<T>(held: &mut Option<T>, request: Option<T>) {
    if request.is_some() {
        *held = request;
    }
}

impl DrawingRequests {
    pub(super) fn collect(&mut self, chart_id: u64, frame: DrawingFrame) {
        let of_chart = |drawing_id: u64| (chart_id, drawing_id);
        self.escape_taken |= frame.escape_consumed;

        let edits = &mut self.edits;
        latest(&mut edits.save_template, frame.save_template);
        if !frame.commands.is_empty() {
            edits.commands.push((chart_id, frame.commands));
        }

        let hold = &mut self.hold;
        latest(&mut hold.select, frame.select.map(|ids| (chart_id, ids)));
        hold.put_down |= frame.put_down;

        let content = &mut self.content;
        content.used |= frame.content_used;
        latest(&mut content.replace, frame.replace_request.map(of_chart));
        latest(&mut content.copy, frame.copy_image);
        let link = frame.link_request;
        latest(
            &mut content.link,
            link.map(|(drawing_id, request)| (chart_id, drawing_id, request)),
        );

        let menu = &mut self.menu;
        menu.reveal_all |= frame.reveal_all;
        menu.copy |= frame.copy_requested;
        let share = frame.share_requested;
        latest(
            &mut menu.share,
            share.map(|(ids, reach)| (chart_id, ids, reach)),
        );
        let remove = frame.remove_requested;
        latest(&mut menu.remove, remove.map(|ids| (chart_id, ids)));
        latest(
            &mut menu.alert,
            frame.alert_price.map(|price| (chart_id, price)),
        );
        latest(&mut menu.copied_style, frame.style_copied);
        latest(&mut menu.properties, frame.open_properties.map(of_chart));
    }
}

impl ChartWorkspace {
    /// Reads what the layers are told. The tools come before the templates: opening those, the
    /// first time, loads the tools' saved options, which the next frame draws with.
    pub(super) fn read_drawing_inputs(&mut self) -> DrawingInputs {
        let hand = Hand {
            tool: self.tools.active_tool(),
            zoom_armed: self.tools.is_zoom_armed(),
            cursor: self.tools.cursor(),
            values_tooltip: self.tools.values_tooltip(),
            magnet: self.tools.magnet(),
            keep_drawing: self.tools.keeps_drawing(),
        };
        let templates = self.drawing_templates();
        let (defaults, templates) = (templates.defaults().clone(), templates.book().clone());
        DrawingInputs {
            hand,
            selected: self.tools.selection().cloned(),
            hide_all: self.tools.hides_all(),
            ruler_on_tab: self
                .charts
                .iter()
                .any(|chart| chart.drawings.iter().any(Drawing::is_ruler)),
            style_clipboard: self.tools.style_clipboard(),
            keys_blocked: self.tools.has_dialog()
                || self.content.sheet_open()
                || self.sheet_over_charts(),
            content: self.content.work_snapshot(self.focused),
            preview: self.tools.previewed_draft(),
            defaults,
            templates,
        }
    }

    pub(super) fn apply_drawing_edits(&mut self, edits: Edits) {
        if let Some(drawing) = edits.save_template {
            self.ask_to_save_template(&drawing);
        }
        for (chart_id, commands) in edits.commands {
            self.apply_drawing_commands(chart_id, commands);
        }
    }

    pub(super) fn apply_hold(&mut self, hold: Hold) {
        if let Some((chart_id, ids)) = hold.select {
            self.select_drawings(chart_id, ids);
        }
        if hold.put_down {
            self.put_down_tool();
        }
    }

    pub(super) fn apply_content_requests(
        &mut self,
        ctx: &egui::Context,
        requests: ContentRequests,
    ) {
        self.picture_work_done();
        if requests.used {
            self.picture_used();
            self.preview_placed_card(ctx);
        }
        if let Some((chart_id, drawing_id)) = requests.replace {
            self.replace_picture_request(ctx, chart_id, drawing_id);
        }
        if let Some(asset) = requests.copy {
            self.copy_picture(ctx, &asset);
        }
        if let Some((chart_id, drawing_id, request)) = requests.link {
            self.link_requested(ctx, chart_id, drawing_id, request);
        }
    }

    pub(super) fn apply_drawing_menu(&mut self, ctx: &egui::Context, requests: MenuRequests) {
        if requests.reveal_all {
            self.tools.reveal_all();
        }
        if requests.copy {
            self.copy_selection(ctx);
        }
        if let Some((chart_id, ids, reach)) = requests.share {
            self.share_drawings(chart_id, &ids, reach);
        }
        if let Some((chart_id, ids)) = requests.remove {
            self.remove_drawings(chart_id, ids);
        }
        if let Some((chart_id, price)) = requests.alert {
            self.start_alert_at(chart_id, Some(price));
        }
        if let Some((tool, style)) = requests.copied_style {
            self.tools.copy_style(tool, style);
        }
        if let Some((chart_id, drawing_id)) = requests.properties {
            self.open_drawing_properties(chart_id, drawing_id);
        }
    }
}
