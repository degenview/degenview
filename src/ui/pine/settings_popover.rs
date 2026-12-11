//! Inputs and Style for one applied Pine script, with explicit Apply and Cancel so the script does
//! not rerun on every keystroke. Ported from `PineInstanceSettingsPopover`; the chart legend's
//! chips and the chart settings sheet's script rows both open it, pointing at themselves.

use super::style_view;
use crate::i18n::{tr, tr_c};
use crate::model::pine::instance::PineInstance;
use crate::pine::compiler;
use crate::pine::compiler::program::InputSchema;
use crate::pine::inputs::values::{self, InputValues};
use crate::pine::outputs::style_overrides::{StyleOverrides, StyleRow};
use crate::pine::syntax::token::Limits;
use crate::pine_studio::inputs;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::icons::Icon;
use crate::ui::kit::popover;
use crate::ui::kit::{self, SEMIBOLD};
use crate::ui::settings::card;
use crate::ui::theme;
use eframe::egui::{Align, Context, Id, Label, Layout, Rect, ScrollArea, Ui};
use std::collections::HashMap;

const WIDTH: f32 = 480.0;
const PADDING: i8 = 16;
const MIN_PAGE_HEIGHT: f32 = 160.0;
/// What the popover spends on everything but the page: title, footer and padding.
const CHROME_HEIGHT: f32 = 104.0;
/// What the page switcher adds to that.
const SWITCHER_HEIGHT: f32 = 46.0;

/// The scrolling page takes all the height a popover can have, so a script with many inputs scrolls as
/// little as possible.
fn page_height(window_height: f32, switcher: bool) -> f32 {
    let chrome = CHROME_HEIGHT + if switcher { SWITCHER_HEIGHT } else { 0.0 };
    (popover::max_height(window_height) - chrome).max(MIN_PAGE_HEIGHT)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    Inputs,
    Style,
}

/// What the popover wants after a frame.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Open,
    Cancel,
    Apply {
        /// None when no input was changed.
        inputs: Option<InputValues>,
        /// None when no style was changed.
        style: Option<HashMap<String, String>>,
    },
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
    page: Page,
    /// Inputs as slim rows without descriptions: the user's choice, which the opener saves.
    compact: bool,
}

impl PineSettingsPopover {
    /// `rows` are the styleable outputs of the script's last run; with none (it has not run, or
    /// draws nothing) there is no Style page.
    pub fn open(chart_id: u64, instance: &PineInstance, rows: Vec<StyleRow>, anchor: Rect) -> Self {
        let program = compiler::compile(&instance.source, Limits::default(), &LibraryRegistry);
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
            page: Page::Inputs,
            compact: false,
        }
    }

    pub fn is_compact(&self) -> bool {
        self.compact
    }

    pub fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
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

    pub fn show(&mut self, ctx: &Context) -> Outcome {
        let id = Id::unique(("pine-settings-popover", self.chart_id, self.instance_id));
        let mut outcome = Outcome::Open;
        let content_width = WIDTH - 2.0 * f32::from(PADDING) - 2.0;
        let switcher = self.has_inputs() && self.has_style();
        let page_height = page_height(ctx.content_rect().height(), switcher);
        let dismissed = popover::show(ctx, id, self.anchor, WIDTH, PADDING, true, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // One line: a wrapped title would push the footer out of a full-height popover.
            ui.add(
                Label::new(kit::text(
                    &self.title,
                    kit::size::BODY + 1.0,
                    SEMIBOLD,
                    theme::text_primary(),
                ))
                .truncate(),
            );
            ui.add_space(12.0);
            // Only a script with both kinds of setting gets the page switcher; one with a single
            // kind opens straight on it.
            self.page = self.visible_page();
            if switcher {
                // The app's icon tab bar: a tall track with a raised plate under the page in view,
                // and how many settings each page holds.
                kit::tab_bar(
                    ui,
                    id.with("page"),
                    &[
                        kit::TabItem {
                            value: Page::Inputs,
                            title: tr!("Inputs"),
                            icon: Icon::Sliders,
                            count: self.schema.inputs.len(),
                        },
                        kit::TabItem {
                            value: Page::Style,
                            title: tr!("Style"),
                            icon: Icon::Palette,
                            count: self.rows.len(),
                        },
                    ],
                    &mut self.page,
                );
                ui.add_space(12.0);
            }
            ScrollArea::vertical()
                .id_salt(("pine-settings-page", self.page as u8))
                .max_height(page_height)
                // Without this the area's own first guess at its size caps the page.
                .min_scrolled_height(page_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(content_width);
                    self.page_content(ui);
                });
            ui.add_space(12.0);
            outcome = self.footer(ui);
        });
        if dismissed {
            return Outcome::Cancel;
        }
        outcome
    }

    fn has_inputs(&self) -> bool {
        !self.schema.inputs.is_empty()
    }

    fn has_style(&self) -> bool {
        !self.rows.is_empty()
    }

    /// The page to show: the chosen one when the script has it, else the one it does have.
    /// A script with neither shows the (empty) inputs page.
    fn visible_page(&self) -> Page {
        match (self.has_inputs(), self.has_style()) {
            (false, true) => Page::Style,
            (true, false) | (false, false) => Page::Inputs,
            (true, true) => self.page,
        }
    }

    fn page_content(&mut self, ui: &mut Ui) {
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
            Page::Inputs => {
                let edits = inputs::cards(ui, &self.schema, &self.inputs, self.compact, |_| true);
                for edit in edits {
                    values::apply_edit(&mut self.inputs, &self.schema, edit);
                }
            }
        }
    }

    /// The Compact switch on the Inputs page or "Reset Style" on the Style page, then Cancel and
    /// Apply at the trailing edge.
    fn footer(&mut self, ui: &mut Ui) -> Outcome {
        let mut outcome = Outcome::Open;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if self.page == Page::Style
                && kit::push_button(ui, None, tr!("Reset Style"), !self.style.is_empty()).clicked()
            {
                self.style.clear();
            }
            if self.page == Page::Inputs && self.has_inputs() {
                card::switch(ui, &mut self.compact);
                ui.label(kit::text(
                    tr_c!("script inputs", "Compact"),
                    kit::size::BODY,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::sheet_button(ui, tr!("Apply"), true, true).clicked() {
                    outcome = self.applied();
                }
                if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                    outcome = Outcome::Cancel;
                }
            });
        });
        outcome
    }

    /// What Apply asks for. Values nobody touched stay as they were saved: handing them back
    /// retyped would count as a change to the script.
    fn applied(&self) -> Outcome {
        Outcome::Apply {
            inputs: (self.inputs != self.opened).then(|| self.inputs.clone()),
            style: (self.style != self.opened_style).then(|| self.applied_style()),
        }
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
    use crate::pine::compiler::program::InputValue;
    use crate::pine::outputs::style_overrides::StyleKind;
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
        let popover = PineSettingsPopover::open(3, &instance(source), Vec::new(), anchor());
        assert_eq!(popover.title, "My RSI");
        assert_eq!(popover.schema.inputs.len(), 1);
        assert!(popover.is_for(3, 1) && !popover.is_for(2, 1));
    }

    #[test]
    fn the_popover_draws_both_pages_and_waits_for_a_choice() {
        let source = "//@version=5\nindicator(\"X\")\nlen = input.int(14, \"Length\")\nplot(close)";
        let mut popover = PineSettingsPopover::open(1, &instance(source), vec![row()], anchor());
        assert_eq!(draw(&mut popover), Outcome::Open);
        popover.page = Page::Style;
        popover
            .style
            .insert("plot.0.visible".into(), "false".into());
        assert_eq!(draw(&mut popover), Outcome::Open);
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
        let mut popover = PineSettingsPopover::open(1, &saved, Vec::new(), anchor());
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
        let mut popover = PineSettingsPopover::open(1, &changed, Vec::new(), anchor());
        let undone = instance(source);
        popover.follow(&undone);
        assert_eq!(
            popover.applied(),
            Outcome::Apply {
                inputs: None,
                style: None
            }
        );

        let mut popover = PineSettingsPopover::open(1, &changed, Vec::new(), anchor());
        popover.inputs.insert("b".to_owned(), InputValue::Int(7));
        popover.follow(&undone);
        assert_eq!(
            popover.applied(),
            Outcome::Apply {
                inputs: Some(InputValues::from([("b".to_owned(), InputValue::Int(7))])),
                style: None
            }
        );
    }

    #[test]
    fn a_script_with_nothing_to_style_stays_on_its_inputs() {
        let mut popover =
            PineSettingsPopover::open(1, &instance("plot(close)"), Vec::new(), anchor());
        popover.page = Page::Style;
        draw(&mut popover);
        assert_eq!(popover.page, Page::Inputs);
    }

    #[test]
    fn the_pages_follow_what_the_script_has() {
        let with_inputs =
            "//@version=5\nindicator(\"X\")\nlen = input.int(14, \"Length\")\nplot(close)";
        let page = |source: &str, rows: Vec<StyleRow>, chosen: Page| {
            let mut popover = PineSettingsPopover::open(1, &instance(source), rows, anchor());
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
        let mut popover =
            PineSettingsPopover::open(1, &instance("plot(close)"), vec![row()], anchor());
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
            let mut popover = PineSettingsPopover::open(1, &instance(&source), rows, anchor);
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
            let mut popover = PineSettingsPopover::open(1, &instance(source), Vec::new(), anchor());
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
                let mut popover =
                    PineSettingsPopover::open(1, &instance(&source), vec![row()], anchor);
                let ctx = Context::default();
                let mut tall = Rect::NOTHING;
                for _ in 0..4 {
                    tall = frame_in(&ctx, &mut popover, Vec::new()).1;
                }
                // The Style half of the page switcher.
                let at = pos2(tall.left() + tall.width() * 0.75, tall.top() + 66.0);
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
            let mut popover = PineSettingsPopover::open(1, &instance(&source), Vec::new(), anchor);
            let ctx = Context::default();
            let mut full = Rect::NOTHING;
            for _ in 0..4 {
                full = frame_in(&ctx, &mut popover, Vec::new()).1;
            }
            let at = pos2(full.left() + 34.0, full.bottom() - 30.0);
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
        let mut popover = PineSettingsPopover::open(1, &instance(&source), vec![row()], anchor);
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
            let mut popover =
                PineSettingsPopover::open(1, &instance(source), vec![row()], anchor());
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
        let inputs: String = (0..30)
            .map(|n| format!("i{n} = input.int({n}, \"Input {n}\")\n"))
            .collect();
        let source = format!("//@version=6\nindicator(\"Many inputs\")\n{inputs}plot(close)");
        for (name, top) in [("popover-long-top", 100.0), ("popover-long-middle", 450.0)] {
            let anchor = Rect::from_min_size(pos2(300.0, top), vec2(80.0, 20.0));
            let mut popover = PineSettingsPopover::open(1, &instance(&source), vec![row()], anchor);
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
            let mut popover =
                PineSettingsPopover::open(1, &instance(source), vec![row()], anchor());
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
        use eframe::egui::{Event, Id, Key, Modifiers};
        let source = "//@version=5\nindicator(\"X\")\nlen = input.int(14, \"Length\")\nplot(close)";
        let mut popover = PineSettingsPopover::open(1, &instance(source), Vec::new(), anchor());
        let input = popover.schema.inputs[0].id.clone();
        let edit = Id::unique(("input-int", &input)).with("edit");
        let ctx = Context::default();
        let mut frame = |events: Vec<Event>| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut outcome = Outcome::Open;
            let mut output = ctx.run_ui(raw, |ui| outcome = popover.show(ui.ctx()));
            output.textures_delta.clear();
            (outcome, popover.inputs.len())
        };
        let escape = || vec![key(Key::Escape, Modifiers::NONE)];

        type_into(&ctx, edit, Some("30"), |events| {
            frame(events);
        });
        assert_eq!(frame(escape()), (Outcome::Open, 0));
        assert_eq!(frame(Vec::new()), (Outcome::Open, 0), "nothing was set");
        assert_ne!(frame(escape()).0, Outcome::Open, "the next Esc closes it");
    }
}
