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
use eframe::egui::{self, Align, CornerRadius, Id, Layout, Margin, Rect, Sense, Ui, pos2, vec2};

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
pub(crate) fn problem_text(problem: &Problem) -> String {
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
        Problem::ClaudeOld => tr!("Update Claude Code to use it here.").to_owned(),
        Problem::ClaudeSignedOut => {
            tr!("Sign in to Claude Code: run `claude auth login`.").to_owned()
        }
        Problem::ClaudeOtherRoute => {
            tr!("Claude Code is not set to use your Claude subscription.").to_owned()
        }
        Problem::Other(text) => text.clone(),
    }
}

/// Something to try on a fresh chat: a picture, the question it puts in the box, and whether that
/// question is about a file, which is then asked for at once.
#[derive(Clone, Copy)]
struct Example {
    icon: Icon,
    text: &'static str,
    wants_file: bool,
}

fn examples(mode: Mode) -> Vec<Example> {
    let ask = |icon, text| Example {
        icon,
        text,
        wants_file: false,
    };
    match mode {
        Mode::Ask => vec![
            ask(Icon::BarChart, tr!("What is on my charts right now?")),
            ask(
                Icon::Compare,
                tr!("Compare the trend on all my open charts"),
            ),
            ask(
                Icon::AngleBrackets,
                tr!("Explain the Pine script on this chart"),
            ),
        ],
        Mode::Act => vec![
            ask(
                Icon::Ruler,
                tr!("Draw support and resistance on the focused chart"),
            ),
            ask(
                Icon::AngleBrackets,
                tr!("Write a Pine indicator that marks RSI divergences and add it to this chart"),
            ),
            ask(
                Icon::ChartUptrend,
                tr!("Turn my trading strategy into a backtest"),
            ),
            ask(
                Icon::Bell,
                tr!("Alert me when this market closes above its 50-bar average"),
            ),
            Example {
                icon: Icon::DocText,
                text: tr!("Draw the trades from my CSV file on this chart"),
                wants_file: true,
            },
        ],
    }
}

/// What Doji needs before it can answer (a key, a sign-in, the disclosure) and what its tools ask,
/// pinned over the box under whatever the window shows. Not drawn in the chat: a long chat scrolls
/// to its end, and the list of earlier chats replaces it, either of which would put a question out
/// of sight while it waits for an answer.
pub(super) fn pinned(
    ui: &mut Ui,
    host: &mut DojiHost,
    pending: &[PendingView],
    output: &mut Output,
) {
    let needed =
        host.problem().is_some() || !host.disclosed() || pending.iter().any(|view| view.in_app);
    if !needed {
        return;
    }
    // The cards stay inside the chat: in a low window they scroll rather than cover it.
    let room = ui.available_height();
    egui::Panel::bottom(Id::unique("doji-pinned"))
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .resizable(false)
        .show(ui, |ui| {
            kit::scroll::keep_bars_visible(ui);
            egui::ScrollArea::vertical()
                .id_salt("doji-pinned-scroll")
                .max_height(room)
                .min_scrolled_height(room)
                // The buttons are at the foot of a card.
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if let Some(problem) = host.problem()
                        && setup_card(ui, &problem_text(&problem), problem.is_in_settings())
                    {
                        output.open_settings = true;
                    }
                    if !host.disclosed() && disclosure_card(ui, host.source()) {
                        host.set_disclosed();
                    }
                    for question in pending.iter().filter(|view| view.in_app) {
                        if let Some(answer) = approval_card(ui, question) {
                            output.answer = Some(answer);
                        }
                    }
                    ui.add_space(4.0);
                });
        });
}

/// Further below the last message than any chat could leave the view.
const PAST_END: f32 = 10_000.0;

pub(super) fn show(ui: &mut Ui, host: &mut DojiHost, state: &mut State) {
    let scroll_to_end = std::mem::take(&mut state.scroll_to_end);
    let running = host.is_running();
    let stick = !host.view().items.is_empty() || running;
    let mut draft_example = None;
    {
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            // The bar takes room of its own: a floating one lies over the bubbles.
            ui.scope(|ui| {
                kit::scroll::keep_bars_visible(ui);
                let scrolled = egui::ScrollArea::vertical()
                    .id_salt("doji-transcript")
                    .auto_shrink([false, false])
                    // Only the room the pinned cards leave, however little, or it lies over them.
                    .min_scrolled_height(0.0)
                    .stick_to_bottom(stick)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 10.0;
                        ui.add_space(8.0);
                        let view = host.view();
                        if view.items.is_empty() && !running {
                            draft_example = empty_state(ui, host.mode());
                        }
                        let mut index = 0;
                        while index < view.items.len() {
                            match &view.items[index] {
                                Item::User(text) => user_message(ui, text),
                                Item::Attached(files) => attached_files(ui, files),
                                Item::Assistant(text) => {
                                    assistant_message(ui, Id::unique(("doji-reply", index)), text);
                                }
                                Item::Tool(_) => {
                                    // Consecutive tool calls are one section, shut until it is opened.
                                    let end = view.items[index..]
                                        .iter()
                                        .position(|item| !matches!(item, Item::Tool(_)))
                                        .map_or(view.items.len(), |gap| index + gap);
                                    let steps: Vec<&ToolStep> = view.items[index..end]
                                        .iter()
                                        .filter_map(|item| match item {
                                            Item::Tool(step) => Some(step),
                                            _ => None,
                                        })
                                        .collect();
                                    tool_group(ui, Id::unique(("doji-tools", index)), &steps);
                                    index = end;
                                    continue;
                                }
                                Item::Notice(notice) => notice_line(ui, notice),
                            }
                            index += 1;
                        }
                        if running {
                            if view.streaming.trim().is_empty() {
                                thinking(ui, host.is_stopping());
                            } else {
                                assistant_message(
                                    ui,
                                    Id::unique("doji-streaming"),
                                    &view.streaming,
                                );
                            }
                        }
                        ui.add_space(8.0);
                        if scroll_to_end {
                            // Past the end, so the area stops exactly at it: a target a few
                            // points short leaves it unstuck, and the chat stops following.
                            // At once, for the same reason.
                            let below = ui.cursor().min + vec2(0.0, PAST_END);
                            ui.scroll_to_rect_animation(
                                Rect::from_min_size(below, egui::Vec2::ZERO),
                                Some(Align::BOTTOM),
                                egui::style::ScrollAnimation::none(),
                            );
                        }
                    });
                // Scrolled up into the chat: a button to go back down to the latest.
                let at_end = scrolled.state.clamped_offset().y + scrolled.inner_rect.height()
                    >= scrolled.content_size.y - 8.0;
                if stick && !at_end && scrolled.content_size.y > scrolled.inner_rect.height() {
                    let centre = pos2(
                        scrolled.inner_rect.center().x,
                        scrolled.inner_rect.bottom() - 20.0,
                    );
                    let spot = Rect::from_center_size(centre, vec2(30.0, 30.0));
                    let response = ui
                        .interact(spot, scrolled.id.with("latest"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr!("Latest message"));
                    let painter = ui.painter();
                    painter.circle(
                        centre,
                        15.0,
                        if response.hovered() {
                            theme::chrome()
                        } else {
                            theme::background()
                        },
                        egui::Stroke::new(1.0, theme::border()),
                    );
                    icons::paint(
                        painter,
                        Rect::from_center_size(centre, vec2(12.0, 12.0)),
                        Icon::ChevronDown,
                        theme::text_primary(),
                    );
                    if response.clicked() {
                        state.scroll_to_end = true;
                    }
                }
            });
        });
    }
    if let Some(example) = draft_example {
        *host.draft() = example.text.to_owned();
        state.focus_box = true;
        if example.wants_file {
            super::composer::choose_file(host);
        }
    }
}

/// Doji is working: three dots that rise and fall in turn in a bubble on its side, as a chat app
/// shows that the other end is typing. While a stop is under way the bubble says so instead.
fn thinking(ui: &mut Ui, stopping: bool) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        egui::Frame::new()
            .fill(theme::ink(7))
            .stroke(egui::Stroke::new(1.0, kit::hairline()))
            .corner_radius(CornerRadius {
                nw: 14,
                ne: 14,
                sw: 4,
                se: 14,
            })
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                if stopping {
                    ui.add(
                        egui::Label::new(kit::text(
                            tr!("Stopping…"),
                            kit::size::BODY,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ))
                        .selectable(false),
                    );
                    return;
                }
                typing_dots(ui);
            });
    });
}

/// How far a dot rises at `time` seconds, 0 to 1: each dot of three is a third of a beat behind
/// the one before, and rests for the rest of the beat.
pub(super) fn dot_lift(time: f64, dot: usize) -> f32 {
    const BEAT: f64 = 1.2;
    let phase = (time / BEAT - dot as f64 * 0.16).rem_euclid(1.0);
    if phase < 0.5 {
        ((phase * 2.0) * std::f64::consts::PI).sin() as f32
    } else {
        0.0
    }
}

fn typing_dots(ui: &mut Ui) {
    const RADIUS: f32 = 3.2;
    const GAP: f32 = 9.0;
    const RISE: f32 = 4.0;
    let (rect, _) =
        ui.allocate_exact_size(vec2(RADIUS * 2.0 + 2.0 * GAP + 2.0, 16.0), Sense::hover());
    let time = ui.input(|input| input.time);
    for dot in 0..3 {
        let lift = dot_lift(time, dot);
        let centre = pos2(
            rect.left() + RADIUS + dot as f32 * GAP,
            rect.center().y + RISE / 2.0 - lift * RISE,
        );
        let tint = theme::with_alpha(theme::text_secondary(), 0.45 + 0.45 * lift);
        ui.painter().circle_filled(centre, RADIUS, tint);
    }
    ui.ctx().request_repaint();
}

/// How much of the window's width a bubble may take, so the other side stays visible.
const BUBBLE_SHARE: f32 = 0.88;

/// What the user sent: a bubble on the right, its corner by the sender squared off.
fn user_message(ui: &mut Ui, text: &str) {
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        let widest = ui.available_width() * BUBBLE_SHARE;
        egui::Frame::new()
            .fill(theme::selected_tint(false))
            .corner_radius(CornerRadius {
                nw: 14,
                ne: 14,
                sw: 14,
                se: 4,
            })
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_max_width((widest - 24.0).max(40.0));
                // Lines start at the left of the bubble, whichever side the bubble is on.
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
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
    });
}

/// "12 KB": a file's size, at least one.
pub(super) fn size_label(bytes: usize) -> String {
    tr!("{size} KB", size = bytes.div_ceil(1024).max(1))
}

/// The files that came with a message, one small pill each, on the user's side above it.
fn attached_files(ui: &mut Ui, files: &[(String, usize)]) {
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (name, bytes) in files {
            egui::Frame::new()
                .fill(theme::ink(7))
                .stroke(egui::Stroke::new(1.0, kit::hairline()))
                .corner_radius(8.0)
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width() * BUBBLE_SHARE);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        icons::inline(ui, Icon::DocText, 13.0, theme::text_secondary());
                        ui.add(
                            egui::Label::new(kit::text(
                                format!("{name} \u{00B7} {}", size_label(*bytes)),
                                kit::size::SUBHEADLINE,
                                kit::REGULAR,
                                theme::text_secondary(),
                            ))
                            .truncate()
                            .selectable(false),
                        );
                    });
                });
        }
    });
}

/// What Doji said: a bubble on the left.
fn assistant_message(ui: &mut Ui, id: Id, text: &str) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        let widest = ui.available_width() * BUBBLE_SHARE;
        egui::Frame::new()
            .fill(theme::ink(7))
            .stroke(egui::Stroke::new(1.0, kit::hairline()))
            .corner_radius(CornerRadius {
                nw: 14,
                ne: 14,
                sw: 4,
                se: 14,
            })
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_max_width((widest - 24.0).max(40.0));
                markdown_view::show(ui, id, &markdown_view::parse(text));
            });
    });
}

/// The tools Doji called in a row: one line that says what it did, shut until it is clicked. Open,
/// each call is a line of its own that opens to what it was asked and what it answered.
fn tool_group(ui: &mut Ui, id: Id, steps: &[&ToolStep]) {
    let open_id = id.with("open");
    let open: bool = ui.data(|data| data.get_temp(open_id)).unwrap_or(false);
    let running = steps.iter().find(|step| step.state == StepState::Running);
    let failed = steps
        .iter()
        .any(|step| matches!(step.state, StepState::Done { ok: false, .. }));
    let title = match running {
        Some(step) => format!("{}…", tool_label(&step.name)),
        None => crate::i18n::tr_n!(steps.len(), "Used {count} tool", "Used {count} tools"),
    };
    let line = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if running.is_some() {
                ui.add(LoadingIndicator::new().size(12.0));
            } else if failed {
                icons::inline(ui, Icon::Xmark, 12.0, kit::RED);
            } else {
                icons::inline(ui, Icon::Check, 12.0, kit::GREEN);
            }
            let label = ui.add(
                egui::Label::new(kit::text(
                    title,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .selectable(false)
                .sense(Sense::click()),
            );
            icons::inline(
                ui,
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                10.0,
                theme::text_tertiary(),
            );
            label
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
            .corner_radius(10.0)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;
                for (position, step) in steps.iter().enumerate() {
                    tool_step(ui, id.with(position), step);
                }
            });
    }
}

/// One call: its name and whether it worked; opened, what it was asked and what it answered.
fn tool_step(ui: &mut Ui, id: Id, step: &ToolStep) {
    let open_id = id.with("open");
    let open: bool = ui.data(|data| data.get_temp(open_id)).unwrap_or(false);
    let line = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            match &step.state {
                StepState::Running => {
                    ui.add(LoadingIndicator::new().size(11.0));
                }
                StepState::Done { ok: true, .. } => {
                    icons::inline(ui, Icon::Check, 11.0, kit::GREEN);
                }
                StepState::Done { ok: false, .. } => {
                    icons::inline(ui, Icon::Xmark, 11.0, kit::RED);
                }
            }
            let mut text = tool_label(&step.name);
            if let StepState::Done { images, .. } = &step.state
                && *images > 0
            {
                text.push_str(" · ");
                text.push_str(&tr_images(*images));
            }
            ui.add(
                egui::Label::new(kit::text(
                    text,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_primary(),
                ))
                .truncate()
                .selectable(false)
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
    if !open {
        return;
    }
    if !step.input.trim().is_empty() && step.input.trim() != "{}" {
        code_block(ui, id.with("input"), tr!("Asked"), &step.input);
    }
    if let StepState::Done { output, .. } = &step.state
        && !output.is_empty()
    {
        code_block(ui, id.with("output"), tr!("Answered"), output);
    }
}

/// A small titled block of monospace text, JSON laid out when it is JSON.
fn code_block(ui: &mut Ui, id: Id, title: &str, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            title,
            kit::size::CAPTION,
            kit::SEMIBOLD,
            theme::text_tertiary(),
        ))
        .selectable(false),
    );
    egui::Frame::new()
        .fill(theme::with_alpha(theme::text_primary(), 0.05))
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::both()
                .id_salt(id)
                .max_height(160.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(pretty(text))
                                .monospace()
                                .size(11.0)
                                .color(theme::text_secondary()),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(true),
                    );
                });
        });
}

/// JSON text indented for reading; anything else as it is. A tool's answer cut at the end for
/// length is not valid JSON, and stays as it is.
fn pretty(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| text.to_owned())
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
        Notice::Declined => (
            Icon::XmarkCircleFill,
            kit::RED,
            tr!("The request was declined").to_owned(),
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
                    // Beside the icon, where a label does not wrap unless told to.
                    .wrap()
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

/// The empty chat: Doji's mark, a greeting, what it is for, and three things to try. Returns the
/// one picked.
fn empty_state(ui: &mut Ui, mode: Mode) -> Option<Example> {
    ui.add_space(14.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        icons::inline(ui, Icon::Doji, 40.0, theme::text_primary());
        ui.add(
            egui::Label::new(kit::text(
                tr!("Hi, I'm Doji"),
                kit::size::TITLE2,
                kit::SEMIBOLD,
                theme::text_primary(),
            ))
            .selectable(false),
        );
        ui.add(
            egui::Label::new(kit::text(
                match mode {
                    Mode::Ask => {
                        tr!("Ask about any chart you have open. Nothing is changed in Ask mode.")
                    }
                    Mode::Act => tr!(
                        "Ask for analysis, drawings and Pine scripts. Deleting anything asks you first."
                    ),
                },
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
    });
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 6.0;
    let mut picked = None;
    for example in examples(mode) {
        if suggestion(ui, example.icon, example.text) {
            picked = Some(example);
        }
    }
    picked
}

fn suggestion(ui: &mut Ui, icon: Icon, text: &str) -> bool {
    let galley = kit::galley_rows(
        ui,
        text,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_primary(),
        (ui.available_width() - 72.0).max(60.0),
        6,
    );
    let height = (galley.size().y + 18.0).max(40.0);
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
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(16.0, 16.0)),
        icon,
        theme::text_secondary(),
    );
    painter.galley(
        pos2(rect.left() + 42.0, rect.center().y - galley.size().y / 2.0),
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
