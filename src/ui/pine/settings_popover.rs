//! Inputs and Style for one applied Pine script, and for a strategy its Properties (capital, order
//! size, commission, slippage, the bar magnifier: `properties_view`). By default edits wait for
//! Apply, so the script does not rerun on every keystroke; "Auto apply" sends each one to the chart
//! as it is made. The title drags the popover away from its chip (it then stays until closed), and
//! the pin docks it as a panel beside the charts, as TradingView's settings dialog does, where
//! edits always apply at once. Ported from `PineInstanceSettingsPopover`; the chart legend's chips and the chart
//! settings sheet's script rows both open it, pointing at themselves.

use super::properties_view::{self, MagnifierChoices};
use super::style_view;
use crate::i18n::{tr, tr_c};
use crate::model::pine::instance::PineInstance;
use crate::model::pine::strategy_properties::StrategyProperties;
use crate::pine_studio::inputs;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::icons::Icon;
use crate::ui::kit::popover::{self, Placement};
use crate::ui::kit::{self, SEMIBOLD};
use crate::ui::settings::card;
use crate::ui::theme;
use degenview_pine::compiler;
use degenview_pine::compiler::program::InputSchema;
use degenview_pine::inputs::values::{self, InputValues};
use degenview_pine::outputs::style_overrides::{StyleOverrides, StyleRow};
use degenview_pine::strategy::StrategySettings;
use degenview_pine::syntax::token::Limits;
use eframe::egui::{
    self, Align, Context, CursorIcon, Id, Label, Layout, Rect, ScrollArea, Sense, Ui, UiBuilder,
    Vec2, vec2,
};
use std::collections::HashMap;

const WIDTH: f32 = 480.0;
const PADDING: i8 = 16;
const MIN_PAGE_HEIGHT: f32 = 160.0;
/// What the popover spends on everything but the page: title, the two footer rows and padding.
const CHROME_HEIGHT: f32 = 152.0;
/// What a docked panel spends below its page: the two rows of switches and the gap above them.
const DOCKED_FOOTER_HEIGHT: f32 = 44.0;
/// The docked panel: how wide it opens, how far it can be resized and its inner margin.
pub const DOCK_WIDTH: f32 = 360.0;
pub const DOCK_MIN_WIDTH: f32 = 300.0;
pub const DOCK_MAX_WIDTH: f32 = 560.0;
pub const DOCK_PADDING: i8 = 16;
const HEADER_HEIGHT: f32 = 24.0;
const HEADER_BUTTON: f32 = 24.0;
/// What the page switcher adds to that.
const SWITCHER_HEIGHT: f32 = 46.0;

/// The scrolling page takes all the height a popover can have, so a script with many inputs scrolls as
/// little as possible.
fn page_height(window_height: f32, switcher: bool) -> f32 {
    let chrome = CHROME_HEIGHT + if switcher { SWITCHER_HEIGHT } else { 0.0 };
    (popover::max_height(window_height) - chrome).max(MIN_PAGE_HEIGHT)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Inputs,
    /// A strategy's properties.
    Properties,
    Style,
}

/// What the popover wants after a frame.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Open,
    Cancel,
    /// Apply and close.
    Apply {
        /// None when no input was changed.
        inputs: Option<InputValues>,
        /// None when no style was changed.
        style: Option<HashMap<String, String>>,
        /// None when no property was changed.
        properties: Option<StrategyProperties>,
    },
    /// Apply and stay: an edit made while edits apply as they are made.
    Live {
        inputs: Option<InputValues>,
        style: Option<HashMap<String, String>>,
        properties: Option<StrategyProperties>,
    },
}

/// A strategy's properties as the popover edits them.
struct Properties {
    /// What the script's `strategy()` declares: each property's value until it is changed.
    declared: StrategySettings,
    /// The bar magnifier's choices on the chart.
    magnifier: MagnifierChoices,
    /// The edits so far.
    draft: StrategyProperties,
    /// `draft` as the popover opened.
    opened: StrategyProperties,
}

pub struct PineSettingsPopover {
    chart_id: u64,
    instance_id: u64,
    anchor: Rect,
    title: String,
    schema: InputSchema,
    rows: Vec<StyleRow>,
    /// The edits so far; nothing reaches the chart until Apply.
    inputs: InputValues,
    /// `inputs` as the popover opened: the saved values, each with its declared type.
    opened: InputValues,
    style: HashMap<String, String>,
    /// `style` as the popover opened.
    opened_style: HashMap<String, String>,
    /// A strategy's properties; `None` for a script that is no strategy.
    properties: Option<Properties>,
    page: Page,
    /// Inputs as slim rows without descriptions: the user's choice, which the opener saves.
    compact: bool,
    /// Edits reach the chart as they are made: the user's choice, which the opener saves.
    auto_apply: bool,
    /// Docked beside the charts, drawn by `show_docked`.
    docked: bool,
    /// Whether the opener has a place to dock it: the title then carries the pin.
    dockable: bool,
    /// How far the title has dragged the popover from its chip.
    offset: Vec2,
    /// A drag of the title this frame, taken in by the next.
    drag: Vec2,
    /// The panel was undocked this frame, after it was drawn: the popover that takes its place
    /// waits for the next frame, as one widget never lives in two layers within a frame.
    undocked_now: bool,
}

impl PineSettingsPopover {
    /// `rows` are the styleable outputs of the script's last run; with none (it has not run, or
    /// draws nothing) there is no Style page. `magnifier` is what a strategy's bar magnifier can
    /// be on the chart; without it (the Studio's preview, which keeps no properties) there is no
    /// Properties page.
    pub fn open(
        chart_id: u64,
        instance: &PineInstance,
        rows: Vec<StyleRow>,
        magnifier: Option<MagnifierChoices>,
        anchor: Rect,
    ) -> Self {
        let program = compiler::compile(&instance.source, Limits::default(), &LibraryRegistry);
        let properties =
            program
                .declaration
                .strategy
                .clone()
                .zip(magnifier)
                .map(|(declared, magnifier)| Properties {
                    declared,
                    magnifier,
                    draft: instance.properties.clone(),
                    opened: instance.properties.clone(),
                });
        let declared = program.declaration.title.trim();
        let title = if declared.is_empty() {
            tr!("Script").to_owned()
        } else {
            declared.to_owned()
        };
        let mut values = instance.input_values();
        program.input_schema.type_values(&mut values);
        Self {
            chart_id,
            instance_id: instance.id,
            anchor,
            title,
            schema: program.input_schema,
            rows,
            opened: values.clone(),
            inputs: values,
            style: instance.style_overrides.clone(),
            opened_style: instance.style_overrides.clone(),
            properties,
            page: Page::Inputs,
            compact: false,
            auto_apply: false,
            docked: false,
            dockable: true,
            offset: Vec2::ZERO,
            drag: Vec2::ZERO,
            undocked_now: false,
        }
    }

    pub fn is_compact(&self) -> bool {
        self.compact
    }

    pub fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
    }

    pub fn is_auto_apply(&self) -> bool {
        self.auto_apply
    }

    pub fn set_auto_apply(&mut self, auto_apply: bool) {
        self.auto_apply = auto_apply;
    }

    /// Leaves the pin out, for an opener with nowhere to dock it.
    pub fn set_undockable(&mut self) {
        self.dockable = false;
    }

    pub fn is_docked(&self) -> bool {
        self.docked
    }

    /// Shows `page`, when the script has it.
    pub fn show_page(&mut self, page: Page) {
        self.page = page;
        self.page = self.visible_page();
    }

    /// An edit as the page would make it, for tests that drive the workspace.
    #[cfg(test)]
    pub(crate) fn edit_for_test(
        &mut self,
        name: &str,
        value: degenview_pine::compiler::program::InputValue,
    ) {
        self.inputs.insert(name.to_owned(), value);
    }

    /// Keeps a docked panel docked when another script's settings replace it: it follows the script
    /// being edited.
    pub fn set_docked(&mut self, docked: bool) {
        self.docked = docked;
    }

    /// Takes in a change made to the script while the popover is up (an undo, MCP, sync): what
    /// was not edited here follows it, so Apply does not write the old values back.
    pub fn follow(&mut self, instance: &PineInstance) {
        let mut saved = instance.input_values();
        self.schema.type_values(&mut saved);
        rebase(&mut self.inputs, &mut self.opened, saved);
        rebase(
            &mut self.style,
            &mut self.opened_style,
            instance.style_overrides.clone(),
        );
        if let Some(properties) = &mut self.properties {
            rebase_properties(
                &mut properties.draft,
                &mut properties.opened,
                &instance.properties,
            );
        }
    }

    /// Takes in what the chart's bar magnifier can be now (its timeframe or type changed).
    pub fn set_magnifier_choices(&mut self, choices: MagnifierChoices) {
        if let Some(properties) = &mut self.properties {
            properties.magnifier = choices;
        }
    }

    pub fn is_for(&self, chart_id: u64, instance_id: u64) -> bool {
        self.chart_id == chart_id && self.instance_id == instance_id
    }

    pub fn chart_id(&self) -> u64 {
        self.chart_id
    }

    pub fn instance_id(&self) -> u64 {
        self.instance_id
    }

    /// Draws the popover on its chip, or where the title dragged it. Not for a docked one.
    pub fn show(&mut self, ctx: &Context) -> Outcome {
        if std::mem::take(&mut self.undocked_now) {
            ctx.request_repaint();
            return Outcome::Open;
        }
        let id = self.id();
        let mut outcome = Outcome::Open;
        let content_width = WIDTH - 2.0 * f32::from(PADDING) - 2.0;
        let page_height = page_height(ctx.content_rect().height(), self.switcher());
        let wanted = self.offset + std::mem::take(&mut self.drag);
        let (dismissed, offset) = popover::show_moved(
            ctx,
            id,
            self.anchor,
            Placement::Centered,
            WIDTH,
            PADDING,
            true,
            wanted,
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                outcome = self.contents(ui, id, content_width, Some(page_height));
            },
        );
        self.offset = offset;
        if dismissed {
            return Outcome::Cancel;
        }
        self.live(outcome)
    }

    /// Draws the popover as the panel's contents, beside the charts.
    pub fn show_docked(&mut self, ui: &mut Ui) -> Outcome {
        let id = self.id();
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        let outcome = self.contents(ui, id, width, None);
        self.live(outcome)
    }

    fn id(&self) -> Id {
        Id::unique(("pine-settings-popover", self.chart_id, self.instance_id))
    }

    /// Whether a page switcher is shown: a strategy always has one (its Inputs beside its
    /// Properties); another script only when it has both kinds of setting, else it opens straight
    /// on the one it has.
    fn switcher(&self) -> bool {
        self.properties.is_some() || (self.has_inputs() && self.has_style())
    }

    /// Whether edits go to the chart as they are made: chosen, or a docked panel, which has no
    /// Apply.
    fn is_live(&self) -> bool {
        self.auto_apply || self.docked
    }

    /// A frame that left the popover open sends any edit on, when edits apply as they are made.
    fn live(&self, outcome: Outcome) -> Outcome {
        if outcome != Outcome::Open || !self.is_live() {
            return outcome;
        }
        match self.edits() {
            (None, None, None) => Outcome::Open,
            (inputs, style, properties) => Outcome::Live {
                inputs,
                style,
                properties,
            },
        }
    }

    /// `page_height` is the scrolling page's height in a popover; None in a docked panel, where the
    /// page takes what the panel has left.
    fn contents(
        &mut self,
        ui: &mut Ui,
        id: Id,
        content_width: f32,
        page_height: Option<f32>,
    ) -> Outcome {
        let mut outcome = Outcome::Open;
        if self.header(ui, id) {
            outcome = Outcome::Cancel;
        }
        ui.add_space(12.0);
        self.page = self.visible_page();
        if self.switcher() {
            // The app's icon tab bar: a tall track with a raised plate under the page in view,
            // and how many settings each page holds (for Properties, how many are changed).
            let mut tabs = vec![kit::TabItem {
                value: Page::Inputs,
                title: tr!("Inputs"),
                icon: Icon::Sliders,
                count: self.schema.inputs.len(),
            }];
            if let Some(properties) = &self.properties {
                tabs.push(kit::TabItem {
                    value: Page::Properties,
                    title: tr!("Properties"),
                    icon: Icon::Briefcase,
                    count: properties_view::changed(&properties.draft),
                });
            }
            if self.has_style() {
                tabs.push(kit::TabItem {
                    value: Page::Style,
                    title: tr!("Style"),
                    icon: Icon::Palette,
                    count: self.rows.len(),
                });
            }
            kit::tab_bar(ui, id.with("page"), &tabs, &mut self.page);
            ui.add_space(12.0);
        }
        let height = page_height
            .unwrap_or_else(|| (ui.available_height() - DOCKED_FOOTER_HEIGHT).max(MIN_PAGE_HEIGHT));
        let mut area = ScrollArea::vertical()
            .id_salt(("pine-settings-page", self.page as u8))
            .max_height(height)
            .auto_shrink([false, true]);
        if page_height.is_some() {
            // Without this the area's own first guess at its size caps the page.
            area = area.min_scrolled_height(height);
        }
        area.show(ui, |ui| {
            ui.set_width(content_width);
            self.page_content(ui);
        });
        ui.add_space(12.0);
        let footer = self.footer(ui);
        if footer != Outcome::Open {
            outcome = footer;
        }
        outcome
    }

    /// The title, which drags the popover, with the pin and, once the popover stays by itself, a
    /// close button. Returns whether the close button was pressed.
    fn header(&mut self, ui: &mut Ui, id: Id) -> bool {
        let (row, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), HEADER_HEIGHT), Sense::hover());
        let stays = self.docked || self.offset != Vec2::ZERO;
        let button = |index: f32| {
            Rect::from_min_size(
                egui::pos2(row.right() - (index + 1.0) * HEADER_BUTTON, row.top()),
                vec2(HEADER_BUTTON, HEADER_HEIGHT),
            )
        };
        let mut closed = false;
        let mut left = row.right();
        if stays {
            left = button(0.0).left();
            closed = kit::hover_button(
                ui,
                button(0.0),
                id.with("close"),
                Icon::Xmark,
                tr!("Close"),
                true,
                true,
            )
            .clicked();
        }
        if self.dockable {
            let pin = button(if stays { 1.0 } else { 0.0 });
            left = left.min(pin.left());
            if self.docked {
                ui.painter().rect_filled(pin, 6.0, kit::primary(0.12));
            }
            let tooltip = if self.docked {
                tr!("Undock")
            } else {
                tr!("Dock beside the charts")
            };
            if kit::hover_button(ui, pin, id.with("pin"), Icon::Pin, tooltip, true, true).clicked()
            {
                self.docked = !self.docked;
                self.offset = Vec2::ZERO;
                self.drag = Vec2::ZERO;
                self.undocked_now = !self.docked;
            }
        }
        let title = Rect::from_min_max(row.min, egui::pos2(left - 8.0, row.bottom()));
        // One line: a wrapped title would push the footer out of a full-height popover.
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(title)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.add(
                    Label::new(kit::text(
                        &self.title,
                        kit::size::BODY + 1.0,
                        SEMIBOLD,
                        theme::text_primary(),
                    ))
                    .truncate()
                    .selectable(false),
                );
            },
        );
        if !self.docked {
            let grab = ui
                .interact(title, id.with("title"), Sense::drag())
                .on_hover_cursor(CursorIcon::Grab);
            if grab.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                self.drag += grab.drag_delta();
            }
        }
        closed
    }

    fn has_inputs(&self) -> bool {
        !self.schema.inputs.is_empty()
    }

    fn has_style(&self) -> bool {
        !self.rows.is_empty()
    }

    /// The page to show: the chosen one when the script has it, else one it does have. A script
    /// with no setting at all shows the (empty) inputs page.
    fn visible_page(&self) -> Page {
        if self.properties.is_some() {
            return match self.page {
                Page::Style if !self.has_style() => Page::Inputs,
                page => page,
            };
        }
        match (self.has_inputs(), self.has_style()) {
            (false, true) => Page::Style,
            (true, false) | (false, false) => Page::Inputs,
            (true, true) if self.page == Page::Properties => Page::Inputs,
            (true, true) => self.page,
        }
    }

    fn page_content(&mut self, ui: &mut Ui) {
        let scope = self.id().with(("properties", self.docked));
        if self.page == Page::Properties
            && let Some(properties) = &mut self.properties
        {
            if let Some(next) = properties_view::show(
                ui,
                scope,
                &properties.declared,
                &properties.magnifier,
                &properties.draft,
                self.compact,
            ) {
                properties.draft = next;
            }
            return;
        }
        if self.properties.is_some() && self.page == Page::Inputs && !self.has_inputs() {
            ui.label(kit::text(
                tr!("This script has no inputs."),
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            return;
        }
        if !self.has_inputs() && !self.has_style() {
            ui.label(kit::text(
                tr!("This script has no inputs or style options."),
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            return;
        }
        match self.page {
            Page::Style => {
                if let Some(next) = style_view::show(ui, &self.rows, &self.style) {
                    self.style = next;
                }
            }
            Page::Inputs | Page::Properties => {
                let edits = inputs::cards(ui, &self.schema, &self.inputs, self.compact, |_| true);
                for edit in edits {
                    values::apply_edit(&mut self.inputs, &self.schema, edit);
                }
            }
        }
    }

    /// The switches (Compact on the Inputs page, "Reset Style" on the Style page, Auto apply), then
    /// Cancel and Apply at the trailing edge. A docked panel has no buttons: it applies as you go.
    fn footer(&mut self, ui: &mut Ui) -> Outcome {
        let mut outcome = Outcome::Open;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if self.page == Page::Style
                && kit::push_button(ui, None, tr!("Reset Style"), !self.style.is_empty()).clicked()
            {
                self.style.clear();
            }
            if self.page == Page::Properties
                && let Some(properties) = &mut self.properties
                && kit::push_button(
                    ui,
                    None,
                    tr!("Reset Properties"),
                    !properties.draft.is_default(),
                )
                .clicked()
            {
                properties.draft = StrategyProperties::default();
            }
            if matches!(self.page, Page::Inputs | Page::Properties)
                && (self.has_inputs() || self.page == Page::Properties)
            {
                switch_with_label(ui, &mut self.compact, tr_c!("script inputs", "Compact"));
            }
            if !self.docked {
                ui.add_space(8.0);
                switch_with_label(
                    ui,
                    &mut self.auto_apply,
                    tr_c!("script inputs", "Auto apply"),
                );
            }
        });
        if self.docked {
            return outcome;
        }
        ui.add_space(12.0);
        // In a row: a right-to-left layout straight in this column would take all the height left.
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if self.auto_apply {
                    // Everything is on the chart already: only the edit of this frame is left.
                    if kit::sheet_button(ui, tr!("Close"), true, true).clicked() {
                        outcome = self.applied();
                    }
                } else {
                    if kit::sheet_button(ui, tr!("Apply"), true, true).clicked() {
                        outcome = self.applied();
                    }
                    if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                        outcome = Outcome::Cancel;
                    }
                }
            });
        });
        outcome
    }

    /// What Apply asks for. Values nobody touched stay as they were saved: handing them back
    /// retyped would count as a change to the script.
    fn applied(&self) -> Outcome {
        let (inputs, style, properties) = self.edits();
        Outcome::Apply {
            inputs,
            style,
            properties,
        }
    }

    /// What differs from the script as it was saved: the inputs, the style and a strategy's
    /// properties, each None when untouched.
    fn edits(
        &self,
    ) -> (
        Option<InputValues>,
        Option<HashMap<String, String>>,
        Option<StrategyProperties>,
    ) {
        (
            (self.inputs != self.opened).then(|| self.inputs.clone()),
            (self.style != self.opened_style).then(|| self.applied_style()),
            self.properties
                .as_ref()
                .filter(|properties| properties.draft != properties.opened)
                .map(|properties| properties.draft.clone()),
        )
    }

    /// The style choices that still belong to an output the script draws.
    fn applied_style(&self) -> HashMap<String, String> {
        if self.rows.is_empty() {
            self.style.clone()
        } else {
            StyleOverrides::pruned(self.style.clone(), &self.rows)
        }
    }
}

/// A switch with its label at its trailing side.
fn switch_with_label(ui: &mut Ui, on: &mut bool, label: &str) {
    card::switch(ui, on);
    ui.label(kit::text(
        label,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_secondary(),
    ));
}

/// [`rebase`] for a strategy's properties, setting by setting: one edited here stands, the others
/// follow the change made elsewhere, so Apply never writes back what an agent or an undo changed.
fn rebase_properties(
    draft: &mut StrategyProperties,
    opened: &mut StrategyProperties,
    now: &StrategyProperties,
) {
    if opened == now {
        return;
    }
    macro_rules! follow {
        ($($field:ident).+) => {
            if draft.$($field).+ == opened.$($field).+ {
                draft.$($field).+ = now.$($field).+.clone();
            }
        };
    }
    follow!(overrides.initial_capital);
    follow!(overrides.quantity);
    follow!(overrides.commission_percent);
    follow!(overrides.slippage_ticks);
    follow!(overrides.pyramiding);
    follow!(overrides.process_orders_on_close);
    follow!(magnifier);
    *opened = now.clone();
}

/// Moves `draft`, edited from `opened`, onto `now`: the entries edited keep their edit, every
/// other one is `now`'s.
fn rebase<V: Clone + PartialEq>(
    draft: &mut HashMap<String, V>,
    opened: &mut HashMap<String, V>,
    now: HashMap<String, V>,
) {
    if *opened == now {
        return;
    }
    let mut next = now.clone();
    for key in draft.keys().chain(opened.keys()) {
        if draft.get(key) != opened.get(key) {
            match draft.get(key) {
                Some(value) => next.insert(key.clone(), value.clone()),
                None => next.remove(key),
            };
        }
    }
    *draft = next;
    *opened = now;
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_pine::compiler::program::InputValue;
    use degenview_pine::outputs::style_overrides::StyleKind;
    use eframe::egui::{self, pos2, vec2};

    fn instance(source: &str) -> PineInstance {
        PineInstance::new(1, None, "Test", source)
    }

    fn row() -> StyleRow {
        StyleRow {
            kind: StyleKind::Plot,
            output_id: 0,
            title: "Plot 1".into(),
            default_color: Some(0xff00_00ff),
            default_width: Some(2),
        }
    }

    fn no_magnifier() -> Option<crate::ui::pine::properties_view::MagnifierChoices> {
        Some(Err(
            crate::host::pine::chart::magnifier::Unavailable::NoShorterTimeframe,
        ))
    }

    fn anchor() -> Rect {
        Rect::from_min_size(pos2(300.0, 40.0), vec2(80.0, 20.0))
    }

    fn draw(popover: &mut PineSettingsPopover) -> Outcome {
        let ctx = Context::default();
        let mut outcome = Outcome::Open;
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                outcome = popover.show(ui.ctx());
            });
            output.textures_delta.clear();
        }
        outcome
    }

    #[test]
    fn the_title_is_the_declaration_and_the_schema_comes_from_the_source() {
        let source =
            "//@version=5\nindicator(\"My RSI\")\nlen = input.int(14, \"Length\")\nplot(close)";
        let popover =
            PineSettingsPopover::open(3, &instance(source), Vec::new(), no_magnifier(), anchor());
        assert_eq!(popover.title, "My RSI");
        assert_eq!(popover.schema.inputs.len(), 1);
        assert!(popover.is_for(3, 1) && !popover.is_for(2, 1));
    }

    #[test]
    fn a_property_changed_elsewhere_is_kept_beside_one_edited_here() {
        use crate::model::pine::strategy_properties::SettingOverrides;
        let strategy = "//@version=6\nstrategy(\"S\")\nplot(close)";
        let mut popover =
            PineSettingsPopover::open(1, &instance(strategy), Vec::new(), no_magnifier(), anchor());
        popover
            .properties
            .as_mut()
            .unwrap()
            .draft
            .overrides
            .initial_capital = Some(5_000.0);
        // An agent sets the slippage meanwhile.
        let mut elsewhere = instance(strategy);
        elsewhere.properties.overrides = SettingOverrides {
            slippage_ticks: Some(3),
            ..SettingOverrides::default()
        };
        popover.follow(&elsewhere);
        let Outcome::Apply {
            properties: Some(applied),
            ..
        } = popover.applied()
        else {
            panic!("the capital edited here is applied");
        };
        assert_eq!(applied.overrides.initial_capital, Some(5_000.0));
        assert_eq!(
            applied.overrides.slippage_ticks,
            Some(3),
            "not undone by Apply"
        );
    }

    #[test]
    fn a_strategy_has_a_properties_page_whose_edits_are_applied_with_the_rest() {
        use crate::model::pine::strategy_properties::SettingOverrides;
        let strategy = "//@version=6\nstrategy(\"S\")\nplot(close)";
        let mut popover =
            PineSettingsPopover::open(1, &instance(strategy), Vec::new(), no_magnifier(), anchor());
        assert!(popover.properties.is_some());
        popover.show_page(Page::Properties);
        assert_eq!(popover.page, Page::Properties);
        assert_eq!(
            popover.applied(),
            Outcome::Apply {
                inputs: None,
                style: None,
                properties: None,
            }
        );
        let richer = StrategyProperties {
            overrides: SettingOverrides {
                initial_capital: Some(5_000.0),
                ..SettingOverrides::default()
            },
            ..StrategyProperties::default()
        };
        popover.properties.as_mut().unwrap().draft = richer.clone();
        assert_eq!(
            popover.applied(),
            Outcome::Apply {
                inputs: None,
                style: None,
                properties: Some(richer.clone()),
            }
        );
        popover.set_auto_apply(true);
        assert!(matches!(
            popover.live(Outcome::Open),
            Outcome::Live { properties: Some(sent), .. } if sent == richer
        ));
        // Undo on the chart takes the page back with it while nothing else was edited there.
        let mut applied = instance(strategy);
        applied.properties = richer.clone();
        popover.follow(&applied);
        assert_eq!(popover.live(Outcome::Open), Outcome::Open);
        popover.follow(&instance(strategy));
        assert!(popover.properties.as_ref().unwrap().draft.is_default());

        let indicator =
            PineSettingsPopover::open(1, &instance(PRICE), Vec::new(), no_magnifier(), anchor());
        assert!(indicator.properties.is_none());
    }

    fn with_level_edited(source: &str) -> PineSettingsPopover {
        let mut popover =
            PineSettingsPopover::open(1, &instance(source), Vec::new(), no_magnifier(), anchor());
        popover
            .inputs
            .insert("level".to_owned(), InputValue::Float(101.5));
        popover
    }

    const PRICE: &str =
        "//@version=6\nindicator(\"X\")\nlevel = input.price(100, \"Level\")\nplot(close)";

    #[test]
    fn auto_apply_sends_each_edit_on_and_keeps_the_popover_open() {
        let mut popover = with_level_edited(PRICE);
        // Off, an edit waits for Apply.
        assert_eq!(popover.live(Outcome::Open), Outcome::Open);
        popover.set_auto_apply(true);
        let Outcome::Live { inputs, style, .. } = popover.live(Outcome::Open) else {
            panic!("an edit goes to the chart at once");
        };
        assert_eq!(
            inputs.and_then(|inputs| inputs.get("level").cloned()),
            Some(InputValue::Float(101.5))
        );
        assert_eq!(style, None);
        // Nothing edited, nothing sent; a press on Cancel or Apply is not turned into an edit.
        let untouched =
            PineSettingsPopover::open(1, &instance(PRICE), Vec::new(), no_magnifier(), anchor());
        let mut untouched = untouched;
        untouched.set_auto_apply(true);
        assert_eq!(untouched.live(Outcome::Open), Outcome::Open);
        assert_eq!(popover.live(Outcome::Cancel), Outcome::Cancel);
    }

    #[test]
    fn a_docked_panel_applies_as_you_go_without_the_switch() {
        let mut popover = with_level_edited(PRICE);
        assert!(!popover.is_auto_apply());
        popover.set_docked(true);
        assert!(matches!(popover.live(Outcome::Open), Outcome::Live { .. }));
    }

    /// What Live sent is the saved script by the next frame: it must not be sent again.
    #[test]
    fn an_edit_that_has_reached_the_chart_is_not_sent_twice() {
        let mut popover = with_level_edited(PRICE);
        popover.set_auto_apply(true);
        let Outcome::Live {
            inputs: Some(sent), ..
        } = popover.live(Outcome::Open)
        else {
            panic!("sent");
        };
        let mut saved = instance(PRICE);
        saved.set_input_values(&sent);
        popover.follow(&saved);
        assert_eq!(popover.live(Outcome::Open), Outcome::Open);
        assert_eq!(
            popover.inputs.get("level"),
            Some(&InputValue::Float(101.5)),
            "the edit stays on the page"
        );
    }

    /// The panel and the popover that takes its place are both drawn in the frame of the press:
    /// that press must undock for good, and no widget may be in both.
    #[test]
    fn the_pin_undocks_a_docked_panel_for_good() {
        let ctx = Context::default();
        let mut popover = with_level_edited(PRICE);
        popover.set_docked(true);
        let size = vec2(760.0, 520.0);
        let frame = |events: Vec<egui::Event>, popover: &mut PineSettingsPopover| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                if popover.is_docked() {
                    egui::Panel::right("test-dock")
                        .exact_size(DOCK_WIDTH)
                        .frame(egui::Frame::new().inner_margin(egui::Margin::same(DOCK_PADDING)))
                        .show(ui, |ui| popover.show_docked(ui));
                }
                if !popover.is_docked() {
                    popover.show(ui.ctx());
                }
            });
            output.textures_delta.clear();
        };
        for _ in 0..3 {
            frame(Vec::new(), &mut popover);
        }
        // The pin is the second button from the right edge, on the title's row.
        let pin = pos2(size.x - f32::from(DOCK_PADDING) - 1.0 - 36.0, 28.0);
        frame(vec![egui::Event::PointerMoved(pin)], &mut popover);
        frame(vec![button(pin, true), button(pin, false)], &mut popover);
        assert!(!popover.is_docked(), "the press on the pin undocks");
        for _ in 0..3 {
            frame(Vec::new(), &mut popover);
        }
        assert!(!popover.is_docked(), "and it stays undocked");
    }

    #[test]
    fn a_docked_panel_draws_in_a_panel_and_sends_its_edit() {
        let mut popover = with_level_edited(PRICE);
        popover.set_docked(true);
        let ctx = Context::default();
        let mut outcome = Outcome::Open;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            outcome = popover.show_docked(ui);
        });
        output.textures_delta.clear();
        assert!(matches!(outcome, Outcome::Live { .. }));
    }

    #[test]
    fn apply_hands_back_inputs_only_when_one_changed() {
        let source =
            "//@version=6\nindicator(\"X\")\nlevel = input.price(100, \"Level\")\nplot(close)";
        let mut saved = instance(source);
        // Saved before decimal inputs were typed: a whole number for a price.
        saved.set_input_values(&InputValues::from([(
            "level".to_owned(),
            InputValue::Int(100),
        )]));
        let mut popover =
            PineSettingsPopover::open(1, &saved, Vec::new(), no_magnifier(), anchor());
        assert!(matches!(
            popover.applied(),
            Outcome::Apply { inputs: None, .. }
        ));
        popover
            .inputs
            .insert("level".to_owned(), InputValue::Float(101.5));
        assert!(matches!(
            popover.applied(),
            Outcome::Apply {
                inputs: Some(_),
                ..
            }
        ));
    }

    /// An undo while the popover is up: Apply must not put the undone values back.
    #[test]
    fn what_was_not_edited_follows_the_script_as_it_changes_underneath() {
        let source = "//@version=6\nindicator(\"X\")\na = input.int(1, \"A\")\n\
            b = input.int(2, \"B\")\nplot(close)";
        let mut changed = instance(source);
        changed.set_input_values(&InputValues::from([("a".to_owned(), InputValue::Int(5))]));
        changed
            .style_overrides
            .insert("plot.0.visible".into(), "false".into());
        let mut popover =
            PineSettingsPopover::open(1, &changed, Vec::new(), no_magnifier(), anchor());
        let undone = instance(source);
        popover.follow(&undone);
        assert_eq!(
            popover.applied(),
            Outcome::Apply {
                inputs: None,
                style: None,
                properties: None,
            }
        );

        let mut popover =
            PineSettingsPopover::open(1, &changed, Vec::new(), no_magnifier(), anchor());
        popover.inputs.insert("b".to_owned(), InputValue::Int(7));
        popover.follow(&undone);
        assert_eq!(
            popover.applied(),
            Outcome::Apply {
                inputs: Some(InputValues::from([("b".to_owned(), InputValue::Int(7))])),
                style: None,
                properties: None,
            }
        );
    }

    #[test]
    fn the_pages_follow_what_the_script_has() {
        let with_inputs =
            "//@version=5\nindicator(\"X\")\nlen = input.int(14, \"Length\")\nplot(close)";
        let page = |source: &str, rows: Vec<StyleRow>, chosen: Page| {
            let mut popover =
                PineSettingsPopover::open(1, &instance(source), rows, no_magnifier(), anchor());
            popover.page = chosen;
            draw(&mut popover);
            (popover.has_inputs(), popover.has_style(), popover.page)
        };
        // Both: the switcher is there and the choice is kept.
        assert_eq!(
            page(with_inputs, vec![row()], Page::Style),
            (true, true, Page::Style)
        );
        assert_eq!(
            page(with_inputs, vec![row()], Page::Inputs),
            (true, true, Page::Inputs)
        );
        // Only inputs: no Style page to be on.
        assert_eq!(
            page(with_inputs, Vec::new(), Page::Style),
            (true, false, Page::Inputs)
        );
        // Only style: straight to it, whatever page was remembered.
        assert_eq!(
            page("plot(close)", vec![row()], Page::Inputs),
            (false, true, Page::Style)
        );
        // Neither: the empty inputs page.
        assert_eq!(
            page("plot(close)", Vec::new(), Page::Style),
            (false, false, Page::Inputs)
        );
    }

    #[test]
    fn apply_drops_style_choices_for_outputs_that_are_gone() {
        let mut popover = PineSettingsPopover::open(
            1,
            &instance("plot(close)"),
            vec![row()],
            no_magnifier(),
            anchor(),
        );
        popover
            .style
            .insert("plot.0.visible".into(), "false".into());
        popover
            .style
            .insert("plot.9.visible".into(), "false".into());
        let kept = popover.applied_style();
        assert_eq!(kept.len(), 1);
        assert!(kept.contains_key("plot.0.visible"));
        // With no rows to judge by (the script has not run) nothing is dropped.
        popover.rows.clear();
        assert_eq!(popover.applied_style().len(), 2);
    }

    /// Many inputs, a legend chip half way down the window: the popover takes the window's whole
    /// height instead of one side of the chip, and stays inside it, with and without the page
    /// switcher.
    #[test]
    fn a_long_list_of_inputs_takes_the_windows_height() {
        let inputs: String = (0..40)
            .map(|n| format!("i{n} = input.int({n}, \"Input {n}\")\n"))
            .collect();
        let title = "A very long indicator name ".repeat(6);
        let source = format!("//@version=6\nindicator(\"{title}\")\n{inputs}plot(close)");
        let id = Id::unique(("pine-settings-popover", 1_u64, 1_u64));
        for (height, rows) in [(900.0, Vec::new()), (1400.0, vec![row()])] {
            let anchor = Rect::from_min_size(pos2(300.0, height / 2.0), vec2(80.0, 20.0));
            let mut popover =
                PineSettingsPopover::open(1, &instance(&source), rows, no_magnifier(), anchor);
            let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, height));
            let ctx = Context::default();
            for _ in 0..4 {
                let raw = egui::RawInput {
                    screen_rect: Some(window),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(raw, |ui| {
                    popover.show(ui.ctx());
                });
                output.textures_delta.clear();
            }
            let panel = ctx
                .memory(|memory| memory.area_rect(id))
                .expect("the popover");
            assert!(panel.height() > height - 80.0, "{panel:?}");
            assert!(window.contains_rect(panel), "{panel:?}");
            // Clear of the tab strip and its window buttons.
            assert!(
                panel.top() >= crate::ui::window::tab_bar::HEIGHT,
                "{panel:?}"
            );
        }
    }

    /// Compact rows fit more of a long list in the same popover.
    #[test]
    fn compact_rows_are_shorter() {
        let source = "//@version=6\nindicator(\"X\")\n\
            a = input.int(1, \"A\", tooltip = \"What A is for\")\n\
            b = input.bool(true, \"B\")\nc = input.string(\"x\", \"C\")\nplot(close)";
        let id = Id::unique(("pine-settings-popover", 1_u64, 1_u64));
        let height = |compact: bool| {
            let mut popover = PineSettingsPopover::open(
                1,
                &instance(source),
                Vec::new(),
                no_magnifier(),
                anchor(),
            );
            popover.set_compact(compact);
            let ctx = Context::default();
            for _ in 0..4 {
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 900.0))),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(raw, |ui| {
                    popover.show(ui.ctx());
                });
                output.textures_delta.clear();
            }
            assert_eq!(popover.is_compact(), compact);
            ctx.memory(|memory| memory.area_rect(id))
                .expect("the popover")
                .height()
        };
        let (full, compact) = (height(false), height(true));
        assert!(compact < full - 60.0, "{compact} against {full}");
    }

    /// Draws `popover` once in a 1000 by 900 window and returns where its panel is.
    fn frame_in(
        ctx: &Context,
        popover: &mut PineSettingsPopover,
        events: Vec<egui::Event>,
    ) -> (Outcome, Rect) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut outcome = Outcome::Open;
        let mut output = ctx.run_ui(raw, |ui| outcome = popover.show(ui.ctx()));
        output.textures_delta.clear();
        let id = Id::unique(("pine-settings-popover", 1_u64, 1_u64));
        let panel = ctx
            .memory(|memory| memory.area_rect(id))
            .expect("the popover");
        (outcome, panel)
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// A page or a density that makes the popover shorter must neither close it nor move the part
    /// under the pointer.
    #[test]
    fn a_click_that_shortens_the_popover_leaves_it_open_and_its_top_in_place() {
        let inputs: String = (0..40)
            .map(|n| format!("i{n} = input.int({n}, \"Input {n}\")\n"))
            .collect();
        let source = format!("//@version=6\nindicator(\"X\")\n{inputs}plot(close)");
        for top in [120.0, 450.0, 800.0] {
            for in_one_frame in [true, false] {
                let anchor = Rect::from_min_size(pos2(300.0, top), vec2(80.0, 20.0));
                let mut popover = PineSettingsPopover::open(
                    1,
                    &instance(&source),
                    vec![row()],
                    no_magnifier(),
                    anchor,
                );
                let ctx = Context::default();
                let mut tall = Rect::NOTHING;
                for _ in 0..4 {
                    tall = frame_in(&ctx, &mut popover, Vec::new()).1;
                }
                // The Style half of the page switcher.
                let at = pos2(tall.left() + tall.width() * 0.75, tall.top() + 71.0);
                frame_in(&ctx, &mut popover, vec![egui::Event::PointerMoved(at)]);
                let mut seen = Vec::new();
                if in_one_frame {
                    seen.push(frame_in(
                        &ctx,
                        &mut popover,
                        vec![button(at, true), button(at, false)],
                    ));
                } else {
                    seen.push(frame_in(&ctx, &mut popover, vec![button(at, true)]));
                    seen.push(frame_in(&ctx, &mut popover, vec![button(at, false)]));
                }
                for _ in 0..4 {
                    seen.push(frame_in(&ctx, &mut popover, Vec::new()));
                }
                let case = format!("anchor {top}, one frame {in_one_frame}: {tall:?} {seen:?}");
                assert_eq!(popover.page, Page::Style, "{case}");
                assert!(
                    seen.iter().all(|(outcome, _)| *outcome == Outcome::Open),
                    "{case}"
                );
                let short = seen.last().expect("frames").1;
                assert!(short.height() < tall.height(), "{case}");
                assert!(short.contains(at), "{case}");
            }
        }
    }

    /// The Compact switch sits at the bottom, so turning it on pulls the panel out from under the
    /// pointer: that click is still one inside the popover.
    #[test]
    fn turning_compact_on_does_not_close_the_popover() {
        let inputs: String = (0..8)
            .map(|n| format!("i{n} = input.int({n}, \"Input {n}\")\n"))
            .collect();
        let source = format!("//@version=6\nindicator(\"X\")\n{inputs}plot(close)");
        for top in [60.0, 450.0, 820.0] {
            let anchor = Rect::from_min_size(pos2(300.0, top), vec2(80.0, 20.0));
            let mut popover = PineSettingsPopover::open(
                1,
                &instance(&source),
                Vec::new(),
                no_magnifier(),
                anchor,
            );
            let ctx = Context::default();
            let mut full = Rect::NOTHING;
            for _ in 0..4 {
                full = frame_in(&ctx, &mut popover, Vec::new()).1;
            }
            let at = pos2(full.left() + 34.0, full.bottom() - 70.0);
            // The pointed edge takes the bottom of a popover above its anchor.
            let at = if full.bottom() < anchor.top() {
                at - vec2(0.0, 9.0)
            } else {
                at
            };
            frame_in(&ctx, &mut popover, vec![egui::Event::PointerMoved(at)]);
            let click = vec![button(at, true), button(at, false)];
            let mut outcomes = vec![frame_in(&ctx, &mut popover, click).0];
            for _ in 0..3 {
                outcomes.push(frame_in(&ctx, &mut popover, Vec::new()).0);
            }
            assert!(popover.is_compact(), "anchor {top}: {full:?}");
            assert!(
                outcomes.iter().all(|outcome| *outcome == Outcome::Open),
                "anchor {top}: {outcomes:?}"
            );
        }
    }

    /// Above its anchor the popover hangs from its bottom, so a shorter page moves the switcher
    /// away from the pointer: that click is still one inside the popover.
    #[test]
    fn a_shorter_page_does_not_close_a_popover_above_its_anchor() {
        let inputs: String = (0..8)
            .map(|n| format!("i{n} = input.int({n}, \"Input {n}\")\n"))
            .collect();
        let source = format!("//@version=6\nindicator(\"X\")\n{inputs}plot(close)");
        let anchor = Rect::from_min_size(pos2(300.0, 850.0), vec2(80.0, 20.0));
        let mut popover =
            PineSettingsPopover::open(1, &instance(&source), vec![row()], no_magnifier(), anchor);
        let ctx = Context::default();
        let mut tall = Rect::NOTHING;
        for _ in 0..4 {
            tall = frame_in(&ctx, &mut popover, Vec::new()).1;
        }
        assert!(tall.bottom() <= anchor.top(), "{tall:?}");
        let at = pos2(tall.left() + tall.width() * 0.75, tall.top() + 66.0);
        frame_in(&ctx, &mut popover, vec![egui::Event::PointerMoved(at)]);
        let click = vec![button(at, true), button(at, false)];
        let mut outcomes = vec![frame_in(&ctx, &mut popover, click).0];
        for _ in 0..3 {
            outcomes.push(frame_in(&ctx, &mut popover, Vec::new()).0);
        }
        assert_eq!(popover.page, Page::Style);
        assert!(
            outcomes.iter().all(|outcome| *outcome == Outcome::Open),
            "{outcomes:?}"
        );
    }

    /// The popover as pictures. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_popover() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let source = "//@version=5\nindicator(\"Squeeze Momentum\")\nlen = input.int(20, \"Length\")\nmult = input.float(2.0, \"Multiplier\")\nplot(close)";
        for (name, page) in [
            ("popover-inputs", Page::Inputs),
            ("popover-style", Page::Style),
        ] {
            let mut popover = PineSettingsPopover::open(
                1,
                &instance(source),
                vec![row()],
                no_magnifier(),
                anchor(),
            );
            popover.page = page;
            let mut screen = Screen::new(vec2(560.0, 520.0));
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(Vec::new(), |ui| {
                    popover.show(ui.ctx());
                }));
            }
            screen.save(name, last.expect("a frame"));
        }
        // Dragged away from its chip, then docked.
        let source = "//@version=5\nindicator(\"Squeeze Momentum\")\nlen = input.int(20, \"Length\")\nmult = input.float(2.0, \"Multiplier\")\nplot(close)";
        let mut popover =
            PineSettingsPopover::open(1, &instance(source), vec![row()], no_magnifier(), anchor());
        popover.offset = vec2(-60.0, 150.0);
        let mut screen = Screen::new(vec2(760.0, 520.0));
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(Vec::new(), |ui| {
                popover.show(ui.ctx());
            }));
        }
        screen.save("popover-dragged", last.expect("a frame"));
        let mut popover =
            PineSettingsPopover::open(1, &instance(source), vec![row()], no_magnifier(), anchor());
        popover.set_docked(true);
        let mut screen = Screen::new(vec2(760.0, 520.0));
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(Vec::new(), |ui| {
                egui::Panel::right("test-dock")
                    .default_size(DOCK_WIDTH)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::chrome())
                            .inner_margin(egui::Margin::same(DOCK_PADDING)),
                    )
                    .show(ui, |ui| popover.show_docked(ui));
            }));
        }
        screen.save("popover-docked", last.expect("a frame"));
        let inputs: String = (0..30)
            .map(|n| format!("i{n} = input.int({n}, \"Input {n}\")\n"))
            .collect();
        let source = format!("//@version=6\nindicator(\"Many inputs\")\n{inputs}plot(close)");
        for (name, top) in [("popover-long-top", 100.0), ("popover-long-middle", 450.0)] {
            let anchor = Rect::from_min_size(pos2(300.0, top), vec2(80.0, 20.0));
            let mut popover = PineSettingsPopover::open(
                1,
                &instance(&source),
                vec![row()],
                no_magnifier(),
                anchor,
            );
            let mut screen = Screen::new(vec2(900.0, 900.0));
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(Vec::new(), |ui| {
                    popover.show(ui.ctx());
                }));
            }
            screen.save(name, last.expect("a frame"));
        }
        let source = "//@version=6\nindicator(\"Every kind\")\n\
            a = input.int(14, \"Length\", tooltip = \"Bars the average looks back over\")\n\
            b = input.float(2.0, \"A rather long input name that has to wrap in the row\", tooltip = \"Both at once\")\n\
            c = input.bool(true, \"Show the band\", group = \"Look\")\n\
            d = input.string(\"EMA\", \"Average\", options = [\"EMA\", \"SMA\"], group = \"Look\")\n\
            e = input.color(color.red, \"Colour\", group = \"Look\")\n\
            f = input.source(close, \"Source\")\n\
            g = input.session(\"0930-1600\", \"Session\")\n\
            h = input.time(0, \"From\")\n\
            i = input.text_area(\"note\", \"Notes\")\nplot(close)";
        for (name, compact) in [
            ("popover-kinds-full", false),
            ("popover-kinds-compact", true),
        ] {
            let mut popover = PineSettingsPopover::open(
                1,
                &instance(source),
                vec![row()],
                no_magnifier(),
                anchor(),
            );
            popover.set_compact(compact);
            let mut screen = Screen::new(vec2(900.0, 900.0));
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(Vec::new(), |ui| {
                    popover.show(ui.ctx());
                }));
            }
            screen.save(name, last.expect("a frame"));
        }
    }

    #[test]
    fn escape_in_an_input_leaves_the_field_before_the_popover() {
        use crate::ui::kit::focus::testing::{key, type_into};
        use crate::ui::render_tests::Screen;
        use eframe::egui::{Event, Key, Modifiers, PointerButton};
        let source = "//@version=5\nindicator(\"X\")\nlen = input.int(14, \"Length\")\nplot(close)";
        let mut popover =
            PineSettingsPopover::open(1, &instance(source), Vec::new(), no_magnifier(), anchor());
        let mut screen = Screen::new(egui::vec2(900.0, 700.0));
        let ctx = screen.ctx.clone();
        let mut frame = |events: Vec<Event>| {
            let mut outcome = Outcome::Open;
            let output = screen.run(events, |ui| outcome = popover.show(ui.ctx()));
            (outcome, popover.inputs.len(), output)
        };
        // A click in the field says which widget it is.
        for _ in 0..3 {
            frame(Vec::new());
        }
        let value = Screen::rect_of(&frame(Vec::new()).2, "14").expect("the field");
        let at = value.center();
        frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        let edit = ctx.memory(|memory| memory.focused()).expect("in the field");
        let escape = || vec![key(Key::Escape, Modifiers::NONE)];
        let mut held = |events| {
            let (outcome, inputs, _) = frame(events);
            (outcome, inputs)
        };

        type_into(&ctx, edit, Some("30"), |events| {
            held(events);
        });
        assert_eq!(held(escape()), (Outcome::Open, 0));
        assert_eq!(held(Vec::new()), (Outcome::Open, 0), "nothing was set");
        assert_ne!(held(escape()).0, Outcome::Open, "the next Esc closes it");
    }
}
