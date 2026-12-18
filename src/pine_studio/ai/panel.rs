//! The assistant's panel under the editor: the conversation, the change it proposes as a diff, and
//! the box to ask for the next one. A view only: it reads the [`Assistant`] and reports what was
//! pressed; `ai::host` acts on it.

use super::models::{self, ModelList};
use super::plan::Plan;
use super::prompt::{self, Mode, Turn};
use super::{Assistant, Entry, Notice, Proposal, ToolStep};
use crate::i18n::{tr, tr_c, tr_n};
use crate::pine_studio::editor::diff_view;
use crate::service::llm::ProviderKind;
use crate::ui::doji::claude_models;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::bar;
use crate::ui::kit::error_notice::{self, ErrorEvent, ErrorNotice};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::markdown_view;
use crate::ui::{kit, theme};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Id, Key, Layout, Margin, Modifiers, Rect, Sense, Ui,
    pos2, vec2,
};
use std::time::{Duration, Instant};

/// The loading indicator beside "Thinking…" and "Writing the script…".
const INDICATOR: f32 = 28.0;
const HEADER_HEIGHT: f32 = 38.0;
/// The composer (the box and its controls) and the line under it.
const BOTTOM_HEIGHT: f32 = 128.0;
/// The model menu's width. A text field inside a menu must not ask for more, or the menu grows to
/// fill the window.
const MENU_WIDTH: f32 = 300.0;
/// Space between the menu's edge and its fields and cards.
const MENU_INSET: f32 = 8.0;
/// Where a menu's text starts: the headings' and rows' own inset.
const MENU_TEXT_INSET: f32 = 14.0;
/// How long a Copy button says "Copied".
const COPIED_FOR: Duration = Duration::from_millis(1400);

/// Starting points for an empty conversation, for each mode.
fn examples(mode: Mode) -> [&'static str; 3] {
    match mode {
        Mode::Ask => [
            tr!("Explain what this script does"),
            tr!("What could go wrong with this logic?"),
            tr!("How would I add an alert to this?"),
        ],
        Mode::Plan => [
            tr!("Find what makes this script slow"),
            tr!("Plan how to add a stop loss"),
            tr!("Suggest how to simplify this script"),
        ],
        Mode::Edit => [
            tr!("Add an input for the length"),
            tr!("Plot a marker when the signal crosses"),
            tr!("Tidy up the names and add comments"),
        ],
    }
}

/// What the panel needs to know about the provider, worked out by the host.
pub struct Setup {
    pub provider: String,
    pub model: String,
    /// Why a request cannot be made yet ("Add your OpenAI API key"), if it cannot.
    pub problem: Option<String>,
    /// What a request sends, in a line: "Bollinger Squeeze · 42 lines · No problems".
    pub context: String,
    /// Each provider, and whether it can be used now (it has a key, or needs none).
    pub providers: Vec<(ProviderKind, bool)>,
    pub current: ProviderKind,
    /// Claude Code answers, not the provider.
    pub claude: bool,
    /// Claude Code can be chosen here.
    pub claude_offered: bool,
    /// Claude Code is still being looked for.
    pub checking: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PanelAction {
    Send,
    Stop,
    Accept,
    Discard,
    Clear,
    OpenSettings,
    Close,
    SetMode(Mode),
    /// Carry out the plan in the last reply: switch to Edit and ask for it.
    Implement,
    /// Carry out the plan the assistant submitted in Plan mode.
    ApprovePlan,
    /// Manual (false) or Auto (true): whether a clean change is applied without a review.
    SetAuto(bool),
    /// Change the plan: the box takes the keyboard, ready for what to change.
    RevisePlan,
    DiscardPlan,
    /// Open the review sheet over the proposed change.
    Review,
    /// The model menu opened: fetch the current provider's models.
    LoadModels,
    SetModel(String),
    SetProvider(ProviderKind),
    /// Answer through the user's Claude Code from now on.
    UseClaude,
    /// Ask the last message again.
    Retry,
    /// Put the last message back in the box to change it.
    EditLast,
    DismissNotice,
}

/// The toolbar's assistant button: lit while its panel is open.
pub fn panel_button<A, M>(panel_open: bool, on_click: A) -> bar::Button<A, M> {
    let tip = if panel_open {
        tr!("Hide the assistant")
    } else {
        tr!("Ask an AI assistant to change this script")
    };
    bar::Button::new("ai", tip)
        .icon(Icon::Sparkles)
        .active(panel_open)
        .on_click(on_click)
}

pub fn show(ui: &mut Ui, ai: &mut Assistant, setup: &Setup, script_name: &str) -> Vec<PanelAction> {
    let mut actions = Vec::new();
    if setup.checking {
        // The look at Claude Code runs on a thread that cannot wake the window: ask again soon.
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    ui.painter().rect_filled(full, 0.0, theme::background());
    let header = egui::Rect::from_min_size(full.min, vec2(full.width(), HEADER_HEIGHT));
    let bottom = BOTTOM_HEIGHT;
    let body = egui::Rect::from_min_max(
        header.left_bottom(),
        egui::pos2(full.right(), (full.bottom() - bottom).max(header.bottom())),
    );
    let input = egui::Rect::from_min_max(body.left_bottom(), full.right_bottom());

    header_bar(
        &mut ui.new_child(egui::UiBuilder::new().max_rect(header)),
        ai,
        setup,
        &mut actions,
    );
    ui.painter().hline(
        full.x_range(),
        header.bottom(),
        egui::Stroke::new(1.0, kit::hairline()),
    );

    let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(12.0, 0.0))));
    body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
    transcript(&mut body_ui, ai, setup, script_name, &mut actions);

    let mut input_ui =
        ui.new_child(egui::UiBuilder::new().max_rect(input.shrink2(vec2(12.0, 6.0))));
    composer(&mut input_ui, ai, setup, &mut actions);
    actions
}

fn header_bar(ui: &mut Ui, ai: &mut Assistant, setup: &Setup, actions: &mut Vec<PanelAction>) {
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(12.0);
        icons::inline(ui, Icon::Sparkles, 13.0, kit::ACCENT);
        ui.label(kit::text(
            tr!("Assistant"),
            kit::size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        ui.add_space(2.0);
        let chip = model_chip(ui, &format!("{} · {}", setup.provider, setup.model));
        if chip.clicked() {
            actions.push(PanelAction::LoadModels);
        }
        kit::menu_popup(&chip)
            .width(MENU_WIDTH)
            .show(|ui| model_menu(ui, ai, setup, actions));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.0);
            if icons::button(
                ui,
                Icon::Xmark,
                24.0,
                theme::text_secondary(),
                tr!("Hide the assistant"),
            )
            .clicked()
            {
                actions.push(PanelAction::Close);
            }
            if !ai.turns.is_empty()
                && !ai.is_running()
                && icons::button(
                    ui,
                    Icon::Trash,
                    24.0,
                    theme::text_secondary(),
                    tr!("Start over"),
                )
                .clicked()
            {
                actions.push(PanelAction::Clear);
            }
        });
    });
}

/// The provider and model, as a pill that opens the model menu.
fn model_chip(ui: &mut Ui, label: &str) -> egui::Response {
    let galley = kit::galley(
        ui,
        label,
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        theme::text_secondary(),
        240.0,
    );
    let size = vec2(galley.size().x + 30.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // Where the chip is, for the gallery to click it.
    ui.data_mut(|data| data.insert_temp(Id::unique("ai-model-chip"), rect));
    let response = response
        .on_hover_text(tr!("Choose the model"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        11.0,
        theme::ink(if response.hovered() { 16 } else { 9 }),
    );
    painter.galley(
        pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::text_secondary(),
    );
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.right() - 11.0, rect.center().y), vec2(9.0, 9.0)),
        Icon::ChevronDown,
        theme::text_tertiary(),
    );
    response
}

/// The menu behind the chip: which provider, and which of its models.
fn model_menu(ui: &mut Ui, ai: &mut Assistant, setup: &Setup, actions: &mut Vec<PanelAction>) {
    kit::menu_scope(ui, MENU_WIDTH);
    // However long a provider's error is, the menu is this wide and no wider.
    ui.set_max_width(MENU_WIDTH);
    let inner = MENU_WIDTH - 2.0 * MENU_INSET;
    kit::menu_heading(ui, tr!("Provider"));
    for (kind, ready) in &setup.providers {
        let mut row = kit::MenuRow::new(kind.title());
        row.current = !setup.claude && *kind == setup.current;
        row.reserve_icon = false;
        row.shortcut = (!ready).then_some(tr!("needs a key"));
        if kit::menu_row(ui, row).clicked() {
            actions.push(if *ready {
                PanelAction::SetProvider(*kind)
            } else {
                PanelAction::OpenSettings
            });
            ui.close();
        }
    }
    if setup.claude_offered {
        let mut row = kit::MenuRow::new(tr!("Claude Code"));
        row.current = setup.claude;
        row.reserve_icon = false;
        if kit::menu_row(ui, row).clicked() {
            actions.push(PanelAction::UseClaude);
            ui.close();
        }
    }
    kit::menu_separator(ui);
    kit::menu_heading(ui, tr!("Model"));
    if setup.claude {
        for (alias, name) in claude_models() {
            let mut row = kit::MenuRow::new(name);
            row.current = name == setup.model;
            row.reserve_icon = false;
            if kit::menu_row(ui, row).clicked() {
                actions.push(PanelAction::SetModel(alias.to_owned()));
                ui.close();
            }
        }
        return;
    }
    egui::Frame::new()
        .inner_margin(Margin::symmetric(MENU_INSET as i8, 4))
        .show(ui, |ui| {
            let field = kit::search_field(
                ui,
                Id::unique("ai-model-filter"),
                &mut ai.model_filter,
                tr!("Filter, or type a model name"),
                inner,
            );
            let typed = ai.model_filter.trim().to_owned();
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !typed.is_empty() {
                actions.push(PanelAction::SetModel(typed));
                ai.model_filter.clear();
                ui.close();
            }
        });
    let note = |ui: &mut Ui, text: &str, color: Color32| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(MENU_TEXT_INSET);
            ui.add(
                egui::Label::new(kit::text(text, kit::size::SUBHEADLINE, kit::REGULAR, color))
                    .wrap(),
            );
        });
        ui.add_space(4.0);
    };
    let typed = ai.model_filter.trim().to_owned();
    let mut listed = false;
    match ai.models.get(&setup.current).cloned().unwrap_or_default() {
        ModelList::Unloaded | ModelList::Loading => {
            ui.horizontal(|ui| {
                ui.add_space(MENU_TEXT_INSET);
                ui.add(LoadingIndicator::new().size(12.0));
                ui.add_space(6.0);
                ui.label(kit::text(
                    tr!("Loading models…"),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
            ui.add_space(6.0);
        }
        ModelList::Failed(report) => {
            ui.add_space(4.0);
            egui::Frame::new()
                .inner_margin(Margin::symmetric(MENU_INSET as i8, 0))
                .show(ui, |ui| {
                    ui.set_width(inner);
                    let notice = ErrorNotice::new("models", &report).retry(tr!("Try again"));
                    if error_notice::show(ui, &notice) == Some(ErrorEvent::Retry) {
                        actions.push(PanelAction::LoadModels);
                    }
                });
            ui.add_space(6.0);
        }
        ModelList::Ready(ids) => {
            listed = ids.contains(&typed);
            let shown = models::matching(&ids, &ai.model_filter);
            if shown.is_empty() {
                note(ui, tr!("No model matches."), theme::text_tertiary());
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    for id in shown {
                        let mut row = kit::MenuRow::new(id);
                        row.current = *id == setup.model;
                        row.reserve_icon = false;
                        if kit::menu_row(ui, row).clicked() {
                            actions.push(PanelAction::SetModel(id.clone()));
                            ui.close();
                        }
                    }
                });
        }
    }
    // A name the provider's list does not show: a new model, or a compatible server's own.
    if !typed.is_empty() && !listed {
        let label = tr!("Use \"{model}\"", model = typed);
        let mut row = kit::MenuRow::new(&label);
        row.reserve_icon = false;
        if kit::menu_row(ui, row).clicked() {
            actions.push(PanelAction::SetModel(typed));
            ai.model_filter.clear();
            ui.close();
        }
    }
}
fn transcript(
    ui: &mut Ui,
    ai: &mut Assistant,
    setup: &Setup,
    script_name: &str,
    actions: &mut Vec<PanelAction>,
) {
    let output = egui::ScrollArea::vertical()
        .id_salt("ai-transcript")
        .auto_shrink([false, false])
        // Follows a growing reply, but a card or hint on an empty panel stays at the top.
        .stick_to_bottom(!ai.turns.is_empty() || ai.is_running())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.add_space(8.0);
            if let Some(problem) = &setup.problem
                && setup_card(ui, problem, setup.claude)
            {
                actions.push(PanelAction::OpenSettings);
            }
            if ai.turns.is_empty() && !ai.is_running() && ai.proposal.is_none() {
                empty_state(ui, ai, script_name);
            }
            let count = ai.turns.len();
            let busy = ai.is_running();
            let can_implement = ai.can_implement();
            for (index, turn) in ai.turns.iter().enumerate() {
                match turn {
                    Turn::User(text) => {
                        // The last message can be changed and sent again once it has an answer.
                        let editable = !busy && index + 2 == count;
                        if user_message(ui, text, editable) {
                            actions.push(PanelAction::EditLast);
                        }
                    }
                    Turn::Assistant { text, mode } => {
                        let id = Id::unique(("ai-turn", index));
                        if index + 1 == count && !busy {
                            steps_view(ui, id, &ai.steps, false);
                        }
                        assistant_message(ui, id, text, *mode, true);
                        if index + 1 == count && !busy {
                            if reply_actions(ui, id, text) {
                                actions.push(PanelAction::Retry);
                            }
                            if can_implement && implement_button(ui) {
                                actions.push(PanelAction::Implement);
                            }
                        }
                    }
                }
            }
            if let Some(request) = ai.pending_request() {
                user_message(ui, request, false);
            }
            if ai.is_running() {
                steps_view(ui, Id::unique("ai-streaming"), &ai.steps, true);
                assistant_message(
                    ui,
                    Id::unique("ai-streaming"),
                    &ai.streaming,
                    ai.mode,
                    false,
                );
            }
            if let Some(plan) = &ai.plan {
                plan_card(ui, plan, actions);
            }
            if let Some(notice) = &ai.notice {
                notice_banner(ui, notice, !ai.input.trim().is_empty(), actions);
            }
            if let Some(proposal) = &ai.proposal {
                proposal_card(ui, proposal, actions);
            }
            ui.add_space(8.0);
            if std::mem::take(&mut ai.scroll_to_end) {
                ui.scroll_to_cursor(Some(Align::BOTTOM));
            }
        });
    // For the tests: whether the end of the conversation is what is on screen.
    let at_end =
        output.state.clamped_offset().y + output.inner_rect.height() >= output.content_size.y - 1.0;
    ui.data_mut(|data| data.insert_temp(Id::unique("ai-transcript-at-end"), at_end));
}
/// What to do before the first request, with the button under the text so it never crowds it.
fn setup_card(ui: &mut Ui, problem: &str, claude: bool) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(theme::with_alpha(kit::ACCENT, 0.08))
        .corner_radius(10.0)
        .stroke(egui::Stroke::new(1.0, theme::with_alpha(kit::ACCENT, 0.25)))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                icons::inline(ui, Icon::Key, 14.0, kit::ACCENT);
                ui.label(kit::text(
                    problem,
                    kit::size::SUBHEADLINE + 1.0,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
            });
            ui.add(
                egui::Label::new(kit::text(
                    if claude {
                        tr!("The script is sent to Anthropic through Claude Code.").to_owned()
                    } else {
                        tr!(
                            "{stored} The script is sent to the provider you pick.",
                            stored = crate::platform::key_stays_stored()
                        )
                    },
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
            ui.add_space(4.0);
            clicked = kit::sheet_button(ui, tr!("Open Settings"), true, true).clicked();
        });
    clicked
}

fn empty_state(ui: &mut Ui, ai: &mut Assistant, script_name: &str) {
    ui.add_space(6.0);
    let (line, examples) = match ai.mode {
        Mode::Ask => (
            tr!(
                "Ask about {script}. Nothing is edited in Ask mode.",
                script = script_name
            ),
            examples(Mode::Ask),
        ),
        Mode::Plan => (
            tr!(
                "Say what you want from {script}. The assistant looks at it and measures it, then gives you a plan to approve. Nothing is edited in Plan mode.",
                script = script_name
            ),
            examples(Mode::Plan),
        ),
        Mode::Edit => (
            tr!("Describe a change to {script}.", script = script_name),
            examples(Mode::Edit),
        ),
    };
    ui.add(
        egui::Label::new(kit::text(
            line,
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.spacing_mut().item_spacing.y = 6.0;
    for example in examples {
        if suggestion(ui, example) {
            ai.input = example.to_owned();
            ai.focus_input = true;
        }
    }
}

/// One suggested question, as a full-width row.
fn suggestion(ui: &mut Ui, text: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        8.0,
        theme::ink(if response.hovered() { 14 } else { 7 }),
        egui::Stroke::new(1.0, kit::hairline()),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(kit::size::BODY),
        theme::text_primary(),
    );
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(10.0, 10.0)),
        Icon::ChevronRight,
        theme::text_tertiary(),
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}
/// What the user sent, as a bubble on the right. Returns whether Edit was pressed.
fn user_message(ui: &mut Ui, text: &str, editable: bool) -> bool {
    let mut edit = false;
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        let widest = ui.available_width() * 0.9;
        egui::Frame::new()
            .fill(theme::selected_tint(false))
            .corner_radius(12.0)
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_max_width((widest - 24.0).max(40.0));
                ui.add(
                    egui::Label::new(kit::text(
                        text,
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_primary(),
                    ))
                    .selectable(true),
                );
            });
        if editable
            && icons::button(
                ui,
                Icon::Pencil,
                20.0,
                theme::text_tertiary(),
                tr!("Edit and send again"),
            )
            .clicked()
        {
            edit = true;
        }
    });
    edit
}

/// Copy and ask-again under the last reply. Returns whether ask-again was pressed.
fn reply_actions(ui: &mut Ui, id: Id, text: &str) -> bool {
    let copied_id = id.with("reply-copied");
    let copied: Option<Instant> = ui.data(|data| data.get_temp(copied_id));
    let just_copied = copied.is_some_and(|at| at.elapsed() < COPIED_FOR);
    let mut again = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let (icon, tip, color) = if just_copied {
            (Icon::Check, tr!("Copied"), kit::GREEN)
        } else {
            (Icon::CopyDoc, tr!("Copy reply"), theme::text_tertiary())
        };
        if icons::button(ui, icon, 22.0, color, tip).clicked() {
            ui.ctx().copy_text(text.to_owned());
            ui.data_mut(|data| data.insert_temp(copied_id, Instant::now()));
            ui.ctx().request_repaint_after(COPIED_FOR);
        }
        if icons::button(
            ui,
            Icon::Repeat,
            22.0,
            theme::text_tertiary(),
            tr!("Ask again"),
        )
        .clicked()
        {
            again = true;
        }
    });
    again
}
/// What the assistant did before it answered: the tools it called, each a line that opens to what
/// the model was told. `running` keeps a call that has not come back spinning.
fn steps_view(ui: &mut Ui, id: Id, steps: &[Entry], running: bool) {
    if steps.is_empty() {
        return;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (index, entry) in steps.iter().enumerate() {
            match entry {
                Entry::Said(text) => {
                    ui.add(
                        egui::Label::new(kit::text(
                            text.trim(),
                            kit::size::SUBHEADLINE,
                            kit::REGULAR,
                            theme::text_tertiary(),
                        ))
                        .selectable(true),
                    );
                }
                Entry::Tool(step) => tool_step(ui, id.with(("step", index)), step, running),
            }
        }
    });
}

fn tool_step(ui: &mut Ui, id: Id, step: &ToolStep, running: bool) {
    let open_id = id.with("open");
    let open: bool = ui.data(|data| data.get_temp(open_id)).unwrap_or(false);
    let pending = step.outcome.is_none();
    let line = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            match &step.outcome {
                None if running => {
                    ui.add(LoadingIndicator::new().size(12.0));
                }
                None => {
                    icons::inline(ui, Icon::Xmark, 12.0, theme::text_tertiary());
                }
                Some(outcome) if outcome.ok => {
                    icons::inline(ui, Icon::Check, 12.0, kit::GREEN);
                }
                Some(_) => {
                    icons::inline(ui, Icon::Xmark, 12.0, kit::RED);
                }
            }
            let text = match &step.outcome {
                Some(outcome) => outcome.summary.as_str(),
                None => step.label.as_str(),
            };
            ui.add(
                egui::Label::new(kit::text(
                    text,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .truncate()
                .sense(Sense::click()),
            )
        })
        .inner;
    if !pending
        && line
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        ui.data_mut(|data| data.insert_temp(open_id, !open));
    }
    if open && let Some(outcome) = &step.outcome {
        egui::Frame::new()
            .fill(theme::with_alpha(theme::text_primary(), 0.04))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(outcome.detail.trim_end())
                            .monospace()
                            .size(11.0)
                            .color(theme::text_secondary()),
                    )
                    .selectable(true),
                );
            });
    }
}

fn thinking(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.add(LoadingIndicator::new().size(INDICATOR));
        ui.label(kit::text(
            tr!("Thinking…"),
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    });
}

/// A reply. An Ask reply is shown whole, code blocks and all. An Edit reply's script is not shown
/// in the transcript (the proposal below it is where it is read), only a line saying it was written.
fn assistant_message(ui: &mut Ui, id: Id, text: &str, mode: Mode, done: bool) {
    if text.trim().is_empty() {
        thinking(ui);
        return;
    }
    if mode != Mode::Edit {
        markdown_view::show(ui, id, &markdown_view::parse(text));
        return;
    }
    let reply = prompt::split_reply(text);
    if reply.prose.is_empty() && reply.script.is_none() {
        thinking(ui);
        return;
    }
    if !reply.prose.is_empty() {
        markdown_view::show(ui, id, &markdown_view::parse(&reply.prose));
    }
    if let Some(script) = &reply.script {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if reply.complete || done {
                icons::inline(ui, Icon::Code, 12.0, theme::text_secondary());
                let lines = script.lines().count();
                ui.label(kit::text(
                    tr_n!(
                        lines,
                        "Wrote a script · {count} line",
                        "Wrote a script · {count} lines"
                    ),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            } else {
                ui.add(LoadingIndicator::new().size(INDICATOR));
                ui.label(kit::text(
                    tr_n!(
                        script.lines().count(),
                        "Writing the script… {count} line so far",
                        "Writing the script… {count} lines so far"
                    ),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            }
        });
    }
}

fn implement_button(ui: &mut Ui) -> bool {
    ui.add_space(2.0);
    kit::push_button(ui, Some(Icon::PlayFill), tr!("Implement this plan"), true)
        .on_hover_text(tr!("Switches to Edit mode and asks for these changes."))
        .clicked()
}

/// A message about the last request: an error (with Try again) or a note. Dismissable.
fn notice_banner(ui: &mut Ui, notice: &Notice, can_retry: bool, actions: &mut Vec<PanelAction>) {
    if notice.error {
        let report = notice.error_report();
        let mut card = ErrorNotice::new("panel", &report).dismissable();
        if can_retry {
            card = card.retry(tr!("Try again"));
        }
        match error_notice::show(ui, &card) {
            Some(ErrorEvent::Retry) => actions.push(PanelAction::Send),
            Some(ErrorEvent::Dismiss) => actions.push(PanelAction::DismissNotice),
            None => {}
        }
        return;
    }
    let tint = theme::text_secondary();
    egui::Frame::new()
        .fill(theme::with_alpha(tint, 0.1))
        .corner_radius(10.0)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                icons::inline(ui, Icon::InfoCircle, 13.0, tint);
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 30.0).max(40.0));
                    ui.add(
                        egui::Label::new(kit::text(
                            &notice.text,
                            kit::size::SUBHEADLINE + 0.5,
                            kit::REGULAR,
                            theme::text_primary(),
                        ))
                        .selectable(true),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if icons::button(
                        ui,
                        Icon::Xmark,
                        18.0,
                        theme::text_tertiary(),
                        tr!("Dismiss"),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::DismissNotice);
                    }
                });
            });
        });
}
/// What the user does with a plan: the plan itself is the reply above it.
fn plan_card(ui: &mut Ui, plan: &Plan, actions: &mut Vec<PanelAction>) {
    egui::Frame::new()
        .fill(theme::with_alpha(theme::text_primary(), 0.04))
        .stroke(egui::Stroke::new(1.0, kit::hairline()))
        .corner_radius(10.0)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(kit::text(
                    tr!("Plan ready"),
                    kit::size::BODY,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                let steps = plan.steps.len();
                ui.label(kit::text(
                    tr_n!(steps, "{count} step", "{count} steps"),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
            ui.add(
                egui::Label::new(kit::text(
                    tr!(
                        "Nothing has been changed. Approving switches to Edit and makes these changes as a proposal you review."
                    ),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                if kit::sheet_button(ui, tr!("Approve and implement"), true, true).clicked() {
                    actions.push(PanelAction::ApprovePlan);
                }
                if kit::sheet_button(ui, tr!("Revise"), false, true)
                    .on_hover_text(tr!("Tell the assistant what to change in the plan"))
                    .clicked()
                {
                    actions.push(PanelAction::RevisePlan);
                }
                if kit::sheet_button(ui, tr!("Discard"), false, true).clicked() {
                    actions.push(PanelAction::DiscardPlan);
                }
            });
        });
}

fn proposal_card(ui: &mut Ui, proposal: &Proposal, actions: &mut Vec<PanelAction>) {
    let hunks = proposal.changes.hunks();
    let added = proposal.changes.lines_added();
    let removed = proposal.changes.lines_removed();
    egui::Frame::new()
        .fill(theme::with_alpha(theme::text_primary(), 0.04))
        .stroke(egui::Stroke::new(1.0, kit::hairline()))
        .corner_radius(10.0)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(kit::text(
                    tr!("Proposed change"),
                    kit::size::BODY,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                let (text, color) = compile_summary(proposal);
                ui.label(kit::text(text, kit::size::SUBHEADLINE, kit::MEDIUM, color));
            });
            if let Some(note) = &proposal.note {
                ui.label(kit::text(
                    note,
                    kit::size::SUBHEADLINE,
                    kit::MEDIUM,
                    kit::ORANGE,
                ));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(kit::text(
                    tr_n!(hunks.len(), "{count} change", "{count} changes"),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
                ui.label(kit::text(
                    format!("+{added}"),
                    kit::size::SUBHEADLINE,
                    kit::MEDIUM,
                    kit::GREEN,
                ));
                ui.label(kit::text(
                    format!("−{removed}"),
                    kit::size::SUBHEADLINE,
                    kit::MEDIUM,
                    kit::RED,
                ));
            });
            // A glance at what changes; the sheet is where it is read.
            for hunk in hunks.iter().take(3) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let color = match hunk.kind {
                        crate::pine_studio::editor::diff::ChangeKind::Added => {
                            theme::editor_diff_added()
                        }
                        crate::pine_studio::editor::diff::ChangeKind::Deleted => {
                            theme::editor_diff_deleted()
                        }
                        crate::pine_studio::editor::diff::ChangeKind::Modified => {
                            theme::editor_diff_modified()
                        }
                    };
                    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.0, color);
                    ui.label(kit::text(
                        diff_view::title(hunk),
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            }
            if hunks.len() > 3 {
                ui.label(kit::text(
                    tr!("and {count} more", count = hunks.len() - 3),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_tertiary(),
                ));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                if kit::sheet_button(ui, tr!("Review changes"), true, true).clicked() {
                    actions.push(PanelAction::Review);
                }
                let label = if proposal.errors > 0 {
                    tr!("Apply anyway")
                } else {
                    tr!("Apply all")
                };
                if kit::sheet_button(ui, label, false, true)
                    .on_hover_text(tr!("Applies every change as one undo step"))
                    .clicked()
                {
                    actions.push(PanelAction::Accept);
                }
                if kit::sheet_button(ui, tr!("Discard"), false, true).clicked() {
                    actions.push(PanelAction::Discard);
                }
            });
        });
}

fn compile_summary(proposal: &Proposal) -> (String, Color32) {
    if proposal.errors > 0 {
        (
            tr_n!(
                proposal.errors,
                "{count} compile error",
                "{count} compile errors"
            ),
            kit::RED,
        )
    } else if proposal.warnings > 0 {
        (
            tr_n!(
                proposal.warnings,
                "Compiles · {count} warning",
                "Compiles · {count} warnings"
            ),
            Color32::from_rgb(255, 159, 10),
        )
    } else {
        (tr!("Compiles").to_owned(), kit::GREEN)
    }
}

fn composer(ui: &mut Ui, ai: &mut Assistant, setup: &Setup, actions: &mut Vec<PanelAction>) {
    let id = Id::unique("ai-input");
    let can_send = !ai.is_running() && setup.problem.is_none() && !ai.input.trim().is_empty();
    // Enter sends; Shift-Enter adds a line. Taken before the field sees it, and not while an
    // input method is composing text, where Enter confirms the composition instead.
    let composing = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_))));
    let enter = !composing
        && ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if enter && can_send {
        actions.push(PanelAction::Send);
    }
    let focused = ui.memory(|m| m.has_focus(id));
    egui::Frame::new()
        .fill(theme::with_alpha(theme::editor_background(), 0.7))
        .corner_radius(12.0)
        .stroke(egui::Stroke::new(
            1.0,
            if focused {
                theme::with_alpha(theme::text_secondary(), 0.7)
            } else {
                kit::primary(0.15)
            },
        ))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("ai-input-scroll")
                .max_height(44.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let response = ui.add_enabled(
                        !ai.is_running(),
                        egui::TextEdit::multiline(&mut ai.input)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(FontId::proportional(kit::size::BODY))
                            .text_color(theme::text_primary())
                            .hint_text(kit::text(
                                match ai.mode {
                                    Mode::Ask => tr!("Ask a question about the script"),
                                    Mode::Plan => tr!("What should be planned?"),
                                    Mode::Edit => tr!("Describe a change"),
                                },
                                kit::size::BODY,
                                kit::REGULAR,
                                theme::text_tertiary(),
                            ))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    if ai.focus_input {
                        ai.focus_input = false;
                        response.request_focus();
                    }
                });
            ui.add_space(6.0);
            // The send button first, at the right end; the mode switch and the chip take what is
            // left of the row and are cut there, so a longer translation never draws over it.
            let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 28.0));
            let mut right = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            {
                let ui = &mut right;
                    if ai.is_running() {
                        if kit::sheet_button(ui, tr_c!("stop button", "Stop"), false, true).clicked() {
                            actions.push(PanelAction::Stop);
                        }
                    } else if ui
                        .add_enabled_ui(can_send, |ui| {
                            // Gray, like Stop and Discard; the dimming says there is nothing to send.
                            kit::sheet_button(ui, tr!("Send"), false, true)
                                .on_hover_text("Enter")
                                .clicked()
                        })
                        .inner
                    {
                        actions.push(PanelAction::Send);
                    }
            }
            let mut left_rect = row;
            left_rect.max.x = (right.min_rect().left() - 8.0).max(row.min.x);
            let mut left = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            left.set_clip_rect(left_rect.intersect(ui.clip_rect()));
            {
                let ui = &mut left;
                // The mode cannot change while a request runs or a change waits for an answer.
                let locked = ai.is_running() || ai.proposal.is_some() || ai.plan.is_some();
                let mut mode = ai.mode;
                ui.add_enabled_ui(!locked, |ui| {
                    kit::segmented(
                        ui,
                        Id::unique("ai-mode"),
                        &[
                            (Mode::Ask, Mode::Ask.title()),
                            (Mode::Plan, Mode::Plan.title()),
                            (Mode::Edit, Mode::Edit.title()),
                        ],
                        &mut mode,
                    );
                })
                .response
                .on_disabled_hover_text(if ai.plan.is_some() {
                    tr!("Approve, revise or discard the plan first.")
                } else {
                    tr!("Answer or discard the proposed change first.")
                });
                if mode != ai.mode {
                    actions.push(PanelAction::SetMode(mode));
                }
                // Only Edit proposes changes, so only Edit has something to apply by itself. One chip
                // that names the current choice and flips it: a two-part switch beside the mode
                // switch and Send does not fit the narrow panel.
                if ai.mode == Mode::Edit {
                    let auto = ai.prefs.auto_apply;
                    let chip = ui
                        .add_enabled_ui(!ai.is_running(), |ui| {
                            kit::value_chip(ui, if auto { tr!("Auto") } else { tr!("Manual") }, auto)
                        })
                        .inner
                        .on_hover_text(if auto {
                            tr!(
                                "Auto: a change that compiles is applied when the assistant finishes, as one undo step. Click to review each change yourself."
                            )
                        } else {
                            tr!(
                                "Manual: you review and apply each change. Click to apply changes that compile automatically."
                            )
                        })
                        .on_disabled_hover_text(tr!("Wait for the assistant to finish."));
                    if chip.clicked() {
                        actions.push(PanelAction::SetAuto(!auto));
                    }
                }
            }
            ui.allocate_rect(row, Sense::hover());
        });
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(kit::text(
            // What leaves this Mac comes first: a narrow panel cuts the end of the line.
            match ai.mode {
                Mode::Ask => tr!(
                    "Sent to {provider}  ·  Ask never edits  ·  {context}",
                    provider = setup.provider,
                    context = setup.context
                ),
                Mode::Plan => tr!(
                    "Sent to {provider}  ·  Plan never edits  ·  {context}",
                    provider = setup.provider,
                    context = setup.context
                ),
                Mode::Edit if ai.prefs.auto_apply => tr!(
                    "Sent to {provider}  ·  Auto-applies clean changes  ·  {context}",
                    provider = setup.provider,
                    context = setup.context
                ),
                Mode::Edit => tr!(
                    "Sent to {provider}  ·  {context}",
                    provider = setup.provider,
                    context = setup.context
                ),
            },
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_tertiary(),
        ))
        .truncate(),
    );
}
