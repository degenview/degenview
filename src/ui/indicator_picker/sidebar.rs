//! The sidebar: the host's groups of sections, each with how many it lists.

use super::Asked;
use super::host::{SidebarGroup, SidebarItem};
use super::sections::{self, Lists, Section};
use crate::model::indicators::catalog::CatalogEntry;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Id, Rect, Sense, Ui, pos2, vec2};

pub(super) struct Sidebar<'a> {
    pub salt: Id,
    pub groups: Vec<SidebarGroup>,
    pub all: &'a [CatalogEntry],
    pub lists: &'a Lists,
    pub all_title: &'static str,
    /// The section on screen; none while a search is.
    pub current: Option<Section>,
}

impl Sidebar<'_> {
    pub fn show(&self, ui: &mut Ui, rect: Rect, asked: &mut Asked) {
        let mut child =
            ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 8.0))));
        child.set_clip_rect(rect);
        egui::ScrollArea::vertical()
            .id_salt(self.salt.with("sidebar"))
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let width = ui.available_width();
                for group in &self.groups {
                    sidebar_heading(ui, group.heading);
                    for item in &group.items {
                        match *item {
                            SidebarItem::Section(section) => {
                                let title = match section {
                                    Section::All => self.all_title,
                                    _ => section.title(),
                                };
                                let count = sections::count(section, self.all, self.lists);
                                let selected = self.current == Some(section);
                                if sidebar_row(ui, width, section.icon(), title, count, selected)
                                    .clicked()
                                {
                                    asked.section = Some(section);
                                }
                            }
                            SidebarItem::Action(icon, title) => {
                                if sidebar_row(ui, width, icon, title, None, false).clicked() {
                                    asked.sidebar_action = true;
                                }
                            }
                        }
                    }
                }
            });
    }
}

fn sidebar_heading(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let label = kit::galley(
        ui,
        &text.to_uppercase(),
        size::CAPTION,
        SEMIBOLD,
        theme::text_tertiary(),
        rect.width() - 12.0,
    );
    ui.painter().galley(
        pos2(rect.left() + 10.0, rect.center().y - label.size().y / 2.0),
        label,
        theme::text_tertiary(),
    );
}

fn sidebar_row(
    ui: &mut Ui,
    width: f32,
    icon: Icon,
    title: &str,
    count: Option<usize>,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 6.0, theme::selected_tint(response.hovered()));
    } else if response.hovered() {
        painter.rect_filled(rect, 6.0, kit::primary(0.06));
    }
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(14.0, 14.0)),
        icon,
        theme::text_primary(),
    );
    let label = kit::galley(
        ui,
        title,
        size::BODY,
        if selected { SEMIBOLD } else { kit::REGULAR },
        theme::text_primary(),
        rect.width() - 80.0,
    );
    ui.painter().galley(
        pos2(rect.left() + 38.0, rect.center().y - label.size().y / 2.0),
        label,
        theme::text_primary(),
    );
    if let Some(count) = count {
        let number = kit::galley(
            ui,
            &count.to_string(),
            size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_tertiary(),
            40.0,
        );
        ui.painter().galley(
            pos2(
                rect.right() - 10.0 - number.size().x,
                rect.center().y - number.size().y / 2.0,
            ),
            number,
            theme::text_tertiary(),
        );
    }
    response
}
