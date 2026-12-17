//! The chat: what was asked, what Doji said and called, and the question waiting for an answer.

use super::{Output, State};
use crate::host::doji::{DojiHost, Item, Notice, Problem, StepState, ToolStep};
use crate::i18n::tr;
use crate::mcp::confirm::PendingView;
use crate::model::doji::Source;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::markdown_view;
use crate::ui::mcp::confirmation::{self, Answer};
use crate::ui::{kit, theme};
use degenview_doji::chat::Mode;
use eframe::egui::{self, Align, Id, Layout, Margin, Rect, Sense, Ui, pos2, vec2};

/// A tool's name as a line: `degenview_list_charts` is "List charts".
pub(super) fn tool_label(name: &str) -> String {
    let bare = name.strip_prefix("degenview_").unwrap_or(name);
    let mut text = bare.replace('_', " ");
    if let Some(first) = text.get(..1) {
        text = first.to_uppercase() + &text[1..];
    }
    text
}

/// What to say of a problem that stops a request.
pub(super) fn problem_text(problem: &Problem) -> String {
    match problem {
        Problem::Key(kind) => tr!(
            "Add your {provider} API key in Settings ▸ AI.",
            provider = kind.title()
        ),
        Problem::Server => tr!("Enter your server's address in Settings ▸ AI.").to_owned(),
        Problem::Model => tr!("Choose a model in Settings ▸ AI.").to_owned(),
        Problem::ClaudeChecking => tr!("Looking for Claude Code…").to_owned(),
        Problem::ClaudeUnavailable => tr!("Claude Code cannot be used from this build.").to_owned(),
        Problem::ClaudeMissing => tr!("Claude Code was not found on this computer.").to_owned(),
        Problem::ClaudeOld => tr!("Update Claude Code to use it with Doji.").to_owned(),
        Problem::ClaudeSignedOut => {
            tr!("Sign in to Claude Code: run `claude auth login`.").to_owned()
        }
        Problem::Other(text) => text.clone(),
    }
}

fn examples(mode: Mode) -> [&'static str; 3] {
    match mode {
        Mode::Ask => [
            tr!("What is on my charts right now?"),
            tr!("Compare the trend on all my open charts"),
            tr!("Explain the Pine script on this chart"),
        ],
        Mode::Act => [
            tr!("Draw support and resistance on the focused chart"),
            tr!("Write a Pine indicator that marks RSI divergences and add it to this chart"),
            tr!("Alert me when this market closes above its 50-bar average"),
        ],
    }
}

pub(super) fn show(
    ui: &mut Ui,
    host: &mut DojiHost,
    state: &mut State,
    pending: &[PendingView],
    output: &mut Output,
) {
    let scroll_to_end = std::mem::take(&mut state.scroll_to_end);
    let running = host.is_running();
    let stick = !host.view().items.is_empty() || running;
    let mut draft_example = None;
    egui::ScrollArea::vertical()
        .id_salt("doji-transcript")
        .auto_shrink([false, false])
        .stick_to_bottom(stick)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.add_space(8.0);
            if let Some(problem) = host.problem()
                && setup_card(ui, &problem_text(&problem), problem.is_in_settings())
            {
                output.open_settings = true;
            }
            if !host.disclosed() && disclosure_card(ui, host.source()) {
                host.set_disclosed();
            }
            let view = host.view();
            if view.items.is_empty() && !running {
                draft_example = empty_state(ui, host.mode());
            }
            for (index, item) in view.items.iter().enumerate() {
                match item {
                    Item::User(text) => user_message(ui, text),
                    Item::Assistant(text) => {
                        markdown_view::show(
                            ui,
                            Id::unique(("doji-reply", index)),
                            &markdown_view::parse(text),
                        );
                    }
                    Item::Tool(step) => tool_step(ui, Id::unique(("doji-step", index)), step),
                    Item::Notice(notice) => notice_line(ui, notice),
                }
            }
            if running {
                if view.streaming.trim().is_empty() {
                    thinking(ui, host.is_stopping());
                } else {
                    markdown_view::show(
                        ui,
                        Id::unique("doji-streaming"),
                        &markdown_view::parse(&view.streaming),
                    );
                }
            }
            for question in pending.iter().filter(|view| view.in_app) {
                if let Some(answer) = approval_card(ui, question) {
                    output.answer = Some(answer);
                }
            }
            ui.add_space(8.0);
            if scroll_to_end {
                ui.scroll_to_cursor(Some(Align::BOTTOM));
            }
        });
    if let Some(text) = draft_example {
        *host.draft() = text.to_owned();
        state.focus_box = true;
    }
}

fn thinking(ui: &mut Ui, stopping: bool) {
    ui.horizontal(|ui| {
        ui.add(LoadingIndicator::new().size(24.0));
        ui.label(kit::text(
            if stopping {
                tr!("Stopping…")
            } else {
                tr!("Thinking…")
            },
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    });
}

/// What the user sent, a bubble on the right.
fn user_message(ui: &mut Ui, text: &str) {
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
    });
}

/// A tool Doji called: a line that opens to the arguments it was called with.
fn tool_step(ui: &mut Ui, id: Id, step: &ToolStep) {
    let open_id = id.with("open");
    let open: bool = ui.data(|data| data.get_temp(open_id)).unwrap_or(false);
    let line = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            match &step.state {
                StepState::Running => {
                    ui.add(LoadingIndicator::new().size(12.0));
                }
                StepState::Done { ok: true, .. } => {
                    icons::inline(ui, Icon::Check, 12.0, kit::GREEN);
                }
                StepState::Done { ok: false, .. } => {
                    icons::inline(ui, Icon::Xmark, 12.0, kit::RED);
                }
            }
            let mut text = tool_label(&step.name);
            if let StepState::Done {
                summary, images, ..
            } = &step.state
            {
                if *images > 0 {
                    text.push_str(" · ");
                    text.push_str(&tr_images(*images));
                }
                if !summary.is_empty() {
                    text.push_str(" · ");
                    text.push_str(summary);
                }
            }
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
    if line
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        ui.data_mut(|data| data.insert_temp(open_id, !open));
    }
    if open {
        egui::Frame::new()
            .fill(theme::with_alpha(theme::text_primary(), 0.04))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&step.input)
                            .monospace()
                            .size(11.0)
                            .color(theme::text_secondary()),
                    )
                    .selectable(true),
                );
            });
    }
}

fn tr_images(count: usize) -> String {
    crate::i18n::tr_n!(count, "{count} picture", "{count} pictures")
}

/// A line about how the request ended.
fn notice_line(ui: &mut Ui, notice: &Notice) {
    let (icon, tint, text) = match notice {
        Notice::Stopped => (
            Icon::InfoCircle,
            theme::text_secondary(),
            tr!("Stopped.").to_owned(),
        ),
        Notice::StepLimit => (
            Icon::InfoCircle,
            theme::text_secondary(),
            tr!("Doji took 40 steps and paused. Send a message to let it go on.").to_owned(),
        ),
        Notice::Repeating => (
            Icon::InfoCircle,
            kit::ORANGE,
            tr!("Doji kept repeating the same call and was stopped.").to_owned(),
        ),
        Notice::Truncated => (
            Icon::InfoCircle,
            kit::ORANGE,
            tr!("The answer was cut off at the model's limit.").to_owned(),
        ),
        Notice::Failed(message) | Notice::Setup(message) => {
            (Icon::XmarkCircleFill, kit::RED, message.clone())
        }
    };
    egui::Frame::new()
        .fill(theme::with_alpha(tint, 0.1))
        .corner_radius(10.0)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                icons::inline(ui, icon, 13.0, tint);
                ui.add(
                    egui::Label::new(kit::text(
                        text,
                        kit::size::SUBHEADLINE + 0.5,
                        kit::REGULAR,
                        theme::text_primary(),
                    ))
                    .selectable(true),
                );
            });
        });
}

/// What a question sends, and to whom, before the first one is asked.
fn disclosure_card(ui: &mut Ui, source: Source) -> bool {
    let mut understood = false;
    egui::Frame::new()
        .fill(theme::with_alpha(theme::text_secondary(), 0.08))
        .corner_radius(10.0)
        .stroke(egui::Stroke::new(1.0, kit::hairline()))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add(
                egui::Label::new(kit::text(
                    tr!("Before you ask"),
                    kit::size::SUBHEADLINE + 1.0,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ))
                .wrap(),
            );
            let words = match source {
                Source::Api => tr!(
                    "Your messages, and what Doji reads to answer them (prices, drawings, scripts and chart pictures), are sent to the AI provider you chose in Settings ▸ AI. {stored}",
                    stored = crate::platform::key_stays_stored()
                ),
                Source::ClaudeCode => tr!(
                    "Your messages, and what Doji reads to answer them (prices, drawings, scripts and chart pictures), are sent to Anthropic by the Claude Code on this computer, under your own Claude sign-in, which Doji never sees or keeps. Anthropic decides what a subscription may be used for: if in doubt, use an API key instead."
                )
                .to_owned(),
            };
            ui.add(
                egui::Label::new(kit::text(
                    words,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
            understood = kit::sheet_button(ui, tr!("Got it"), true, true).clicked();
        });
    understood
}

/// What to do before the first request.
fn setup_card(ui: &mut Ui, problem: &str, settings: bool) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(theme::with_alpha(theme::text_secondary(), 0.08))
        .corner_radius(10.0)
        .stroke(egui::Stroke::new(1.0, kit::hairline()))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                icons::inline(ui, Icon::Key, 14.0, theme::text_secondary());
                ui.add(
                    egui::Label::new(kit::text(
                        problem,
                        kit::size::SUBHEADLINE + 1.0,
                        kit::SEMIBOLD,
                        theme::text_primary(),
                    ))
                    .wrap(),
                );
            });
            if settings {
                clicked = kit::sheet_button(ui, tr!("Open Settings"), true, true).clicked();
            }
        });
    clicked
}

/// The empty chat: what Doji is for, and three things to try. Returns the one picked.
fn empty_state(ui: &mut Ui, mode: Mode) -> Option<&'static str> {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        icons::inline(ui, Icon::Doji, 26.0, theme::text_tertiary());
    });
    ui.add(
        egui::Label::new(kit::text(
            match mode {
                Mode::Ask => tr!("Ask about any chart you have open. Nothing is changed in Ask mode."),
                Mode::Act => tr!(
                    "Ask for analysis, drawings and Pine scripts. Deleting anything or placing an order asks you first."
                ),
            },
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.spacing_mut().item_spacing.y = 6.0;
    let mut picked = None;
    for example in examples(mode) {
        if suggestion(ui, example) {
            picked = Some(example);
        }
    }
    picked
}

fn suggestion(ui: &mut Ui, text: &str) -> bool {
    let galley = kit::galley_rows(
        ui,
        text,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_primary(),
        (ui.available_width() - 40.0).max(60.0),
        4,
    );
    let height = (galley.size().y + 16.0).max(34.0);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        8.0,
        theme::ink(if response.hovered() { 14 } else { 7 }),
        egui::Stroke::new(1.0, kit::hairline()),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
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

/// A question Doji's tools raised, answered where it was asked.
fn approval_card(ui: &mut Ui, view: &PendingView) -> Option<Answer> {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
    let mut answer = None;
    egui::Frame::new()
        .fill(theme::with_alpha(kit::ORANGE, 0.08))
        .corner_radius(10.0)
        .stroke(egui::Stroke::new(1.0, theme::with_alpha(kit::ORANGE, 0.35)))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                icons::inline(ui, Icon::LockFill, 13.0, kit::ORANGE);
                ui.add(
                    egui::Label::new(kit::text(
                        confirmation::title(view),
                        kit::size::BODY,
                        kit::SEMIBOLD,
                        theme::text_primary(),
                    ))
                    .wrap(),
                );
            });
            ui.add(
                egui::Label::new(kit::text(
                    confirmation::message(view, 1),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // Deny first: a stray Return answers nothing, and the safe button is the first one.
                if kit::sheet_button(ui, tr!("Deny"), false, true).clicked() {
                    answer = Some(Answer::Deny(view.id));
                }
                if kit::sheet_button(ui, tr!("Allow Once"), true, true).clicked() {
                    answer = Some(Answer::Allow(view.id));
                }
            });
        });
    answer
}
