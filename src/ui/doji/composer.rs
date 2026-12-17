//! The box under the chat: the message, the Ask | Act switch, and Send (Stop while a request runs).

use super::{Output, State};
use crate::host::doji::DojiHost;
use crate::i18n::{tr, tr_c};
use crate::model::doji::Source;
use crate::ui::icons::Icon;
use crate::ui::{kit, theme};
use degenview_doji::chat::Mode;
use eframe::egui::{self, Align, FontId, Id, Key, Layout, Margin, Modifiers, Rect, Ui, vec2};

/// The room the box and its row of controls take at the bottom of the window.
pub(super) const HEIGHT: f32 = 112.0;

pub(super) fn height() -> f32 {
    HEIGHT
}

pub(super) fn show(ui: &mut Ui, host: &mut DojiHost, state: &mut State, output: &mut Output) {
    let _ = output;
    let id = Id::unique("doji-input");
    let running = host.is_running();
    let problem = host.problem();
    if problem == Some(crate::host::doji::Problem::ClaudeChecking) {
        // The look at Claude Code runs on a thread that cannot wake the window: ask again soon, or
        // Send stays grey until something else repaints.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
    let ready = host.disclosed() && problem.is_none();
    let can_send = ready && !running && !host.draft().trim().is_empty();
    // Enter sends and Shift+Enter adds a line, except while an input method composes text, where
    // Enter confirms the composition.
    let composing = ui.input(|input| {
        input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Ime(_)))
    });
    let enter = !composing
        && ui.memory(|memory| memory.has_focus(id))
        && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
    if enter && can_send {
        host.send_draft();
        state.scroll_to_end = true;
    }
    let focused = ui.memory(|memory| memory.has_focus(id));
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
            let hint = match host.mode() {
                Mode::Ask => tr!("Ask about your charts"),
                Mode::Act => tr!("Ask for something to be done"),
            };
            egui::ScrollArea::vertical()
                .id_salt("doji-input-scroll")
                .max_height(44.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let response = ui.add_enabled(
                        !running,
                        egui::TextEdit::multiline(host.draft())
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(FontId::proportional(kit::size::BODY))
                            .text_color(theme::text_primary())
                            .hint_text(kit::text(
                                hint,
                                kit::size::BODY,
                                kit::REGULAR,
                                theme::text_tertiary(),
                            ))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    if std::mem::take(&mut state.focus_box) {
                        response.request_focus();
                    }
                });
            ui.add_space(6.0);
            let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 28.0));
            // The row's two halves are children, which take no room of their own.
            ui.allocate_rect(row, egui::Sense::hover());
            let mut right = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            if running {
                if kit::sheet_button(&mut right, tr_c!("stop button", "Stop"), false, !host.is_stopping())
                    .clicked()
                {
                    host.stop();
                }
            } else if right
                .add_enabled_ui(can_send, |ui| {
                    kit::sheet_button(ui, tr!("Send"), false, true)
                        .on_hover_text("Enter")
                        .clicked()
                })
                .inner
            {
                host.send_draft();
                state.scroll_to_end = true;
            }
            let mut left_rect = row;
            left_rect.max.x = (right.min_rect().left() - 8.0).max(row.min.x);
            let mut left = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            left.set_clip_rect(left_rect.intersect(ui.clip_rect()));
            let mut mode = host.mode();
            left.add_enabled_ui(!running, |ui| {
                kit::segmented(
                    ui,
                    Id::unique("doji-mode"),
                    &[(Mode::Ask, tr!("Ask")), (Mode::Act, tr!("Act"))],
                    &mut mode,
                );
            })
            .response
            .on_hover_text(match host.mode() {
                Mode::Ask => tr!("Ask: Doji looks at your markets and answers. Nothing is changed."),
                Mode::Act => tr!(
                    "Act: Doji may also draw, edit scripts and change your charts. Deleting anything or placing an order asks you first."
                ),
            });
            if mode != host.mode() {
                host.set_mode(mode);
            }
            if host.has_claude() {
                left.add_space(6.0);
                left.add_enabled_ui(!running, |ui| source_chip(ui, host));
                if host.source() == Source::ClaudeCode {
                    left.add_enabled_ui(!running, |ui| claude_model_chip(ui, host));
                }
            }
        });
}

/// Whose model answers: the API key of Settings ▸ AI or the user's own Claude Code.
fn source_chip(ui: &mut Ui, host: &mut DojiHost) {
    let rows = [
        (Source::Api, tr!("API key")),
        (Source::ClaudeCode, tr!("Claude Code")),
    ];
    let current = host.source();
    let label = rows
        .iter()
        .find(|(source, _)| *source == current)
        .map_or("", |(_, label)| *label);
    let response = ui
        .add(
            egui::Button::new(kit::text(
                label,
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .frame(false),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!("Where Doji's answers come from"));
    let labels = [rows[0].1, rows[1].1];
    kit::fitted_menu(ui, &response, egui::RectAlign::TOP_START, &labels, |ui| {
        for (source, label) in rows {
            if kit::menu_item_marked(ui, Icon::Check, label, source == current) {
                host.set_source(source);
                ui.close();
            }
        }
    });
}

/// Which of Claude Code's models answers: its own choice, or one named.
fn claude_model_chip(ui: &mut Ui, host: &mut DojiHost) {
    let rows = [
        ("", tr!("Default model")),
        ("sonnet", tr!("Sonnet")),
        ("opus", tr!("Opus")),
        ("haiku", tr!("Haiku")),
    ];
    let current = host.claude_model().to_owned();
    let label = rows
        .iter()
        .find(|(alias, _)| *alias == current)
        .map_or(current.as_str(), |(_, label)| *label)
        .to_owned();
    let response = ui
        .add(
            egui::Button::new(kit::text(
                label,
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .frame(false),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!("The model Claude Code answers with"));
    let labels = rows.map(|(_, label)| label);
    kit::fitted_menu(ui, &response, egui::RectAlign::TOP_START, &labels, |ui| {
        for (alias, label) in rows {
            if kit::menu_item_marked(ui, Icon::Check, label, alias == current) {
                host.set_claude_model(alias);
                ui.close();
            }
        }
    });
}
