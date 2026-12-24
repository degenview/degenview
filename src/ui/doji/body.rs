//! The header of the window and the list of saved chats that can replace the chat under it.

use super::{State, header_button};
use crate::host::doji::DojiHost;
use crate::i18n::tr;
use crate::model::doji::Dock;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use eframe::egui::{self, Align, Layout, Margin, Sense, Ui, UiBuilder, vec2};

/// Between the chat's title and the engine under it.
const LINE_GAP: f32 = 3.0;

/// The title of a chat that has none yet.
fn title(host: &DojiHost) -> String {
    if host.history_open() {
        return tr!("Chats").to_owned();
    }
    host.history()
        .get(host.chat_id())
        .map(|chat| chat.title.clone())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| tr!("Doji").to_owned())
}

/// True when the user asked for Settings from the engine's menu.
pub(super) fn header(ui: &mut Ui, host: &mut DojiHost, state: &mut State) -> bool {
    let full = ui.max_rect();
    // The buttons first, at the right end: the title takes what is left of the row and is cut
    // there, so a long chat title never draws over them.
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(full)
            .layout(Layout::right_to_left(Align::Center)),
    );
    {
        let ui = &mut right;
        ui.add_space(8.0);
        // The window of its own has its title bar's button for this.
        if host.dock() != Dock::Window && header_button(ui, Icon::Xmark, tr!("Close Doji")) {
            host.set_open(false);
        }
        if host.dock() == Dock::Floating && header_button(ui, Icon::Minus, tr!("Shrink to a ball"))
        {
            host.set_minimized(true);
        }
        dock_menu(ui, host, state);
        let running = host.is_running();
        ui.add_enabled_ui(!running, |ui| {
            if header_button(ui, Icon::Plus, tr!("New chat")) {
                host.new_chat();
                host.set_history_open(false);
                state.focus_box = true;
            }
        });
        let tip = if host.history_open() {
            tr!("Back to the chat")
        } else {
            tr!("Earlier chats")
        };
        let icon = if host.history_open() {
            Icon::ChevronLeft
        } else {
            Icon::Clock
        };
        if header_button(ui, icon, tip) {
            let open = !host.history_open();
            host.set_history_open(open);
        }
    }
    let mut left_rect = full;
    left_rect.max.x = (right.min_rect().left() - 8.0).max(full.min.x);
    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.set_clip_rect(left_rect.intersect(ui.clip_rect()));
    let ui = &mut left;
    ui.add_space(14.0);
    icons::inline(ui, Icon::Doji, 20.0, theme::text_primary());
    ui.add_space(4.0);
    // The chat's title, and under it who is answering: the source can change in the middle of a
    // chat, and the header is where that is seen.
    let history = host.history_open();
    let title = title(host);
    // The two lines are centred by what they measure, not by their font sizes: a column in a
    // centred row does not centre itself.
    let line = |ui: &Ui, size, weight| {
        kit::galley(
            ui,
            "Ag",
            size,
            weight,
            egui::Color32::PLACEHOLDER,
            f32::INFINITY,
        )
        .size()
        .y
    };
    let mut block = line(ui, kit::size::HEADLINE, kit::SEMIBOLD);
    if !history {
        block += LINE_GAP + line(ui, kit::size::CAPTION, kit::REGULAR);
    }
    let column = egui::Rect::from_min_max(
        egui::pos2(ui.cursor().left(), full.center().y - block / 2.0),
        egui::pos2(left_rect.right(), full.bottom()),
    );
    let mut column = ui.new_child(
        UiBuilder::new()
            .max_rect(column)
            .layout(Layout::top_down(Align::Min)),
    );
    {
        let ui = &mut column;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(
            egui::Label::new(kit::text(
                title,
                kit::size::HEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ))
            .truncate()
            .selectable(false),
        );
        if !history {
            ui.add_space(LINE_GAP);
            return super::engine::picker(ui, host);
        }
    }
    false
}

/// Where the assistant sits: a menu of the three places, the current one ticked.
fn dock_menu(ui: &mut Ui, host: &mut DojiHost, state: &mut State) {
    let dock = host.dock();
    let current = match dock {
        Dock::Floating => Icon::MacWindow,
        Dock::Sidebar => Icon::SidebarRight,
        Dock::Window => Icon::ArrowUpRightSquare,
    };
    let button = icons::button(
        ui,
        current,
        24.0,
        theme::text_secondary(),
        tr!("Where Doji sits"),
    );
    let choices = [
        (Icon::MacWindow, tr!("Floating window"), Dock::Floating),
        (Icon::SidebarRight, tr!("Sidebar"), Dock::Sidebar),
        (
            Icon::ArrowUpRightSquare,
            tr!("Separate window"),
            Dock::Window,
        ),
    ];
    let labels = choices.each_ref().map(|(_, label, _)| *label);
    kit::fitted_menu(ui, &button, egui::RectAlign::BOTTOM_END, &labels, |ui| {
        for (icon, label, choice) in choices {
            if kit::menu_item_marked(ui, icon, label, choice == dock) {
                state.next_dock = Some(choice);
                ui.ctx().request_repaint();
                ui.close();
            }
        }
    });
}

/// The saved chats, newest first. A click opens one; the trash can deletes it.
pub(super) fn history(ui: &mut Ui, host: &mut DojiHost, state: &mut State) {
    let chats: Vec<(String, String)> = host
        .history()
        .chats()
        .iter()
        .map(|chat| (chat.id.clone(), chat.title.clone()))
        .collect();
    let current = host.chat_id().to_owned();
    let locked = host.is_running();
    let mut open = None;
    let mut delete = None;
    let mut clear = false;
    egui::ScrollArea::vertical()
        .id_salt("doji-history")
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(8.0);
            if chats.is_empty() {
                ui.add(
                    egui::Label::new(kit::text(
                        tr!("No saved chats yet."),
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            }
            ui.spacing_mut().item_spacing.y = 4.0;
            for (id, name) in &chats {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let painter = ui.painter();
                painter.rect(
                    rect,
                    8.0,
                    if *id == current {
                        theme::selected_tint(response.hovered())
                    } else {
                        theme::ink(if response.hovered() { 14 } else { 7 })
                    },
                    egui::Stroke::new(1.0, kit::hairline()),
                    egui::StrokeKind::Inside,
                );
                let label = if name.is_empty() {
                    tr!("New chat")
                } else {
                    name
                };
                let text_rect = egui::Rect::from_min_max(
                    rect.min + vec2(12.0, 0.0),
                    rect.max - vec2(34.0, 0.0),
                );
                ui.painter().with_clip_rect(text_rect).text(
                    egui::pos2(text_rect.left(), rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(kit::size::BODY),
                    theme::text_primary(),
                );
                let trash = egui::Rect::from_center_size(
                    egui::pos2(rect.right() - 18.0, rect.center().y),
                    vec2(22.0, 22.0),
                );
                let deleted = ui
                    .interact(trash, response.id.with("delete"), Sense::click())
                    .on_hover_text(tr!("Delete this chat"));
                icons::paint(
                    ui.painter(),
                    egui::Rect::from_center_size(trash.center(), vec2(13.0, 13.0)),
                    Icon::Trash,
                    if deleted.hovered() {
                        theme::text_primary()
                    } else {
                        theme::text_tertiary()
                    },
                );
                if deleted.clicked() && !(locked && *id == current) {
                    delete = Some(id.clone());
                } else if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    && !deleted.hovered()
                    && !locked
                {
                    open = Some(id.clone());
                }
            }
            if !chats.is_empty() && !locked {
                ui.add_space(6.0);
                egui::Frame::new()
                    .inner_margin(Margin::ZERO)
                    .show(ui, |ui| {
                        if kit::sheet_button(ui, tr!("Delete all chats"), false, true).clicked() {
                            clear = true;
                        }
                    });
            }
        });
    if let Some(id) = open {
        host.open_chat(&id);
        host.set_history_open(false);
        state.scroll_to_end = true;
    }
    if let Some(id) = delete {
        host.delete_chat(&id);
    }
    if clear {
        host.clear_history();
    }
}
