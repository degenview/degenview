//! The properties dialog of a drawing: Style, Text, Coordinates and Visibility, each offering
//! only what the drawing's tool supports (`Tool::caps`). It edits a working copy that the chart
//! shows live; OK (or a press outside the dialog) commits it as one change and Cancel (or Escape)
//! throws it away, so a dialog session is at most one undo step and a cancelled one is none.

use crate::format;
use crate::i18n::tr;
use crate::model::chart::template::TemplateId;
use crate::model::drawings::style::DrawingStyle;
use crate::model::{Caps, Drawing, Geometry, Tool};
use crate::store::drawing_template::DrawingTemplateStore;
use crate::ui::chart::settings::style::{number_field, picker_row};
use crate::ui::drawing::template_save::replace_question_id;
use crate::ui::icons::Icon;
use crate::ui::kit::date_picker;
use crate::ui::workspace::tool_sidebar::tool_icon;
use crate::ui::{
    kit::{self, sheet},
    settings::card,
    theme,
};
use eframe::egui::{self, Color32, Context, Id, Key, Stroke, Ui, pos2};
use rows::rule;

const WIDTH: f32 = 440.0;
const PAGE_HEIGHT: f32 = 380.0;
/// Room kept either side of the tab bar.
const TAB_BAR_MARGIN: f32 = 12.0;
/// The page's inset on every side, as the other sheets.
const PAGE_MARGIN: f32 = sheet::INSET as f32;
/// The vertical rhythm between the cards of a page, as on the chart settings pages.
const CARD_SPACING: f32 = 8.0;
/// Extra room above every section heading after the first.
const SECTION_GAP: f32 = 10.0;
/// The outer width of a menu picker, which the other right-hand inputs match.
const CONTROL_WIDTH: f32 = 130.0;
/// How many anchors the Coordinates tab lists; a long path keeps the rest on the chart.
const MAX_LISTED: usize = 40;

mod content;
mod coordinates;
mod fib_pages;
mod forecast_pages;
mod levels;
mod rows;
mod style;
mod templates;
mod text;
mod visibility;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tab {
    Style,
    /// The regression trend's source, deviations and lines.
    Inputs,
    /// The extra lines of a channel or a pitchfork.
    Levels,
    Text,
    /// What a content tool shows: an image's picture, name and opacity.
    Content,
    /// A Post card's link, preview and size.
    Link,
    Coordinates,
    Visibility,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Self::Style => tr!("Style"),
            Self::Inputs => tr!("Inputs"),
            Self::Levels => tr!("Levels"),
            Self::Text => tr!("Text"),
            Self::Content => tr!("Image"),
            Self::Link => tr!("Link"),
            Self::Coordinates => tr!("Coordinates"),
            Self::Visibility => tr!("Visibility"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Style => Icon::Palette,
            Self::Inputs => Icon::ChartLine,
            Self::Levels => Icon::Layers,
            Self::Text => Icon::TextFormat,
            Self::Content => Icon::ImageTool,
            Self::Link => Icon::Link,
            Self::Coordinates => Icon::Hash,
            Self::Visibility => Icon::Eye,
        }
    }
}

/// What the dialog wants done this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Open,
    /// OK: replace the drawing with this one.
    Apply(Box<Drawing>),
    Cancel,
}

/// The text a coordinate field is being edited as: the time as the date picker reads and
/// writes it, UTC `YYYY-MM-DD HH:MM`.
#[derive(Clone, Default)]
struct CoordinateText {
    time: String,
}

/// A name being asked for: a new template's, or a template's new name.
struct Prompt {
    rename: Option<TemplateId>,
    name: String,
    error: Option<String>,
    focus: bool,
    /// The saved template the typed name belongs to, while the dialog asks whether to save over it.
    replace: Option<TemplateId>,
}

/// What the template menu last did, shown beside it.
struct Notice {
    text: String,
    error: bool,
}

pub struct DrawingProperties {
    pub chart_id: u64,
    draft: Drawing,
    tool: Tool,
    /// The look the user has not chosen here: the one the dialog opened with, or the one it
    /// showed when they forgot the tool's default. OK remembers a look only when it differs.
    look_baseline: Option<DrawingStyle>,
    /// The user made or forgot the tool's default here, which Cancel must leave as chosen.
    default_chosen: bool,
    tab: Tab,
    coordinates: Vec<CoordinateText>,
    /// No frame has been drawn yet, so a calendar an earlier dialog left open is still to close.
    fresh: bool,
    prompt: Option<Prompt>,
    notice: Option<Notice>,
    /// The tallest page content seen, so switching tabs does not resize the dialog.
    page_height: f32,
    /// The sheet's width: `WIDTH`, or wider when the tab bar needs more.
    width: f32,
    /// The picture the Image tab previews, with the texture it was uploaded as.
    preview: Option<(String, egui::TextureHandle)>,
    /// A new picture was asked for; the workspace takes the request and runs the picker.
    replace_requested: bool,
    /// Whether clicking outside the dialog applies and closes it, or leaves it open. Remembered
    /// across openings via `drawing.prefs.keep_drawing_settings_open`.
    pinned: bool,
}

/// Whether a Fibonacci or Gann tool has a list of levels to edit (the spiral has none).
fn has_fib_levels(tool: Tool) -> bool {
    crate::model::fib::features_of(tool).is_some_and(|features| !features.lists[0].is_empty())
}

/// Whether the style page has anything to show for these capabilities.
fn has_style_page(caps: Caps) -> bool {
    [
        Caps::COLOR,
        Caps::WIDTH,
        Caps::DASH,
        Caps::FILL,
        Caps::EXTEND,
        Caps::MIDDLE_LINE,
        Caps::ENDS,
        Caps::STATS,
        Caps::PRICE_LABELS,
        Caps::TIME_LABEL,
        Caps::MIDDLE_POINT,
        Caps::BOX,
        Caps::EMOJI,
    ]
    .into_iter()
    .any(|cap| caps.has(cap))
}

/// Whether the tool has inputs of its own: a regression's, a pattern's, a wave's, a position's, a
/// forecast's, a bars pattern's, a ghost feed's, a VWAP's, a profile's or a measurer's.
fn has_inputs_page(caps: Caps) -> bool {
    [
        Caps::REGRESSION,
        Caps::PATTERN,
        Caps::WAVE,
        Caps::POSITION,
        Caps::FORECAST,
        Caps::BARS,
        Caps::GHOST,
        Caps::VWAP,
        Caps::PROFILE,
        Caps::MEASURE,
    ]
    .into_iter()
    .any(|cap| caps.has(cap))
}

impl DrawingProperties {
    /// A dialog for `drawing`; `None` for a ruler or a row this version cannot read, which
    /// have no properties. `pinned` is whether the dialog stays open when clicking outside it.
    pub fn new(chart_id: u64, drawing: &Drawing, pinned: bool) -> Option<Self> {
        let tool = drawing.tool()?;
        if drawing.is_ruler() {
            return None;
        }
        let mut dialog = Self {
            chart_id,
            draft: drawing.clone(),
            tool,
            look_baseline: drawing.style().copied(),
            default_chosen: false,
            tab: Tab::Style,
            coordinates: Vec::new(),
            fresh: true,
            prompt: None,
            notice: None,
            page_height: 0.0,
            width: WIDTH,
            preview: None,
            replace_requested: false,
            pinned,
        };
        dialog.tab = dialog.tabs()[0];
        dialog.reset_coordinate_text();
        Some(dialog)
    }

    #[cfg(test)]
    pub fn set_draft_text_for_test(&mut self, text: &str) {
        self.draft.set_text(text);
    }

    #[cfg(test)]
    pub fn set_draft_style_for_test(&mut self, style: DrawingStyle) {
        self.draft.set_style(style);
    }

    /// The drawing as edited so far; the chart shows it in place of the stored one.
    pub fn draft(&self) -> &Drawing {
        &self.draft
    }

    /// Whether OK would give the drawing a look the user chose, one to remember for the
    /// tool's next drawing.
    pub fn has_new_look(&self) -> bool {
        self.draft.style().copied() != self.look_baseline
    }

    /// Whether Cancel takes back a look the chart showed. The drawing's own look is then the
    /// last one it was given, as on TradingView, unless the user set the default here.
    pub fn cancel_restores_look(&self) -> bool {
        self.has_new_look() && !self.default_chosen
    }

    /// Whether the user asked for another picture since this was last called.
    pub fn take_replace_request(&mut self) -> bool {
        std::mem::take(&mut self.replace_requested)
    }

    /// Whether the dialog stays open when clicking outside it.
    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// Hands the dialog the picture a replacement stored, so the draft shows it and keeps the
    /// drawing's own size, opacity and name when the user has set one.
    pub fn replace_picture(
        &mut self,
        content: &crate::model::annotation::image_content::ImageContent,
    ) {
        if let Some(Geometry::Image(image)) = self.draft.geometry_mut() {
            image.swap_picture(content);
        }
    }

    fn tabs(&self) -> Vec<Tab> {
        let caps = self.tool.caps();
        let mut tabs = Vec::new();
        if has_style_page(caps) {
            tabs.push(Tab::Style);
        }
        if has_inputs_page(caps) {
            tabs.push(Tab::Inputs);
        }
        if caps.has(Caps::LEVELS) || has_fib_levels(self.tool) {
            tabs.push(Tab::Levels);
        }
        if caps.has(Caps::TEXT) || caps.has(Caps::AUTO_TEXT) {
            tabs.push(Tab::Text);
        }
        match self.draft.geometry() {
            Some(Geometry::Image(_)) => tabs.push(Tab::Content),
            Some(Geometry::Card { .. }) => tabs.push(Tab::Link),
            _ => {}
        }
        if !matches!(self.tool, Tool::Brush | Tool::Highlighter) {
            tabs.push(Tab::Coordinates);
        }
        tabs.push(Tab::Visibility);
        tabs
    }

    fn reset_coordinate_text(&mut self) {
        self.coordinates = self
            .draft
            .anchors()
            .iter()
            .map(|anchor| CoordinateText {
                time: format::timestamp(anchor.time_ms),
            })
            .collect();
    }

    /// Shows the dialog. Call every frame while it is open.
    pub fn show(&mut self, ctx: &Context, templates: &mut DrawingTemplateStore) -> Outcome {
        let mut outcome = Outcome::Open;
        let content = ctx.content_rect();
        let typing = ctx.egui_wants_keyboard_input();
        // The press that asked for the dialog is not one outside it.
        let opening = self.fresh;
        if self.fresh {
            self.close_calendars(ctx);
            self.fresh = false;
        }
        // Escape and Return belong to an open calendar before they reach the dialog.
        // So do they to the question whether to replace a template.
        let calendar_open = self.calendar_open(ctx) || self.asking_to_replace();
        // Read before drawing, which closes what a press was outside of.
        let own_popup =
            kit::focus::any_menu_open(ctx) || kit::popover::is_open(ctx) || self.calendar_open(ctx);
        let other_modal =
            !self.asking_to_replace() && ctx.memory(|memory| memory.top_modal_layer().is_some());
        let window = egui::Window::new(tr!("Drawing properties"))
            .id(Id::unique(("drawing-properties", self.draft.id())))
            // A dialog: over the chart's floating bars, the toolbar of the drawing it edits
            // among them.
            .order(egui::Order::Foreground)
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .movable(true)
            .constrain(true)
            .default_pos(pos2(
                (content.right() - WIDTH - 28.0).max(content.left() + 8.0),
                content.top() + 70.0,
            ))
            .frame(
                egui::Frame::new()
                    .fill(theme::chrome())
                    .corner_radius(12.0)
                    .stroke(Stroke::new(1.0, theme::ink(22)))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 40,
                        spread: 0,
                        color: Color32::from_black_alpha(130),
                    }),
            );
        let shown = window.show(ctx, |ui| {
            self.width = self.sheet_width(ui);
            ui.set_width(self.width);
            ui.spacing_mut().item_spacing.y = 0.0;
            outcome = kit::sheet::per_window(ui, |ui| self.body(ui, templates));
        });
        let pressed_outside = !opening
            && !other_modal
            && shown.is_some_and(|shown| self.press_outside(ctx, shown.response.rect, own_popup));
        if matches!(outcome, Outcome::Open) && pressed_outside && !self.pinned {
            outcome = Outcome::Apply(Box::new(self.draft.clone()));
        }
        if matches!(outcome, Outcome::Open) && !calendar_open {
            if ctx.input(|input| input.key_pressed(Key::Escape)) {
                outcome = Outcome::Cancel;
            } else if !typing && ctx.input(|input| input.key_pressed(Key::Enter)) {
                outcome = Outcome::Apply(Box::new(self.draft.clone()));
            }
        }
        if !matches!(outcome, Outcome::Open) {
            self.close_calendars(ctx);
        }
        outcome
    }

    /// Whether the pointer was pressed outside the dialog at `rect`. As on TradingView, an open
    /// menu, picker, calendar or template question does not take such a press for itself: it
    /// goes with the dialog. A press on one of them is a press on the dialog.
    fn press_outside(&self, ctx: &Context, rect: egui::Rect, own_popup: bool) -> bool {
        let pressed = ctx.input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        });
        let Some(pos) = pressed.filter(|pos| !rect.contains(*pos)) else {
            return false;
        };
        if self.asking_to_replace() {
            // The question's backdrop shares its layer, so only its own rect tells them apart.
            return ctx
                .memory(|memory| memory.area_rect(replace_question_id()))
                .is_some_and(|question| !question.contains(pos));
        }
        let above = ctx
            .layer_id_at(pos)
            .is_some_and(|layer| layer.order >= egui::Order::Foreground);
        !(own_popup && above)
    }

    /// The sheet is `WIDTH` wide, or wider when its tab bar (five tabs for most new tools) would
    /// not fit: the bar, the pages and the footer then share one width, so nothing is cut.
    fn sheet_width(&self, ui: &Ui) -> f32 {
        let tabs = self.tabs();
        if tabs.len() < 2 {
            return WIDTH;
        }
        let items: Vec<kit::TabItem<Tab>> = tabs.iter().map(|&tab| self.tab_item(tab)).collect();
        WIDTH.max(kit::tab_bar_regular_width(ui, &items) + 2.0 * TAB_BAR_MARGIN)
    }

    fn tab_item(&self, tab: Tab) -> kit::TabItem<Tab> {
        kit::TabItem {
            value: tab,
            title: tab.title(),
            icon: tab.icon(),
            count: 0,
        }
    }

    fn time_id(&self, index: usize) -> Id {
        Id::unique(("drawing-time", self.draft.id(), index))
    }

    fn calendar_open(&self, ctx: &Context) -> bool {
        (0..self.coordinates.len().min(MAX_LISTED))
            .any(|index| date_picker::is_open(ctx, self.time_id(index)))
    }

    fn close_calendars(&self, ctx: &Context) {
        for index in 0..self.coordinates.len().min(MAX_LISTED) {
            date_picker::close(ctx, self.time_id(index));
        }
    }

    fn body(&mut self, ui: &mut Ui, templates: &mut DrawingTemplateStore) -> Outcome {
        ui.add_space(sheet::INSET as f32);
        let subtitle = tr!("Changes show on the chart; OK keeps them");
        sheet::inset(ui, |ui| {
            sheet::header(
                ui,
                tool_icon(self.tool),
                self.tool.label(),
                subtitle,
                kit::ACCENT,
            );
        });
        ui.add_space(16.0);
        let tabs = self.tabs();
        if !tabs.contains(&self.tab) {
            self.tab = tabs[0];
        }
        if tabs.len() > 1 {
            let items: Vec<kit::TabItem<Tab>> =
                tabs.iter().map(|&tab| self.tab_item(tab)).collect();
            ui.vertical_centered(|ui| {
                kit::tab_bar_regular(
                    ui,
                    Id::unique(("drawing-properties-tabs", self.draft.id())),
                    &items,
                    &mut self.tab,
                );
            });
            ui.add_space(16.0);
        }
        rule(ui);
        let margin = PAGE_MARGIN as i8;
        let mut used = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("drawing-properties-page")
            .max_height(PAGE_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let page = egui::Frame::new()
                    .inner_margin(egui::Margin::same(margin))
                    .show(ui, |ui| {
                        ui.set_width(self.width - 2.0 * PAGE_MARGIN);
                        // The tallest page so far, so a tab switch does not resize the dialog.
                        ui.set_min_height((self.page_height - 2.0 * PAGE_MARGIN).max(0.0));
                        ui.spacing_mut().item_spacing.y = CARD_SPACING;
                        match self.tab {
                            Tab::Style => self.style_page(ui),
                            Tab::Inputs => self.inputs_page(ui),
                            Tab::Levels => self.levels_page(ui),
                            Tab::Text => self.text_page(ui),
                            Tab::Content => self.content_page(ui),
                            Tab::Link => self.link_page(ui),
                            Tab::Coordinates => self.coordinates_page(ui),
                            Tab::Visibility => self.visibility_page(ui),
                        }
                    });
                used = page.response.rect.height();
            });
        self.page_height = self.page_height.max(used.min(PAGE_HEIGHT));
        // The footer draws its own hairline; the template bar needs one of its own above it.
        if self.draft.style().is_some() {
            rule(ui);
            self.template_bar(ui, templates);
        }
        let mut outcome = Outcome::Open;
        sheet::footer_split(
            ui,
            |ui| {
                ui.horizontal(|ui| {
                    kit::switch(ui, &mut self.pinned, tr!("Pin window"));
                    ui.add_space(8.0);
                    let note = if self.pinned {
                        tr!("Keep open")
                    } else {
                        tr!("Tap outside closes")
                    };
                    ui.label(kit::text(
                        note,
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            },
            |ui| {
                if kit::sheet_button(ui, tr!("OK"), true, true).clicked() {
                    outcome = Outcome::Apply(Box::new(self.draft.clone()));
                }
                if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                    outcome = Outcome::Cancel;
                }
            },
        );
        outcome
    }

    fn style(&self) -> DrawingStyle {
        self.draft.style().copied().unwrap_or_default()
    }

    fn set_style(&mut self, style: DrawingStyle) {
        self.draft.set_style(style);
    }
}

#[cfg(test)]
mod tests;
