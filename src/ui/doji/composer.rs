//! The box under the chat: the message, the Ask | Act switch, and Send (Stop while a request runs).

use super::{Output, State};
use crate::host::doji::DojiHost;
use crate::i18n::{tr, tr_c};
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use degenview_doji::chat::{AttachError, MAX_FILE_BYTES, MAX_FILES, MAX_FILES_BYTES, Mode};
use eframe::egui::{self, Align, FontId, Id, Key, Layout, Margin, Modifiers, Rect, Ui, vec2};

/// The room the box and its row of controls take at the bottom of the window.
pub(super) const HEIGHT: f32 = 112.0;
/// What a row of attached files adds, and what a line about a refused file adds.
const FILES_ROW: f32 = 30.0;
/// What the chat keeps of a low window: attached files scroll before they take it.
const CHAT_KEEPS: f32 = 140.0;
const ERROR_ROW: f32 = 22.0;
/// A pill's height, the size of its cross, and what it takes besides its name: margins, hairline,
/// icon, gaps and cross.
const PILL_HEIGHT: f32 = 24.0;
const CROSS: f32 = 14.0;
const PILL_CHROME: f32 = 16.0 + 2.0 + 12.0 + 6.0 + 6.0 + CROSS;

/// The row of the switch and the buttons, its space between rows, and between switch and buttons.
const BUTTON_ROW: f32 = 28.0;
const ROW_SPACE: f32 = 6.0;
const SWITCH_GAP: f32 = 8.0;
const CLIP: f32 = 22.0;

/// The room the box takes now: more while files are attached or one was refused, and while the
/// switch has a row to itself.
pub(super) fn height(host: &DojiHost, state: &State) -> f32 {
    HEIGHT
        + if state.switch_apart {
            BUTTON_ROW + ROW_SPACE
        } else {
            0.0
        }
        + if host.attachments().is_empty() {
            0.0
        } else {
            state.files_height.max(FILES_ROW)
        }
        + if host.attach_error().is_some() {
            ERROR_ROW
        } else {
            0.0
        }
}

/// The most the attached files may take under a header, in a window with `below` of room.
pub(super) fn files_room(below: f32) -> f32 {
    (below - HEIGHT - ERROR_ROW - CHAT_KEEPS).max(FILES_ROW)
}

/// Why a file was not attached, in words.
fn refusal(error: &AttachError) -> String {
    match error {
        AttachError::NotText(name) => tr!(
            "{name} is not a text file, so Doji cannot read it.",
            name = name
        ),
        AttachError::TooLarge { name, bytes } => tr!(
            "{name} is {size} KB. Doji reads files up to {limit} KB.",
            name = name,
            size = bytes.div_ceil(1024),
            limit = MAX_FILE_BYTES / 1024
        ),
        AttachError::Empty(name) => tr!("{name} is empty.", name = name),
        AttachError::TooMany => tr!("A message takes up to {count} files.", count = MAX_FILES),
        AttachError::TooMuch => tr!(
            "Those files are too large together. The limit is {limit} KB.",
            limit = MAX_FILES_BYTES / 1024
        ),
    }
}

/// The chosen files as pills inside the box, each with a cross to take it back.
fn attachments(ui: &mut Ui, host: &mut DojiHost) {
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        let row = ui.available_width();
        for (index, file) in host.attachments().iter().enumerate() {
            let label = format!(
                "{} \u{00B7} {}",
                file.name,
                super::transcript::size_label(file.text.len())
            );
            // A frame's width is not known when it starts, so the row cannot be broken for it:
            // the pill's is measured and asked for, and it moves down when it does not fit.
            let name = kit::galley(
                ui,
                &label,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
                f32::INFINITY,
            );
            let width = (name.size().x.ceil() + PILL_CHROME).min(row);
            ui.allocate_ui_with_layout(
                vec2(width, PILL_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    egui::Frame::new()
                        .fill(theme::ink(7))
                        .stroke(egui::Stroke::new(1.0, kit::hairline()))
                        .corner_radius(8.0)
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            icons::inline(ui, Icon::DocText, 12.0, theme::text_secondary());
                            // A name longer than the box is cut short of the cross.
                            ui.scope(|ui| {
                                ui.set_max_width((ui.available_width() - CROSS - 6.0).max(0.0));
                                ui.add(
                                    egui::Label::new(kit::text(
                                        label,
                                        kit::size::SUBHEADLINE,
                                        kit::REGULAR,
                                        theme::text_secondary(),
                                    ))
                                    .truncate()
                                    .selectable(false),
                                );
                            });
                            if icons::button(
                                ui,
                                Icon::Xmark,
                                CROSS,
                                theme::text_tertiary(),
                                tr!("Remove file"),
                            )
                            .clicked()
                            {
                                remove = Some(index);
                            }
                        });
                },
            );
        }
    });
    if let Some(index) = remove {
        host.remove_attachment(index);
    }
}

/// Asks the user for a file and attaches it.
pub(super) fn choose_file(host: &mut DojiHost) {
    if let Ok(Some(path)) = crate::service::system::file_dialog::choose_any(tr!("Attach a file")) {
        host.attach_path(&path);
    }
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
            if !host.attachments().is_empty() {
                let top = ui.cursor().top();
                ui.scope(|ui| {
                    kit::scroll::keep_bars_visible(ui);
                    egui::ScrollArea::vertical()
                        .id_salt("doji-files")
                        .max_height(state.files_room)
                        .min_scrolled_height(state.files_room)
                        .show(ui, |ui| attachments(ui, host));
                });
                ui.add_space(2.0);
                let taken = ui.cursor().top() - top;
                if (taken - state.files_height).abs() > 0.5 {
                    // The room for them is reserved before they are drawn: once more.
                    state.files_height = taken;
                    ui.ctx().request_repaint();
                }
            }
            if let Some(error) = host.attach_error() {
                ui.add(
                    egui::Label::new(kit::text(
                        refusal(error),
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        kit::RED,
                    ))
                    .truncate()
                    .selectable(false),
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("doji-input-scroll")
                .max_height(44.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // Open while a request runs, too: the next message can be typed, and the
                    // box keeps the keyboard from one message to the next.
                    let response = ui.add(
                        crate::ui::kit::TextEdit::multiline(host.draft())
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
                    if response.clicked() && !state.box_clicked {
                        state.box_clicked = true;
                        ui.ctx().request_repaint();
                    }
                });
            ui.add_space(ROW_SPACE);
            // The buttons at their widest, so that the box does not change height when Send
            // turns into Stop.
            let send = kit::sheet_button_width(ui, tr!("Send"), false)
                + CLIP
                + ui.spacing().item_spacing.x;
            let stop = kit::sheet_button_width(ui, tr_c!("stop button", "Stop"), false);
            let switch = kit::segments_width(
                ui,
                &modes().map(|(mode, name)| kit::Segment::new(mode, name)),
            );
            // In a narrow box, in the languages with long names, the switch gets its own row.
            let apart = switch + SWITCH_GAP + send.max(stop) > ui.available_width();
            if apart != state.switch_apart {
                // The room for the box is reserved before it is drawn: once more.
                state.switch_apart = apart;
                ui.ctx().request_repaint();
            }
            let above = apart.then(|| {
                let row = button_row(ui);
                ui.add_space(ROW_SPACE);
                row
            });
            let row = button_row(ui);
            // The row's two halves are children, which take no room of their own.
            let mut right = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            if running {
                if kit::sheet_button(
                    &mut right,
                    tr_c!("stop button", "Stop"),
                    false,
                    !host.is_stopping(),
                )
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
            if !running {
                let tip = tr!("Attach a text file. Its contents are sent to the model.");
                if icons::button(
                    &mut right,
                    Icon::Paperclip,
                    CLIP,
                    theme::text_secondary(),
                    tip,
                )
                .clicked()
                {
                    choose_file(host);
                }
            }
            let switch_row = above.unwrap_or_else(|| {
                let mut left = row;
                left.max.x = (right.min_rect().left() - SWITCH_GAP).max(row.min.x);
                left
            });
            let mut left = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(switch_row)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            left.set_clip_rect(switch_row.intersect(ui.clip_rect()));
            mode_switch(&mut left, host, running);
        });
}

/// The next row for the switch and the buttons.
fn button_row(ui: &mut Ui) -> Rect {
    let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), BUTTON_ROW));
    ui.allocate_rect(row, egui::Sense::hover());
    row
}

fn modes() -> [(Mode, &'static str); 2] {
    [(Mode::Ask, tr!("Ask")), (Mode::Act, tr!("Act"))]
}

fn mode_switch(ui: &mut Ui, host: &mut DojiHost, running: bool) {
    let mut mode = host.mode();
    ui.add_enabled_ui(!running, |ui| {
        kit::segmented(ui, Id::unique("doji-mode"), &modes(), &mut mode);
    })
    .response
    .on_hover_text(match host.mode() {
        Mode::Ask => tr!("Ask: Doji looks at your markets and answers. Nothing is changed."),
        Mode::Act => tr!(
            "Act: Doji may also draw, edit scripts and change your charts. Deleting anything asks you first."
        ),
    });
    if mode != host.mode() {
        host.set_mode(mode);
    }
}
