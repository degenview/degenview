//! The top row of the orders panel, the same for every venue:
//!
//! `[venue ▾] [account ▾] │ tabs ……… [New order] [eye] [⋯] [gear] [✕]`
//!
//! The venue pill says where orders go, the account chip which account of it, the tabs are the
//! venue's own sections, and the buttons on the right are the same few everywhere (a venue adds
//! entries to the `⋯` menu, not buttons). Below `COMPACT_WIDTH` the tabs drop to a second row.

use eframe::egui::{self, Id, Sense, Vec2, pos2, vec2};

use crate::i18n::tr;
use crate::trading::model::{BackendState, VenueInfo};
use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use crate::ui::trade::venue_pill::{self, PillAction, PillSize};

/// Width below which the tabs drop to a second row instead of being cut off.
pub const COMPACT_WIDTH: f32 = 1040.0;

/// Every control in the header is this tall, so a row of them shares one top and bottom edge: the
/// outlined controls' header height, which the tab bar (`kit::tab_bar_slim`) draws too.
pub const CONTROL_HEIGHT: f32 = kit::outline::TALL_HEIGHT;
/// The corner radius they share, the tab bar track's too.
pub const CONTROL_RADIUS: f32 = kit::outline::RADIUS;

/// What the panel says about the venue it is showing.
#[derive(Clone, Debug)]
pub struct VenueBar {
    pub info: VenueInfo,
    pub state: BackendState,
    /// The venues the user enabled, for the pill's menu.
    pub enabled: Vec<VenueInfo>,
}

/// One row of the account chip's menu.
#[derive(Clone, Debug)]
pub struct ChipRow {
    pub label: String,
    pub selected: bool,
}

/// The account switcher: a quiet plate with the account's name, a small code beside it, and
/// (when the venue has more than one account, or lets one be added) a menu.
#[derive(Clone, Debug, Default)]
pub struct Chip {
    pub label: String,
    /// The currency, set beside the name in a smaller, quieter type.
    pub sub: Option<String>,
    pub tip: String,
    pub rows: Vec<ChipRow>,
    /// The last row, apart from the others ("New Account…").
    pub add: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChipPick {
    Row(usize),
    Add,
}

/// An entry of the `⋯` menu.
#[derive(Clone, Debug)]
pub struct MoreItem {
    pub icon: Icon,
    pub label: String,
    pub danger: bool,
    /// A hairline above it, between groups.
    pub rule_above: bool,
}

/// What the panel asks of its host, the same for every venue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelEvent {
    Close,
    /// "New order": the order sheet takes it from here.
    NewOrder,
    /// Open Settings on this venue.
    OpenSettings,
    /// The pill's menu: another venue, or "Add broker…".
    Venue(PillAction),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderEvent {
    Panel(PanelEvent),
    Chip(ChipPick),
    /// The eye: show or hide this venue's orders and positions on the charts.
    ToggleOverlay,
    /// The `⋯` menu's entry, by its index.
    More(usize),
}

pub struct Header<'a, T> {
    pub bar: &'a VenueBar,
    pub chip: &'a Chip,
    pub tabs: &'a [kit::TabItem<T>],
    /// `Some(showing)` when the venue draws its orders on the charts and the user may hide them.
    pub overlay: Option<bool>,
    /// Whether "New order" can be used now; `None` at a venue that takes no orders, which has no
    /// such button.
    pub new_order: Option<bool>,
    pub more: &'a [MoreItem],
    /// The tooltip of the gear.
    pub settings_tip: &'a str,
}

/// The plate behind the account chip: the outlined well the tab bar track is, lifted a step on
/// hover and while the menu is open.
pub fn plate(painter: &egui::Painter, rect: egui::Rect, hovered: bool, down: bool) {
    let wash = if down {
        kit::outline::Wash::Open
    } else if hovered {
        kit::outline::Wash::Hover
    } else {
        kit::outline::Wash::Rest
    };
    kit::outline::paint_track(painter, rect, CONTROL_RADIUS, wash);
}

/// An icon button the height of the header's other controls: it lights up on hover and, when
/// `active`, sits on a raised plate.
pub fn glyph_response(
    ui: &mut egui::Ui,
    id: Id,
    icon: Icon,
    active: bool,
    label: &str,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(CONTROL_HEIGHT), Sense::hover());
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = accessibility::label(response, label);
    let fill = if active {
        theme::selected_tint(false)
    } else if response.is_pointer_button_down_on() {
        kit::primary(0.12)
    } else if response.hovered() {
        kit::primary(0.08)
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CONTROL_RADIUS, fill);
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
        icon,
        if active {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    response.on_hover_text(label)
}

/// A toggle in the header's outlined look: a square well that, while `on`, holds a lighter plate
/// like a chosen segment. `label` is its tooltip.
fn toggle_button(ui: &mut egui::Ui, icon: Icon, label: &str, on: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(CONTROL_HEIGHT), Sense::hover());
    let response = ui
        .interact(rect, Id::unique(("trade-toggle", label)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = accessibility::label(response, label);
    let wash = if response.is_pointer_button_down_on() {
        kit::outline::Wash::Open
    } else if response.hovered() {
        kit::outline::Wash::Hover
    } else {
        kit::outline::Wash::Rest
    };
    kit::outline::paint_track(ui.painter(), rect, CONTROL_RADIUS, wash);
    if on {
        kit::outline::paint_plate(
            ui.painter(),
            rect.shrink(kit::outline::INSET),
            kit::outline::PLATE_RADIUS,
            false,
        );
    }
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
        icon,
        if on {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    response.on_hover_text(label)
}

/// The header's main action: the outlined well filled with the lighter plate colour, so it reads
/// as the one thing to press. Dimmed while it cannot be used.
fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let text = kit::galley(
        ui,
        label,
        kit::size::BODY,
        kit::MEDIUM,
        theme::text_primary(),
        f32::INFINITY,
    );
    let (rect, response) = ui.allocate_exact_size(
        vec2((text.size().x + 32.0).max(76.0), CONTROL_HEIGHT),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let response = accessibility::label(response, label);
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    kit::outline::paint_track(ui.painter(), rect, CONTROL_RADIUS, kit::outline::Wash::Rest);
    kit::outline::paint_plate(ui.painter(), rect, CONTROL_RADIUS, !enabled);
    if enabled && response.hovered() {
        ui.painter()
            .rect_filled(rect, CONTROL_RADIUS, kit::primary(0.06));
    }
    ui.painter().rect_stroke(
        rect,
        CONTROL_RADIUS,
        egui::Stroke::new(1.0, theme::card_border(enabled && response.hovered())),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        rect.center() - text.size() / 2.0,
        text,
        theme::text_primary().gamma_multiply(if enabled { 1.0 } else { 0.45 }),
    );
    response
}

/// An icon-only button; `label` is its tooltip.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, label: &str, active: bool) -> egui::Response {
    glyph_response(
        ui,
        Id::unique(("trade-icon", icon as u32)),
        icon,
        active,
        label,
    )
}

/// A hairline between the identity and the sections it holds, shorter than the controls.
fn rule(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 16.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, theme::separator());
}

/// One header row, `height` tall, its children centred on it.
fn row(ui: &mut egui::Ui, height: f32, add: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), add);
}

/// Draws the header and returns what the user did. `tab` is the selected section.
pub fn show<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    header: &Header<T>,
    tab: &mut T,
) -> Vec<HeaderEvent> {
    let mut events = Vec::new();
    let compact = ui.available_width() < COMPACT_WIDTH;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
            if compact {
                row(ui, CONTROL_HEIGHT, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        buttons(ui, header, &mut events);
                        ui.add_space(10.0);
                        // In what the buttons leave: the account's name gives way to them.
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            identity(ui, header, &mut events);
                        });
                    });
                });
                ui.add_space(8.0);
                egui::ScrollArea::horizontal()
                    .id_salt("trade-tabs")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| tabs(ui, header, tab));
            } else {
                row(ui, CONTROL_HEIGHT, |ui| {
                    identity(ui, header, &mut events);
                    rule(ui);
                    tabs(ui, header, tab);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        buttons(ui, header, &mut events);
                    });
                });
            }
        });
    events
}

fn identity<T>(ui: &mut egui::Ui, header: &Header<T>, events: &mut Vec<HeaderEvent>) {
    if let Some(action) = venue_pill::show(
        ui,
        &header.bar.info,
        &header.bar.state,
        &header.bar.enabled,
        PillSize::Panel,
    ) {
        events.push(HeaderEvent::Panel(PanelEvent::Venue(action)));
    }
    if let Some(pick) = chip(ui, header.chip) {
        events.push(HeaderEvent::Chip(pick));
    }
}

/// The account switcher plate. Returns the row chosen in its menu.
fn chip(ui: &mut egui::Ui, chip: &Chip) -> Option<ChipPick> {
    if chip.label.is_empty() {
        return None;
    }
    let has_menu = !chip.rows.is_empty() || chip.add.is_some();
    let sub = chip.sub.as_ref().map(|sub| {
        kit::galley(
            ui,
            sub,
            10.0,
            kit::SEMIBOLD,
            theme::text_secondary(),
            f32::INFINITY,
        )
    });
    let beside = 11.0
        + sub.as_ref().map_or(0.0, |sub| 7.0 + sub.size().x)
        + if has_menu { 7.0 + 9.0 } else { 0.0 }
        + 10.0;
    // The most a name takes, or what is left for it on a narrow panel.
    let room = (ui.available_width() - beside).min(170.0);
    if room < 40.0 && !has_menu {
        return None;
    }
    let name = kit::galley(
        ui,
        &chip.label,
        13.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        room.max(40.0),
    );
    let width = name.size().x + beside;
    let sense = if has_menu {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), sense);
    let response = accessibility::label(response, &chip.tip);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    plate(
        ui.painter(),
        rect,
        has_menu && response.hovered(),
        open || response.is_pointer_button_down_on(),
    );
    let mut x = rect.left() + 11.0;
    let name_width = name.size().x;
    ui.painter().galley(
        pos2(x, rect.center().y - name.size().y / 2.0),
        name,
        theme::text_primary(),
    );
    x += name_width;
    if let Some(sub) = sub {
        x += 7.0;
        let sub_width = sub.size().x;
        ui.painter().galley(
            pos2(x, rect.center().y - sub.size().y / 2.0),
            sub,
            theme::text_secondary(),
        );
        x += sub_width;
    }
    if !has_menu {
        return None;
    }
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(pos2(x + 7.0 + 4.5, rect.center().y), Vec2::splat(9.0)),
        Icon::ChevronDown,
        theme::text_secondary(),
    );
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&chip.tip);
    let labels: Vec<&str> = chip
        .rows
        .iter()
        .map(|row| row.label.as_str())
        .chain(chip.add.as_deref())
        .collect();
    let mut picked = None;
    kit::fitted_menu(
        ui,
        &response,
        egui::RectAlign::BOTTOM_START,
        &labels,
        |ui| {
            for (index, row) in chip.rows.iter().enumerate() {
                if kit::menu_item_marked(ui, Icon::Check, &row.label, row.selected) {
                    picked = Some(ChipPick::Row(index));
                    ui.close();
                }
            }
            if let Some(add) = &chip.add {
                if !chip.rows.is_empty() {
                    kit::menu_separator(ui);
                }
                if kit::menu_item(ui, Icon::Plus, add, true, false) {
                    picked = Some(ChipPick::Add);
                    ui.close();
                }
            }
        },
    );
    picked
}

fn tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, header: &Header<T>, tab: &mut T) {
    kit::tab_bar_slim(ui, Id::unique("trade-tab-bar"), header.tabs, tab);
}

fn buttons<T>(ui: &mut egui::Ui, header: &Header<T>, events: &mut Vec<HeaderEvent>) {
    ui.spacing_mut().item_spacing.x = 2.0;
    // Right-to-left, so the last one added sits leftmost.
    if icon_button(ui, Icon::Xmark, tr!("Close the trading panel"), false).clicked() {
        events.push(HeaderEvent::Panel(PanelEvent::Close));
    }
    if icon_button(ui, Icon::Gear, header.settings_tip, false).clicked() {
        events.push(HeaderEvent::Panel(PanelEvent::OpenSettings));
    }
    if !header.more.is_empty() {
        let more = glyph_response(
            ui,
            Id::unique("trade-more"),
            Icon::Ellipsis,
            false,
            tr!("More"),
        );
        let labels: Vec<&str> = header.more.iter().map(|item| item.label.as_str()).collect();
        kit::fitted_menu(ui, &more, egui::RectAlign::BOTTOM_END, &labels, |ui| {
            for (index, item) in header.more.iter().enumerate() {
                if item.rule_above {
                    kit::menu_separator(ui);
                }
                if kit::menu_item(ui, item.icon, &item.label, true, item.danger) {
                    events.push(HeaderEvent::More(index));
                    ui.close();
                }
            }
        });
    }
    if let Some(showing) = header.overlay {
        let icon = if showing { Icon::Eye } else { Icon::EyeSlash };
        let label = if showing {
            tr!("Hide trading on charts")
        } else {
            tr!("Show trading on charts")
        };
        if toggle_button(ui, icon, label, showing).clicked() {
            events.push(HeaderEvent::ToggleOverlay);
        }
    }
    ui.add_space(6.0);
    if let Some(enabled) = header.new_order
        && primary_button(ui, tr!("New order"), enabled).clicked()
    {
        events.push(HeaderEvent::Panel(PanelEvent::NewOrder));
    }
}

/// A bar for a test or a gallery picture, for a venue of `kind` called `name`.
#[cfg(test)]
pub(crate) fn sample_bar(
    venue: crate::model::broker::venue::TradingVenue,
    kind: crate::trading::model::VenueKind,
    name: &str,
) -> VenueBar {
    let info = VenueInfo {
        venue,
        name: name.to_owned(),
        kind,
        summary: String::new(),
        needs_no_credentials: true,
    };
    VenueBar {
        enabled: vec![info.clone()],
        info,
        state: BackendState::Ready,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::broker::venue::TradingVenue;
    use crate::trading::model::VenueKind;

    /// On a narrow panel the account's name gives way to the buttons, it does not run under them.
    #[test]
    fn a_long_venue_and_account_leave_the_buttons_their_room() {
        use crate::ui::render_tests::Clicker;
        let bar = sample_bar(TradingVenue::Paper, VenueKind::Test, "BingX Futures Demo");
        let chip = Chip {
            label: "Default portfolio · …55abcd".to_owned(),
            tip: "The account".to_owned(),
            ..Chip::default()
        };
        let tabs = [kit::TabItem {
            value: 0,
            title: "Orders",
            icon: Icon::List,
            count: 0,
        }];
        let header = Header {
            bar: &bar,
            chip: &chip,
            tabs: &tabs,
            overlay: None,
            new_order: Some(true),
            more: &[],
            settings_tip: "Settings",
        };
        for width in [420.0, 480.0, 560.0, 800.0] {
            let mut screen = Clicker::new(vec2(width, 120.0));
            for _ in 0..3 {
                screen.frame(Vec::new(), &mut |ui: &mut egui::Ui| {
                    show(ui, &header, &mut 0);
                });
            }
            let button = screen.rect_of("New order");
            let venue = screen.rect_of("TEST · BINGX FUTURES DEMO");
            assert!(venue.right() <= button.left(), "{width}: the venue");
            for (chip, _) in screen.buttons("The account") {
                assert!(chip.right() <= button.left(), "{width}: the account");
                assert!(venue.right() <= chip.left(), "{width}: one on the other");
            }
        }
    }

    /// The whole header drawn in both themes:
    /// `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_the_panel_header -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_panel_header() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::AppTheme;
        if gallery_dir().is_none() {
            return;
        }
        let _restore = theme::RestoreDefaultTheme;
        for (suffix, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (name, kind) in [("paper", VenueKind::Simulated), ("live", VenueKind::Live)] {
                let mut screen = Screen::new(vec2(1000.0, 70.0));
                theme::apply(&screen.ctx, app_theme);
                let bar = sample_bar(TradingVenue::Paper, kind, "Paper trading");
                let chip = Chip {
                    label: "Paper Trading".to_owned(),
                    sub: Some("USD".to_owned()),
                    rows: vec![ChipRow {
                        label: "Paper Trading".to_owned(),
                        selected: true,
                    }],
                    ..Chip::default()
                };
                let item = |value, title, icon| kit::TabItem {
                    value,
                    title,
                    icon,
                    count: 0,
                };
                let tabs = [
                    item(0, "Positions", Icon::ChartUptrend),
                    item(1, "Orders", Icon::List),
                    item(2, "History", Icon::Clock),
                ];
                let more = [MoreItem {
                    icon: Icon::Undo,
                    label: "Reset Account\u{2026}".to_owned(),
                    danger: true,
                    rule_above: false,
                }];
                let mut tab = 0;
                let mut last = None;
                for _ in 0..2 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme::background());
                        show(
                            ui,
                            &Header {
                                bar: &bar,
                                chip: &chip,
                                tabs: &tabs,
                                overlay: Some(true),
                                new_order: Some(true),
                                more: &more,
                                settings_tip: "Settings",
                            },
                            &mut tab,
                        );
                    }));
                }
                screen.save(
                    &format!("panel-header-{name}-{suffix}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}
