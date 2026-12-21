//! Settings ▸ Pine Studio: how the Pine editor looks. The theme (built-in or your own), the
//! typography, and, from "Customize", an editor for every colour the editor paints with the real
//! editor beside it. Everything takes effect as it is changed, in every window; see
//! [`EditorThemeHost`] for how it is kept and saved.
//!
//! The page works on the host directly (as the iCloud and updates pages do on theirs): there is
//! nothing here to apply later and nothing to store, so it returns no actions.

use crate::host::editor_theme::{
    CustomTheme, EditorThemeHost, FileRead, FileSave, FontStatus, View,
};
use crate::i18n::{tr, tr_n};
use crate::model::editor_theme::{
    BuiltInTheme, LineHeight, MAX_FONT_SIZE, MAX_NAME_CHARS, MIN_FONT_SIZE, Palette, SurfaceColor,
    SyntaxRole, ThemeId, ThemeSelection, ThemeSource, clamp_size,
};
use crate::pine_studio::theme_preview::ThemePreview;
use crate::ui::icons::{self, Icon};
use crate::ui::settings::window::{SettingsSection, page_shell, section, status_message};
use crate::ui::{
    kit::{self, sheet},
    settings::card,
    theme,
};
use eframe::egui::{
    self, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use font_picker::FontPickerState;
use theme_editor::Editing;

const TILE_GAP: f32 = 12.0;
/// A tile's width when the row has room for them all; otherwise they are sized so the last one
/// visible is cut off by the edge, which says the row goes on.
const TILE_WIDTH: f32 = 150.0;
const TILE_MIN_WIDTH: f32 = 124.0;
/// The round arrow over each end of a row that goes on.
const ARROW_SIZE: f32 = 28.0;
const PREVIEW_HEIGHT: f32 = 66.0;
const TILE_HEIGHT: f32 = 10.0 + PREVIEW_HEIGHT + 9.0 + 34.0 + 8.0;
const DIALOG_WIDTH: f32 = 420.0;
const MINIATURE_RADIUS: f32 = 8.0;
/// What a typography row's control takes, so the text beside it never runs under it: the line height
/// menu, the size field with its stepper, and the room of a reset button beside any of them.
const LINE_HEIGHT_WIDTH: f32 = 130.0;
const SIZE_WIDTH: f32 = 100.0;
const RESET_ROOM: f32 = 34.0;

/// What the page is showing.
#[derive(Default)]
pub(in crate::ui) enum Mode {
    #[default]
    Overview,
    Editing(Box<Editing>),
}

/// A sheet over the page.
pub(in crate::ui) enum Dialog {
    Create {
        name: String,
        source: usize,
        focus: bool,
        error: Option<String>,
    },
    Rename {
        id: ThemeId,
        name: String,
        focus: bool,
        error: Option<String>,
    },
    Delete(ThemeId),
    ResetAll(ThemeId),
}

/// A file dialog that is open on a worker.
enum Flow {
    Import(FileRead),
    Export(FileSave, String),
}

/// The size field and the font picker, which the overview and the theme editor share.
#[derive(Default)]
pub(in crate::ui) struct Controls {
    pub(in crate::ui) picker: FontPickerState,
    /// What is being typed in the size field, while it has the focus.
    size_text: Option<String>,
}

#[derive(Default)]
pub struct PineStudioState {
    pub(in crate::ui) mode: Mode,
    pub(in crate::ui) preview: ThemePreview,
    pub(in crate::ui) dialog: Option<Dialog>,
    pub(in crate::ui) controls: Controls,
    flow: Option<Flow>,
    /// What the last import, export or refused change said, and whether it is a failure.
    status: Option<(String, bool)>,
}

impl PineStudioState {
    /// Back to the overview, when the page is left.
    pub fn leave(&mut self) {
        self.mode = Mode::Overview;
        self.dialog = None;
    }
}

/// One theme as a tile.
struct Tile<'a> {
    selection: ThemeSelection,
    name: String,
    caption: String,
    /// The palettes drawn in it: one, or Dark then Light for the automatic tile.
    palettes: Vec<Palette>,
    custom: Option<&'a CustomTheme>,
}

fn tiles(view: &View) -> Vec<Tile<'_>> {
    let mut tiles = vec![Tile {
        selection: ThemeSelection::Auto,
        name: crate::model::editor_theme::AUTOMATIC_NAME.to_owned(),
        caption: tr!("Follows the app").to_owned(),
        palettes: vec![BuiltInTheme::Dark.palette(), BuiltInTheme::Light.palette()],
        custom: None,
    }];
    tiles.extend(BuiltInTheme::ALL.iter().map(|built_in| Tile {
        selection: ThemeSelection::BuiltIn(*built_in),
        name: built_in.name().to_owned(),
        caption: tr!("Built-in").to_owned(),
        palettes: vec![built_in.palette()],
        custom: None,
    }));
    tiles.extend(view.customs.iter().map(|custom| Tile {
        selection: ThemeSelection::Custom(custom.theme.id),
        name: custom.theme.name.clone(),
        caption: match custom.theme.override_count() {
            0 => tr!("Custom").to_owned(),
            count => tr_n!(count, "Custom · {count} change", "Custom · {count} changes"),
        },
        palettes: vec![custom.theme.palette()],
        custom: Some(custom),
    }));
    tiles
}

/// The theme the editor wears, as a source a copy can start from. Automatic is whichever built-in
/// matches the app right now.
pub(in crate::ui) fn source_of(selection: ThemeSelection) -> ThemeSource {
    match selection {
        ThemeSelection::BuiltIn(built_in) => ThemeSource::BuiltIn(built_in),
        ThemeSelection::Custom(id) => ThemeSource::Custom(id),
        ThemeSelection::Auto => ThemeSource::BuiltIn(if theme::is_light() {
            BuiltInTheme::Light
        } else {
            BuiltInTheme::Dark
        }),
    }
}

/// The page.
pub fn page(
    ui: &mut Ui,
    section: SettingsSection,
    state: &mut PineStudioState,
    host: &EditorThemeHost,
) {
    let ctx = ui.ctx().clone();
    poll(state, host);
    let view = host.view();
    // A theme that was deleted from under the editor (an iCloud change, a delete here) ends it.
    if let Mode::Editing(editing) = &state.mode
        && !view
            .customs
            .iter()
            .any(|custom| custom.theme.id == editing.id)
    {
        state.mode = Mode::Overview;
    }
    if matches!(state.mode, Mode::Overview) {
        page_shell(
            ui,
            section,
            tr!("Choose how your Pine Script editor looks."),
            |ui| overview(ui, state, host, &view),
        );
    } else if let Mode::Editing(editing) = &mut state.mode {
        let done = theme_editor::show(
            ui,
            editing,
            &mut state.preview,
            &mut state.controls,
            &mut state.dialog,
            host,
            &view,
        );
        if done {
            state.mode = Mode::Overview;
        }
    }
    dialogs(&ctx, state, host, &view);
}

// MARK: Overview

fn overview(ui: &mut Ui, state: &mut PineStudioState, host: &EditorThemeHost, view: &View) {
    if let Some(why) = &view.unwritable {
        status_message(ui, why, true);
        ui.add_space(12.0);
    }
    if let Some(notice) = &view.notice {
        status_message(ui, notice, true);
        ui.add_space(12.0);
    }
    section(
        ui,
        tr!("Editor Theme"),
        Some(tr!(
            "The colors of the code, the gutter and the editor around them."
        )),
        |ui| {
            theme_tiles(ui, state, host, view);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if kit::push_button(ui, Some(Icon::Plus), tr!("Create Theme"), true).clicked() {
                    state.dialog = Some(Dialog::Create {
                        name: String::new(),
                        source: 0,
                        focus: true,
                        error: None,
                    });
                }
                if crate::platform::has_file_dialogs() {
                    let idle = state.flow.is_none();
                    if kit::push_button(ui, Some(Icon::Download), tr!("Import…"), idle).clicked()
                    {
                        state.flow = Some(Flow::Import(host.choose_file()));
                    }
                }
            });
            if let Some((text, is_error)) = &state.status {
                ui.add_space(10.0);
                status_message(ui, text, *is_error);
            }
        },
    );
    section(ui, tr!("Typography"), None, |ui| {
        typography(ui, state, host, view);
    });
    section(
        ui,
        tr!("Theme Customization"),
        Some(tr!(
            "Change syntax colors, editor backgrounds, selection colors and the other colors the editor paints."
        )),
        |ui| customization(ui, state, host, view),
    );
    section(
        ui,
        tr!("Live Preview"),
        Some(tr!(
            "This is the editor itself. Click in it, select text or press ⌘F to see more of the theme."
        )),
        |ui| {
            let width = ui.available_width();
            let frame = egui::Frame::new()
                .stroke(Stroke::new(1.0, theme::separator()))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::same(1))
                .show(ui, |ui| {
                    state.preview.show(ui, vec2(width - 2.0, 330.0));
                });
            let _ = frame;
        },
    );
}

/// The width of a theme tile in a row `width` wide holding `count` of them.
fn tile_width(width: f32, count: usize) -> f32 {
    let all = count as f32 * TILE_WIDTH + count.saturating_sub(1) as f32 * TILE_GAP;
    if all <= width {
        return TILE_WIDTH;
    }
    // Whole tiles that fit, and a part of the next one.
    let whole = (width / (TILE_WIDTH + TILE_GAP)).floor().max(1.0);
    ((width - whole * TILE_GAP) / (whole + 0.4)).max(TILE_MIN_WIDTH)
}

/// The themes as one row of tiles that scrolls sideways. It is made obvious that it does: the
/// scroll bar stays visible under it, the tile at the edge is cut off, and a round arrow over
/// each end that has more beyond it moves the row.
fn theme_tiles(ui: &mut Ui, state: &mut PineStudioState, host: &EditorThemeHost, view: &View) {
    let tiles = tiles(view);
    let width = ui.available_width();
    let tile_width = tile_width(width, tiles.len());
    let content = tiles.len() as f32 * tile_width + tiles.len().saturating_sub(1) as f32 * TILE_GAP;
    let reach = (content - width).max(0.0);
    let row_id = Id::unique("editor-theme-row");
    let ids: Vec<Id> = tiles
        .iter()
        .map(|tile| Id::unique(("editor-theme-tile", tile.selection.as_text())))
        .collect();
    let mut action = None;

    let mut scroll = egui::ScrollArea::horizontal()
        .id_salt(row_id)
        .auto_shrink([false, true]);
    // An arrow asked for a new place last frame; the first time, the worn theme is brought in view.
    let target: Option<f32> = ui.data_mut(|data| data.remove_temp(row_id.with("target")));
    if let Some(x) = target {
        scroll = scroll.horizontal_scroll_offset(x);
    } else if ui.data(|data| data.get_temp::<bool>(row_id.with("seen")).is_none()) {
        ui.data_mut(|data| data.insert_temp(row_id.with("seen"), true));
        let worn = tiles
            .iter()
            .position(|tile| tile.selection == view.selected)
            .unwrap_or(0);
        let at = worn as f32 * (tile_width + TILE_GAP) - (width - tile_width) / 2.0;
        scroll = scroll.horizontal_scroll_offset(at.clamp(0.0, reach));
    }
    let output = ui
        .scope(|ui| {
            // A bar that stays, with room of its own under the row, not one that floats in on hover.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            scroll.show(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(vec2(content, TILE_HEIGHT), Sense::hover());
                for (index, tile) in tiles.iter().enumerate() {
                    let rect = Rect::from_min_size(
                        pos2(
                            area.left() + index as f32 * (tile_width + TILE_GAP),
                            area.top(),
                        ),
                        vec2(tile_width, TILE_HEIGHT),
                    );
                    if let Some(chosen) =
                        draw_tile(ui, rect, tile, tile.selection == view.selected, ids[index])
                    {
                        action = Some(chosen);
                    }
                }
            })
        })
        .inner;
    let offset = output.state.clamped_offset().x;
    let viewport = output.inner_rect;
    let step = (tile_width + TILE_GAP) * 2.0;
    let mut go = None;
    if offset > 1.0 {
        go = row_arrow(ui, viewport, false, row_id).then(|| (offset - step).max(0.0));
    }
    if offset < reach - 1.0 {
        let right = row_arrow(ui, viewport, true, row_id).then(|| (offset + step).min(reach));
        go = go.or(right);
    }
    if let Some(x) = go {
        ui.data_mut(|data| data.insert_temp(row_id.with("target"), x));
        ui.ctx().request_repaint();
    }
    // One row: left and right move between tiles, up and down have nowhere to go.
    arrow_focus(ui, &ids, ids.len());
    if let Some(action) = action {
        apply(action, state, host, view);
    }
}

/// A fade and a round arrow over one end of the row; whether it was clicked.
fn row_arrow(ui: &mut Ui, viewport: Rect, right: bool, row_id: Id) -> bool {
    let fade_width = ARROW_SIZE + 24.0;
    let edge = if right {
        viewport.right()
    } else {
        viewport.left()
    };
    let fade = Rect::from_x_y_ranges(
        if right {
            edge - fade_width..=edge
        } else {
            edge..=edge + fade_width
        },
        viewport.top()..=viewport.top() + TILE_HEIGHT,
    );
    let solid = kit::window();
    let clear = solid.gamma_multiply(0.0);
    let (near, far) = if right {
        (clear, solid)
    } else {
        (solid, clear)
    };
    let mut mesh = egui::Mesh::default();
    let (a, b, c, d) = (
        fade.left_top(),
        fade.right_top(),
        fade.right_bottom(),
        fade.left_bottom(),
    );
    for (point, color) in [(a, near), (b, far), (c, far), (d, near)] {
        mesh.colored_vertex(point, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);

    let centre = pos2(
        if right {
            edge - ARROW_SIZE / 2.0 - 4.0
        } else {
            edge + ARROW_SIZE / 2.0 + 4.0
        },
        viewport.top() + TILE_HEIGHT / 2.0,
    );
    let rect = Rect::from_center_size(centre, Vec2::splat(ARROW_SIZE));
    let response = ui
        .interact(rect, row_id.with(("arrow", right)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label(
        response,
        if right {
            tr!("Show more themes")
        } else {
            tr!("Show earlier themes")
        },
    );
    let painter = ui.painter();
    painter.circle_filled(
        centre,
        ARROW_SIZE / 2.0,
        solid.blend(theme::card_fill(response.hovered())),
    );
    painter.circle_stroke(
        centre,
        ARROW_SIZE / 2.0,
        Stroke::new(1.0, theme::card_border(response.hovered())),
    );
    icons::paint(
        painter,
        Rect::from_center_size(centre, vec2(10.0, 12.0)),
        if right {
            Icon::ChevronRight
        } else {
            Icon::ChevronLeft
        },
        theme::text_primary(),
    );
    response.clicked()
}

/// Moves the focus between tiles with the arrow keys, as radio buttons do.
fn arrow_focus(ui: &Ui, ids: &[Id], columns: usize) {
    let Some(at) = ids.iter().position(|id| ui.memory(|m| m.has_focus(*id))) else {
        return;
    };
    let (left, right, up, down) = ui.input_mut(|input| {
        (
            input.consume_key(egui::Modifiers::NONE, Key::ArrowLeft),
            input.consume_key(egui::Modifiers::NONE, Key::ArrowRight),
            input.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
        )
    });
    let next = if left {
        at.checked_sub(1)
    } else if right {
        Some(at + 1).filter(|next| *next < ids.len())
    } else if up {
        at.checked_sub(columns)
    } else if down {
        Some(at + columns).filter(|next| *next < ids.len())
    } else {
        None
    };
    if let Some(next) = next {
        ui.memory_mut(|memory| memory.request_focus(ids[next]));
    }
}

/// What a tile asked for.
enum TileAction {
    Select(ThemeSelection),
    Customize(ThemeSelection),
    Duplicate(ThemeSource),
    Rename(ThemeId),
    Export(ThemeSource),
    Delete(ThemeId),
}

/// A miniature of the editor in `palette`: a gutter, and lines of code in the theme's colours.
fn paint_miniature(painter: &egui::Painter, rect: Rect, palette: &Palette) {
    let color =
        |c: crate::model::editor_theme::Rgba| Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a);
    let syntax = |role: SyntaxRole| color(palette.syntax[role.index()]);
    let surface = |surface: SurfaceColor| color(palette.surfaces[surface.index()]);
    painter.rect_filled(rect, MINIATURE_RADIUS, surface(SurfaceColor::Background));
    let gutter = Rect::from_min_max(rect.min, pos2(rect.left() + 14.0, rect.bottom()));
    painter.rect_filled(
        gutter,
        CornerRadius {
            nw: MINIATURE_RADIUS as u8,
            sw: MINIATURE_RADIUS as u8,
            ne: 0,
            se: 0,
        },
        surface(SurfaceColor::GutterBackground),
    );
    let lines: [&[(SyntaxRole, f32)]; 5] = [
        &[(SyntaxRole::Comment, 38.0)],
        &[
            (SyntaxRole::Keyword, 16.0),
            (SyntaxRole::Default, 22.0),
            (SyntaxRole::Operator, 5.0),
            (SyntaxRole::Number, 12.0),
        ],
        &[
            (SyntaxRole::UserFunction, 24.0),
            (SyntaxRole::Parameter, 16.0),
            (SyntaxRole::Operator, 6.0),
        ],
        &[
            (SyntaxRole::Namespace, 10.0),
            (SyntaxRole::BuiltinFunction, 22.0),
            (SyntaxRole::String, 20.0),
        ],
        &[
            (SyntaxRole::Type, 14.0),
            (SyntaxRole::BuiltinVariable, 24.0),
        ],
    ];
    let step = (rect.height() - 10.0) / lines.len() as f32;
    for (row, pieces) in lines.iter().enumerate() {
        let y = rect.top() + 7.0 + row as f32 * step;
        painter.rect_filled(
            Rect::from_min_size(pos2(rect.left() + 4.0, y), vec2(6.0, 3.0)),
            1.5,
            surface(SurfaceColor::LineNumber),
        );
        let mut x = rect.left() + 20.0 + if row == 2 || row == 3 { 8.0 } else { 0.0 };
        for (role, length) in pieces.iter() {
            painter.rect_filled(
                Rect::from_min_size(pos2(x, y - 0.5), vec2(*length, 4.0)),
                2.0,
                syntax(*role),
            );
            x += length + 4.0;
        }
    }
}

fn draw_tile(ui: &mut Ui, rect: Rect, tile: &Tile, selected: bool, id: Id) -> Option<TileAction> {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label_as(
        response,
        egui::Role::RadioButton,
        tr!("{name} editor theme", name = tile.name),
    );
    let focused = response.has_focus();
    if response.gained_focus() {
        // Arrow keys can reach a tile that is scrolled out of sight.
        response.scroll_to_me(None);
    }
    if focused {
        // The arrows move between tiles (see `arrow_focus`), not to whatever egui finds nearest.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    let painter = ui.painter().clone();
    let fill = if selected {
        theme::selected_tint(false)
    } else if response.hovered() {
        kit::primary(0.07)
    } else {
        kit::primary(0.03)
    };
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(
        rect,
        12.0,
        if selected {
            theme::selected_stroke()
        } else {
            Stroke::new(1.0, kit::primary(0.12))
        },
        StrokeKind::Inside,
    );
    if focused {
        painter.rect_stroke(
            rect.expand(2.0),
            14.0,
            Stroke::new(2.0, theme::with_alpha(theme::text_secondary(), 0.7)),
            StrokeKind::Outside,
        );
    }
    let preview = Rect::from_min_size(
        rect.min + Vec2::splat(10.0),
        vec2(rect.width() - 20.0, PREVIEW_HEIGHT),
    );
    match tile.palettes.as_slice() {
        [one] => paint_miniature(&painter, preview, one),
        [dark, light] => {
            let (left, right) = preview.split_left_right_at_fraction(0.5);
            paint_miniature(&painter.with_clip_rect(left), preview, dark);
            paint_miniature(&painter.with_clip_rect(right), preview, light);
        }
        _ => {}
    }
    painter.rect_stroke(
        preview,
        MINIATURE_RADIUS,
        Stroke::new(1.0, theme::separator()),
        StrokeKind::Inside,
    );

    // The name, its caption and the mark of the selection.
    let text_left = preview.left();
    let name_y = preview.bottom() + 9.0;
    let name = kit::galley(
        ui,
        &tile.name,
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        preview.width() - 22.0,
    );
    let name_height = name.size().y;
    painter.galley(pos2(text_left, name_y), name, Color32::PLACEHOLDER);
    let caption = kit::galley(
        ui,
        &tile.caption,
        kit::size::CAPTION,
        kit::REGULAR,
        theme::text_secondary(),
        preview.width() - 22.0,
    );
    painter.galley(
        pos2(text_left, name_y + name_height + 1.0),
        caption,
        Color32::PLACEHOLDER,
    );
    let check = Rect::from_center_size(
        pos2(preview.right() - 7.0, name_y + name_height / 2.0),
        Vec2::splat(14.0),
    );
    if selected {
        icons::paint(
            &painter,
            check,
            Icon::CheckCircleFill,
            theme::text_primary(),
        );
    } else {
        icons::paint(
            &painter,
            check,
            Icon::Circle,
            theme::text_secondary().gamma_multiply(0.6),
        );
    }

    let mut action = response
        .clicked()
        .then_some(TileAction::Select(tile.selection));
    // The menu: a button over the miniature's corner, and the right-click anywhere on the tile.
    let menu_rect = Rect::from_center_size(
        pos2(preview.right() - 13.0, preview.top() + 13.0),
        Vec2::splat(22.0),
    );
    let menu_response = ui
        .interact(menu_rect, id.with("menu"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let menu_response =
        crate::ui::accessibility::label(menu_response, tr!("Actions for {name}", name = tile.name));
    painter.circle_filled(menu_rect.center(), 11.0, Color32::from_black_alpha(110));
    icons::paint(
        &painter,
        Rect::from_center_size(menu_rect.center(), Vec2::splat(13.0)),
        Icon::Ellipsis,
        Color32::WHITE,
    );
    for popup in [
        kit::menu_popup(&menu_response),
        kit::context_popup(&response),
    ] {
        popup.show(|ui| {
            kit::menu_scope(ui, 0.0);
            let custom_rows = [
                tr!("Edit…"),
                tr!("Duplicate"),
                tr!("Rename…"),
                tr!("Export…"),
                tr!("Delete…"),
            ];
            let built_in_rows = [tr!("Duplicate & Customize"), tr!("Export…")];
            kit::menu_fit(
                ui,
                if tile.custom.is_some() {
                    &custom_rows[..]
                } else {
                    &built_in_rows[..]
                },
            );
            if let Some(chosen) = tile_menu(ui, tile) {
                action = Some(chosen);
            }
        });
    }
    action
}

fn tile_menu(ui: &mut Ui, tile: &Tile) -> Option<TileAction> {
    let mut action = None;
    let row = |ui: &mut Ui, icon: Icon, label: &str, destructive: bool| {
        let clicked = kit::menu_item(ui, icon, label, true, destructive);
        if clicked {
            ui.close();
        }
        clicked
    };
    match (tile.selection, tile.custom) {
        (_, Some(custom)) => {
            let id = custom.theme.id;
            if row(ui, Icon::Pencil, tr!("Edit…"), false) {
                action = Some(TileAction::Customize(tile.selection));
            }
            if row(ui, Icon::CopyDoc, tr!("Duplicate"), false) {
                action = Some(TileAction::Duplicate(ThemeSource::Custom(id)));
            }
            if row(ui, Icon::TextFormat, tr!("Rename…"), false) {
                action = Some(TileAction::Rename(id));
            }
            if row(ui, Icon::Download, tr!("Export…"), false) {
                action = Some(TileAction::Export(ThemeSource::Custom(id)));
            }
            kit::menu_separator(ui);
            if row(ui, Icon::Trash, tr!("Delete…"), true) {
                action = Some(TileAction::Delete(id));
            }
        }
        (selection, None) => {
            if row(ui, Icon::Palette, tr!("Duplicate & Customize"), false) {
                action = Some(TileAction::Customize(selection));
            }
            if selection != ThemeSelection::Auto && row(ui, Icon::Download, tr!("Export…"), false)
            {
                action = Some(TileAction::Export(source_of(selection)));
            }
        }
    }
    action
}

/// Carries out what a tile or a button asked for.
fn apply(action: TileAction, state: &mut PineStudioState, host: &EditorThemeHost, view: &View) {
    state.status = None;
    match action {
        TileAction::Select(selection) => host.select(selection),
        TileAction::Customize(selection) => customize(state, host, selection, view),
        TileAction::Duplicate(source) => match host.duplicate(source) {
            Ok(_) => {}
            Err(error) => state.status = Some((error, true)),
        },
        TileAction::Rename(id) => {
            let name = host.theme(id).map(|theme| theme.name).unwrap_or_default();
            state.dialog = Some(Dialog::Rename {
                id,
                name,
                focus: true,
                error: None,
            });
        }
        TileAction::Export(source) => match host.save_file(source) {
            Ok((stem, job)) => state.flow = Some(Flow::Export(job, stem)),
            Err(error) => state.status = Some((error, true)),
        },
        TileAction::Delete(id) => state.dialog = Some(Dialog::Delete(id)),
    }
}

/// Opens a theme for editing: a custom theme as it is, anything else as a copy of its own.
fn customize(
    state: &mut PineStudioState,
    host: &EditorThemeHost,
    selection: ThemeSelection,
    _view: &View,
) {
    let id = match selection {
        ThemeSelection::Custom(id) => {
            host.select(selection);
            id
        }
        other => match host.duplicate(source_of(other)) {
            Ok(id) => id,
            Err(error) => {
                state.status = Some((error, true));
                return;
            }
        },
    };
    if let Some(theme) = host.theme(id) {
        state.mode = Mode::Editing(Box::new(Editing::new(theme)));
    }
}

// MARK: Typography

/// What the three typography controls changed this frame.
#[derive(Default)]
pub(in crate::ui) struct TypographyChange {
    pub(in crate::ui) family: Option<Option<String>>,
    pub(in crate::ui) size: Option<f32>,
    pub(in crate::ui) line_height: Option<LineHeight>,
    /// A trailing reset was clicked: family, size, line height.
    pub(in crate::ui) reset: [bool; 3],
}

/// What the typography controls show.
pub(in crate::ui) struct TypographyShown<'a> {
    pub(in crate::ui) family: Option<&'a str>,
    pub(in crate::ui) size: f32,
    pub(in crate::ui) line_height: LineHeight,
    /// Which of the three a theme sets itself: each gets a reset beside it.
    pub(in crate::ui) resettable: [bool; 3],
    pub(in crate::ui) status: &'a FontStatus,
    pub(in crate::ui) fonts: &'a [String],
    pub(in crate::ui) fonts_ready: bool,
}

/// The three typography rows: font, size and line height.
pub(in crate::ui) fn typography_controls(
    ui: &mut Ui,
    controls: &mut Controls,
    salt: &str,
    shown: &TypographyShown,
) -> TypographyChange {
    let mut change = TypographyChange::default();
    ui.spacing_mut().item_spacing.y = 8.0;
    let hint = match shown.status {
        FontStatus::Missing(name) => crate::platform::font_not_installed(name),
        FontStatus::Failed(name, why) => {
            tr!(
                "“{name}” could not be loaded: {why}",
                name = name,
                why = why
            )
        }
        FontStatus::Loading(name) => tr!("Loading “{name}”…", name = name),
        _ => crate::platform::font_choice_hint().to_owned(),
    };
    // A control and, beside it while a theme sets the value, its reset: room for both.
    card::card_reserving(
        ui,
        Icon::TextFormat,
        tr!("Font"),
        Some(&hint),
        font_picker::BUTTON_WIDTH + RESET_ROOM,
        |ui| {
            reset_button(
                ui,
                shown.resettable[0],
                tr!("Use the editor's own font"),
                &mut change.reset[0],
            );
            change.family = font_picker::show(
                ui,
                &mut controls.picker,
                salt,
                shown.family,
                shown.status,
                shown.fonts,
                shown.fonts_ready,
                true,
            );
        },
    );
    card::card_reserving(
        ui,
        Icon::Sliders,
        tr!("Font size"),
        Some(&tr!(
            "{min} to {max} points.",
            min = MIN_FONT_SIZE,
            max = MAX_FONT_SIZE
        )),
        SIZE_WIDTH + RESET_ROOM,
        |ui| {
            reset_button(
                ui,
                shown.resettable[1],
                tr!("Use the editor's own size"),
                &mut change.reset[1],
            );
            change.size = size_field(ui, controls, salt, shown.size);
        },
    );
    card::card_reserving(
        ui,
        Icon::List,
        tr!("Line height"),
        Some(tr!("The space each line of code gets.")),
        LINE_HEIGHT_WIDTH + RESET_ROOM,
        |ui| {
            reset_button(
                ui,
                shown.resettable[2],
                tr!("Use the editor's own line height"),
                &mut change.reset[2],
            );
            let labels: Vec<String> = LineHeight::ALL
                .iter()
                .map(|height| height.label().to_owned())
                .collect();
            let current = LineHeight::ALL
                .iter()
                .position(|height| *height == shown.line_height)
                .unwrap_or(1);
            if let Some(picked) =
                kit::menu_picker_fitted(ui, LINE_HEIGHT_WIDTH, &labels, current, true)
                && LineHeight::ALL[picked] != shown.line_height
            {
                change.line_height = Some(LineHeight::ALL[picked]);
            }
        },
    );
    change
}

/// A small "back to the editor's own" button, drawn only for a value a theme sets.
fn reset_button(ui: &mut Ui, shown: bool, tooltip: &str, clicked: &mut bool) {
    if shown && icons::button(ui, Icon::Undo, 22.0, theme::text_secondary(), tooltip).clicked() {
        *clicked = true;
    }
}

/// The size: a number to type and a stepper. Returns the size when it changes. A number that is
/// out of range is clamped, one that is not a number is dropped and the field shows the size again,
/// as it does when Esc leaves the field.
fn size_field(ui: &mut Ui, controls: &mut Controls, salt: &str, size: f32) -> Option<f32> {
    let id = Id::unique(("editor-font-size", salt));
    let mut result = None;
    let stepped = kit::stepper(
        ui,
        id.with("step"),
        size.round() as i64,
        MIN_FONT_SIZE as i64..=MAX_FONT_SIZE as i64,
        1,
    );
    if let Some(next) = stepped {
        controls.size_text = None;
        result = Some(next as f32);
    }
    let focused = ui.memory(|memory| memory.has_focus(id));
    let mut text = match (&controls.size_text, focused) {
        (Some(typed), true) => typed.clone(),
        _ => format_size(size),
    };
    let frame = kit::field_frame(focused).inner_margin(egui::Margin::symmetric(8, 3));
    let response = frame
        .show(ui, |ui| {
            kit::plain_field(ui, id, &mut text, "", kit::size::BODY, kit::REGULAR, 34.0)
        })
        .inner;
    let response = crate::ui::accessibility::label(response, tr!("Font size in points"));
    if response.changed() {
        controls.size_text = Some(text.clone());
    }
    let enter = focused && ui.input(|input| input.key_pressed(Key::Enter));
    if kit::focus::left_by_escape(&response) {
        controls.size_text = None;
    } else if response.lost_focus() || enter {
        if let Some(typed) = controls.size_text.take()
            && let Some(parsed) = parse_size(&typed)
            && (parsed - size).abs() > f32::EPSILON
        {
            result = Some(parsed);
        }
        if enter {
            response.surrender_focus();
        }
    }
    result
}

/// "13", "13.5" or "13 pt", as a size in range; anything else is not a size.
pub(in crate::ui) fn parse_size(text: &str) -> Option<f32> {
    let number = text.trim().trim_end_matches("pt").trim().replace(',', ".");
    number
        .parse::<f32>()
        .ok()
        .filter(|size| size.is_finite())
        .map(clamp_size)
}

pub(in crate::ui) fn format_size(size: f32) -> String {
    if (size - size.round()).abs() < f32::EPSILON {
        format!("{}", size as i32)
    } else {
        format!("{size:.1}")
    }
}

fn typography(ui: &mut Ui, state: &mut PineStudioState, host: &EditorThemeHost, view: &View) {
    // A theme that sets one of these says so, and the field it sets is the theme's to change.
    let set_by = match view.selected {
        ThemeSelection::Custom(id) => view
            .customs
            .iter()
            .find(|custom| custom.theme.id == id)
            .filter(|custom| !custom.theme.typography.is_empty())
            .map(|custom| custom.theme.name.as_str()),
        _ => None,
    };
    let shown = TypographyShown {
        family: view.effective.font_family.as_deref(),
        size: view.effective.font_size,
        line_height: view.effective.line_height,
        resettable: [false; 3],
        status: &view.font,
        fonts: &view.fonts,
        fonts_ready: view.fonts_ready,
    };
    let change = typography_controls(ui, &mut state.controls, "editor", &shown);
    let mut typography = view.typography.clone();
    let mut changed = false;
    if let Some(family) = change.family {
        typography.font_family = family;
        changed = true;
    }
    if let Some(size) = change.size {
        typography.font_size = size;
        changed = true;
    }
    if let Some(height) = change.line_height {
        typography.line_height = height;
        changed = true;
    }
    if changed {
        host.set_typography(typography);
    }
    if let Some(name) = set_by {
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(kit::text(
                tr!(
                    "“{name}” sets some of these itself. Change them under Edit ▸ Typography.",
                    name = name
                ),
                kit::size::CAPTION + 0.5,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
    }
}

// MARK: Customization

fn customization(ui: &mut Ui, state: &mut PineStudioState, host: &EditorThemeHost, view: &View) {
    let custom = matches!(view.selected, ThemeSelection::Custom(_));
    let (title, hint, button) = if custom {
        (
            tr!("Edit this theme"),
            tr!("Change any color it paints, with the editor beside you."),
            tr!("Edit Current Theme"),
        )
    } else {
        (
            tr!("Make your own"),
            tr!(
                "Built-in themes can't be changed. Duplicate & Customize makes a copy that is yours to edit."
            ),
            tr!("Duplicate & Customize"),
        )
    };
    card::card_reserving(ui, Icon::Palette, title, Some(hint), 190.0, |ui| {
        if kit::push_button(
            ui,
            Some(if custom { Icon::Pencil } else { Icon::CopyDoc }),
            button,
            true,
        )
        .clicked()
        {
            apply(TileAction::Customize(view.selected), state, host, view);
        }
    });
}

// MARK: Files

/// Takes the answer of a file dialog that has finished.
fn poll(state: &mut PineStudioState, host: &EditorThemeHost) {
    let Some(flow) = state.flow.take() else {
        return;
    };
    match flow {
        Flow::Import(mut job) => match job.poll() {
            Some(Ok(Some(text))) => {
                state.status = Some(match host.import(&text) {
                    Ok(imported) => {
                        let name = &imported.name;
                        let skipped = imported.skipped.first();
                        let said = match (imported.skipped.len(), skipped) {
                            (0, _) | (_, None) => tr!("Imported “{name}”.", name = name),
                            (1, Some(value)) => tr!(
                                "Imported “{name}”. One value in the file was not usable and was skipped: {value}",
                                name = name,
                                value = value
                            ),
                            (count, Some(value)) => tr_n!(
                                count,
                                "Imported “{name}”. {count} value in the file was not usable and was skipped, such as: {value}",
                                "Imported “{name}”. {count} values in the file were not usable and were skipped, such as: {value}",
                                name = name,
                                value = value
                            ),
                        };
                        (said, false)
                    }
                    Err(error) => (error, true),
                });
            }
            Some(Ok(None)) => {}
            Some(Err(error)) => state.status = Some((error, true)),
            None if job.is_pending() => state.flow = Some(Flow::Import(job)),
            None => {}
        },
        Flow::Export(mut job, name) => match job.poll() {
            Some(Ok(Some(path))) => {
                let file = path
                    .file_name()
                    .map(|file| file.to_string_lossy().into_owned())
                    .unwrap_or(name);
                state.status = Some((tr!("Exported “{file}”.", file = file), false));
            }
            Some(Ok(None)) => {}
            Some(Err(error)) => state.status = Some((error, true)),
            None if job.is_pending() => state.flow = Some(Flow::Export(job, name)),
            None => {}
        },
    }
}

// MARK: Dialogs

fn dialogs(ctx: &egui::Context, state: &mut PineStudioState, host: &EditorThemeHost, view: &View) {
    let Some(dialog) = state.dialog.take() else {
        return;
    };
    state.dialog = match dialog {
        Dialog::Create {
            mut name,
            mut source,
            mut focus,
            mut error,
        } => {
            let sources = create_sources(view);
            let problem = name_problem(host, &name, None);
            match name_dialog(
                ctx,
                "editor-theme-create",
                tr!("Create Editor Theme"),
                tr!("Start from a theme you like, then change what you want."),
                &mut name,
                &mut focus,
                problem.as_deref().or(error.as_deref()),
                tr!("Create Theme"),
                Some((&mut source, &sources)),
            ) {
                Outcome::Confirm => {
                    match host.create(&name, sources[source.min(sources.len() - 1)].1) {
                        Ok(id) => {
                            if let Some(theme) = host.theme(id) {
                                state.mode = Mode::Editing(Box::new(Editing::new(theme)));
                            }
                            None
                        }
                        Err(message) => {
                            error = Some(message);
                            Some(Dialog::Create {
                                name,
                                source,
                                focus,
                                error,
                            })
                        }
                    }
                }
                Outcome::Cancel => None,
                Outcome::Stay => Some(Dialog::Create {
                    name,
                    source,
                    focus,
                    error: None,
                }),
            }
        }
        Dialog::Rename {
            id,
            mut name,
            mut focus,
            mut error,
        } => {
            let problem = name_problem(host, &name, Some(id));
            match name_dialog(
                ctx,
                "editor-theme-rename",
                tr!("Rename Theme"),
                &tr!(
                    "Names are for you: any characters, up to {max} of them.",
                    max = MAX_NAME_CHARS
                ),
                &mut name,
                &mut focus,
                problem.as_deref().or(error.as_deref()),
                tr!("Rename"),
                None,
            ) {
                Outcome::Confirm => match host.rename(id, &name) {
                    Ok(()) => {
                        // The editor's snapshot keeps the old name; the name is not a change to undo.
                        if let Mode::Editing(editing) = &mut state.mode {
                            editing.renamed(&name);
                        }
                        None
                    }
                    Err(message) => {
                        error = Some(message);
                        Some(Dialog::Rename {
                            id,
                            name,
                            focus,
                            error,
                        })
                    }
                },
                Outcome::Cancel => None,
                Outcome::Stay => Some(Dialog::Rename {
                    id,
                    name,
                    focus,
                    error: None,
                }),
            }
        }
        Dialog::Delete(id) => {
            let name = host.theme(id).map(|theme| theme.name).unwrap_or_default();
            let message = if view.selected == ThemeSelection::Custom(id) {
                tr!(
                    "“{name}” will be deleted. The editor goes back to following the app.",
                    name = name
                )
            } else {
                tr!(
                    "“{name}” will be deleted. Nothing else changes.",
                    name = name
                )
            };
            match kit::confirm(
                ctx,
                Id::unique("editor-theme-delete"),
                &kit::Confirm {
                    icon: Icon::Trash,
                    title: tr!("Delete this theme?"),
                    message: &message,
                    destructive: tr!("Delete Theme"),
                },
            ) {
                Some(kit::ConfirmOutcome::Confirmed) => {
                    state.status = host.delete(id).err().map(|error| (error, true));
                    None
                }
                Some(kit::ConfirmOutcome::Cancelled) => None,
                None => Some(Dialog::Delete(id)),
            }
        }
        Dialog::ResetAll(id) => {
            let name = host.theme(id).map(|theme| theme.name).unwrap_or_default();
            let message = tr!(
                "Every color and the typography of “{name}” go back to the theme it started from. Reset Changes will bring them back until you press Done.",
                name = name
            );
            match kit::confirm(
                ctx,
                Id::unique("editor-theme-reset"),
                &kit::Confirm {
                    icon: Icon::Undo,
                    title: tr!("Reset this theme?"),
                    message: &message,
                    destructive: tr!("Reset Theme"),
                },
            ) {
                Some(kit::ConfirmOutcome::Confirmed) => {
                    state.status = host.reset_all(id).err().map(|error| (error, true));
                    None
                }
                Some(kit::ConfirmOutcome::Cancelled) => None,
                None => Some(Dialog::ResetAll(id)),
            }
        }
    };
}

/// The themes a new one can start from, with their names.
fn create_sources(view: &View) -> Vec<(String, ThemeSource)> {
    BuiltInTheme::ALL
        .iter()
        .map(|built_in| (built_in.name().to_owned(), ThemeSource::BuiltIn(*built_in)))
        .chain(view.customs.iter().map(|custom| {
            (
                custom.theme.name.clone(),
                ThemeSource::Custom(custom.theme.id),
            )
        }))
        .collect()
}

/// Why `name` cannot be used, once something has been typed.
fn name_problem(host: &EditorThemeHost, name: &str, renaming: Option<ThemeId>) -> Option<String> {
    (!name.trim().is_empty())
        .then(|| host.name_problem(name, renaming))
        .flatten()
}

/// A small label over a field of a sheet.
fn caption(ui: &mut Ui, text: &str) {
    ui.label(kit::text(
        text,
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        theme::text_secondary(),
    ));
    ui.add_space(6.0);
}

/// A choice from a short list, drawn as the sheet's text fields are (same frame, same height) and
/// as wide as they are, with the choices in a menu under it. Returns the index chosen this frame.
fn field_select(
    ui: &mut Ui,
    id: Id,
    icon: Icon,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    let current = labels.get(selected).copied().unwrap_or_default();
    let shown = kit::field_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            icons::inline(ui, icon, 13.0, theme::text_secondary());
            ui.label(kit::text(
                current,
                kit::size::BODY,
                kit::REGULAR,
                theme::text_primary(),
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                icons::inline(ui, Icon::ChevronUpDown, 12.0, theme::text_secondary());
            });
        });
    });
    let rect = shown.response.rect;
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response =
        crate::ui::accessibility::label(response, tr!("Based on: {current}", current = current));
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            10.0,
            Stroke::new(2.0, theme::with_alpha(theme::text_secondary(), 0.7)),
            StrokeKind::Outside,
        );
    }
    let mut picked = None;
    kit::menu_popup(&response).show(|ui| {
        kit::menu_scope(ui, rect.width() - 16.0);
        for (index, label) in labels.iter().enumerate() {
            let row = kit::menu_row(
                ui,
                kit::MenuRow {
                    current: index == selected,
                    reserve_icon: false,
                    ..kit::MenuRow::new(label)
                },
            );
            if row.clicked() {
                picked = Some(index);
                ui.close();
            }
        }
    });
    picked
}

enum Outcome {
    Confirm,
    Cancel,
    Stay,
}

#[allow(clippy::too_many_arguments)]
fn name_dialog(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    subtitle: &str,
    name: &mut String,
    focus: &mut bool,
    problem: Option<&str>,
    action: &str,
    based_on: Option<(&mut usize, &[(String, ThemeSource)])>,
) -> Outcome {
    let valid = !name.trim().is_empty() && problem.is_none();
    let mut outcome = Outcome::Stay;
    sheet::show(ctx, Id::unique(id), DIALOG_WIDTH, |ui| {
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            sheet::header(ui, Icon::Palette, title, subtitle, theme::accent());
            ui.add_space(20.0);
            caption(ui, tr!("Name"));
            crate::ui::chart::settings::templates::text_field(
                ui,
                Id::unique((id, "name")),
                Icon::Tag,
                name,
                tr!("Theme name"),
                focus,
                MAX_NAME_CHARS,
            );
            if let Some(problem) = problem {
                ui.add_space(8.0);
                ui.label(kit::text(
                    problem,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    kit::ORANGE,
                ));
            }
            if let Some((selected, sources)) = based_on {
                ui.add_space(18.0);
                caption(ui, tr!("Based on"));
                let labels: Vec<&str> = sources.iter().map(|(label, _)| label.as_str()).collect();
                if let Some(picked) = field_select(
                    ui,
                    Id::unique((id, "based-on")),
                    Icon::Palette,
                    &labels,
                    *selected,
                ) {
                    *selected = picked;
                }
            }
            ui.add_space(22.0);
        });
        sheet::footer(ui, |ui| {
            if kit::sheet_button(ui, action, true, valid).clicked() {
                outcome = Outcome::Confirm;
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                outcome = Outcome::Cancel;
            }
        });
    });
    if ctx.input(|input| input.key_pressed(Key::Escape)) {
        outcome = Outcome::Cancel;
    } else if matches!(outcome, Outcome::Stay)
        && valid
        && ctx.input(|input| input.key_pressed(Key::Enter))
    {
        outcome = Outcome::Confirm;
    }
    outcome
}

pub mod font_picker;
#[cfg(test)]
mod tests;
pub mod theme_editor;
