//! Settings ▸ Appearance ▸ Theme: the app's theme, picked from small pictures of the app in each.
//! "System" follows the Mac with a theme for each of its appearances; a built-in or your own is
//! worn always. A theme can be copied and its colours edited; everything takes effect as it is
//! changed, in every window (see [`AppThemeHost`]).
//!
//! The section works on the host directly, as the Pine Studio page does on its own.

use crate::host::app_theme::{AppThemeHost, View};
use crate::host::editor_theme::{FileRead, FileSave};
use crate::i18n::{tr, tr_n};
use crate::model::app_theme::{AppBuiltIn, AppColor, AppPalette, AppThemeRef, CustomTheme};
use crate::model::editor_theme::{MAX_NAME_CHARS, Rgba, ThemeId};
use crate::ui::icons::Icon;
use crate::ui::settings::card;
use crate::ui::settings::theme_parts::{
    self, MINIATURE_RADIUS, Outcome, menu_row, name_dialog, tile_row,
};
use crate::ui::settings::window::{SettingsSection, page_shell, section, status_message};
use crate::ui::theme::AppTheme;
use crate::ui::{kit, theme};
use editor::Editing;
use eframe::egui::{self, Color32, CornerRadius, Id, Rect, Stroke, Ui, Vec2, pos2, vec2};

/// Width of the two "which theme" pull-downs under "System".
const SLOT_PICKER_WIDTH: f32 = 200.0;

/// A sheet over the page.
enum Dialog {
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

#[derive(Default)]
pub struct State {
    editing: Option<Box<Editing>>,
    dialog: Option<Dialog>,
    flow: Option<Flow>,
    /// What the last import, export or refused change said, and whether it is a failure.
    status: Option<(String, bool)>,
}

impl State {
    /// Back to the themes, when the page is left.
    pub fn leave(&mut self) {
        self.editing = None;
        self.dialog = None;
    }
}

/// The Appearance page: the theme section and, under it, `rest`. While a theme is being edited
/// its colour editor takes the whole page.
pub fn page(
    ui: &mut Ui,
    section_of: SettingsSection,
    state: &mut State,
    host: &AppThemeHost,
    rest: impl FnOnce(&mut Ui),
) {
    let ctx = ui.ctx().clone();
    poll(state, host);
    let view = host.view();
    // A theme that was deleted from under the editor (an iCloud change) ends it.
    if let Some(editing) = &state.editing
        && !view.customs.iter().any(|custom| custom.id == editing.id)
    {
        state.editing = None;
    }
    match &mut state.editing {
        Some(editing) => {
            if editor::show(ui, editing, &mut state.dialog, host, &view) {
                state.editing = None;
            }
        }
        None => page_shell(
            ui,
            section_of,
            tr!("Choose how DegenView looks across every window and chart."),
            |ui| {
                themes(ui, state, host, &view);
                ui.add_space(22.0);
                rest(ui);
            },
        ),
    }
    dialogs(&ctx, state, host, &view);
}

/// One theme as a tile. `None` is "System".
struct Tile<'a> {
    theme: Option<AppThemeRef>,
    name: String,
    caption: String,
    /// The palettes drawn in it: one, or the light one then the dark one for "System".
    palettes: Vec<AppPalette>,
    custom: Option<&'a CustomTheme>,
}

fn tiles(view: &View) -> Vec<Tile<'_>> {
    let palette_of = |theme: AppThemeRef| match theme {
        AppThemeRef::BuiltIn(built_in) => built_in.palette(),
        AppThemeRef::Custom(id) => view
            .customs
            .iter()
            .find(|custom| custom.id == id)
            .map_or_else(|| AppBuiltIn::Dark.palette(), CustomTheme::palette),
    };
    let mut tiles = vec![Tile {
        theme: None,
        name: AppTheme::System.title().to_owned(),
        caption: tr!("Automatic").to_owned(),
        palettes: vec![palette_of(view.light), palette_of(view.dark)],
        custom: None,
    }];
    tiles.extend(AppBuiltIn::ALL.into_iter().map(|built_in| Tile {
        theme: Some(AppThemeRef::BuiltIn(built_in)),
        name: built_in.name().to_owned(),
        caption: tr!("Built-in").to_owned(),
        palettes: vec![built_in.palette()],
        custom: None,
    }));
    tiles.extend(view.customs.iter().map(|custom| Tile {
        theme: Some(AppThemeRef::Custom(custom.id)),
        name: custom.name.clone(),
        caption: match custom.override_count() {
            0 => tr!("Custom").to_owned(),
            count => tr_n!(count, "Custom · {count} change", "Custom · {count} changes"),
        },
        palettes: vec![custom.palette()],
        custom: Some(custom),
    }));
    tiles
}

/// The theme whose tile is marked: `None` for "System".
fn selected(view: &View) -> Option<AppThemeRef> {
    match view.mode {
        AppTheme::System => None,
        AppTheme::Light => Some(view.light),
        AppTheme::Dark => Some(view.dark),
    }
}

/// What a tile or a button asked for.
enum Action {
    Select(Option<AppThemeRef>),
    Edit(ThemeId),
    Duplicate(AppThemeRef),
    Customize(AppThemeRef),
    Rename(ThemeId),
    Export(AppThemeRef),
    Delete(ThemeId),
}

fn themes(ui: &mut Ui, state: &mut State, host: &AppThemeHost, view: &View) {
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
        tr!("Theme"),
        Some(crate::platform::system_theme_hint()),
        |ui| {
            if let Some(action) = theme_row(ui, view) {
                apply(action, state, host);
            }
            if view.mode == AppTheme::System {
                ui.add_space(12.0);
                slots(ui, host, view);
            }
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
}

fn theme_row(ui: &mut Ui, view: &View) -> Option<Action> {
    let tiles = tiles(view);
    let ids: Vec<Id> = tiles
        .iter()
        .map(|tile| {
            Id::unique((
                "app-theme-tile",
                tile.theme.map(AppThemeRef::as_text).unwrap_or_default(),
            ))
        })
        .collect();
    let selected = selected(view);
    let worn = tiles
        .iter()
        .position(|tile| tile.theme == selected)
        .unwrap_or(0);
    tile_row(
        ui,
        Id::unique("app-theme-row"),
        &ids,
        worn,
        |ui, rect, index| {
            let tile = &tiles[index];
            draw_tile(ui, rect, tile, tile.theme == selected, ids[index])
        },
    )
}

fn draw_tile(ui: &mut Ui, rect: Rect, tile: &Tile, selected: bool, id: Id) -> Option<Action> {
    let custom_rows = [
        tr!("Edit…"),
        tr!("Duplicate"),
        tr!("Rename…"),
        tr!("Export…"),
        tr!("Delete…"),
    ];
    let built_in_rows = [tr!("Duplicate & Customize"), tr!("Export…")];
    let face = theme_parts::Tile {
        id,
        name: &tile.name,
        caption: &tile.caption,
        label: tr!("{theme} theme", theme = tile.name),
        selected,
        menu_rows: match (tile.theme, tile.custom) {
            (None, _) => &[],
            (_, Some(_)) => &custom_rows,
            (_, None) => &built_in_rows,
        },
    };
    let (clicked, action) = theme_parts::tile(
        ui,
        rect,
        &face,
        |painter, preview| match tile.palettes.as_slice() {
            [one] => miniature(painter, preview, one),
            [light, dark] => {
                let (left, right) = preview.split_left_right_at_fraction(0.5);
                miniature(&painter.with_clip_rect(left), preview, light);
                miniature(&painter.with_clip_rect(right), preview, dark);
            }
            _ => {}
        },
        |ui| tile_menu(ui, tile),
    );
    action.or(clicked.then_some(Action::Select(tile.theme)))
}

fn tile_menu(ui: &mut Ui, tile: &Tile) -> Option<Action> {
    let theme = tile.theme?;
    let mut action = None;
    match tile.custom {
        Some(custom) => {
            let id = custom.id;
            if menu_row(ui, Icon::Pencil, tr!("Edit…"), false) {
                action = Some(Action::Edit(id));
            }
            if menu_row(ui, Icon::CopyDoc, tr!("Duplicate"), false) {
                action = Some(Action::Duplicate(theme));
            }
            if menu_row(ui, Icon::TextFormat, tr!("Rename…"), false) {
                action = Some(Action::Rename(id));
            }
            if menu_row(ui, Icon::Download, tr!("Export…"), false) {
                action = Some(Action::Export(theme));
            }
            kit::menu_separator(ui);
            if menu_row(ui, Icon::Trash, tr!("Delete…"), true) {
                action = Some(Action::Delete(id));
            }
        }
        None => {
            if menu_row(ui, Icon::Palette, tr!("Duplicate & Customize"), false) {
                action = Some(Action::Customize(theme));
            }
            if menu_row(ui, Icon::Download, tr!("Export…"), false) {
                action = Some(Action::Export(theme));
            }
        }
    }
    action
}

/// The theme of each of the Mac's appearances, under "System".
fn slots(ui: &mut Ui, host: &AppThemeHost, view: &View) {
    for light in [true, false] {
        // Only themes of that appearance fit it.
        let choices: Vec<(String, AppThemeRef)> = sources(view)
            .into_iter()
            .filter(|(_, theme)| is_light(view, *theme) == light)
            .collect();
        let labels: Vec<String> = choices.iter().map(|(name, _)| name.clone()).collect();
        let worn = view.worn(light);
        let selected = choices
            .iter()
            .position(|(_, theme)| *theme == worn)
            .unwrap_or(0);
        let (icon, title) = if light {
            (Icon::SunMaxFill, tr!("Light appearance"))
        } else {
            (Icon::MoonFill, tr!("Dark appearance"))
        };
        ui.push_id(("app-theme-slot", light), |ui| {
            card::card_reserving(ui, icon, title, None, SLOT_PICKER_WIDTH, |ui| {
                if let Some(index) =
                    kit::menu_picker(ui, SLOT_PICKER_WIDTH, &labels, selected, true)
                {
                    host.set_slot(light, choices[index].1);
                }
            });
        });
        if light {
            ui.add_space(8.0);
        }
    }
}

fn is_light(view: &View, theme: AppThemeRef) -> bool {
    match theme {
        AppThemeRef::BuiltIn(built_in) => built_in.is_light(),
        AppThemeRef::Custom(id) => view
            .customs
            .iter()
            .any(|custom| custom.id == id && custom.is_light()),
    }
}

/// The themes there are, with their names: what a slot can wear and a new theme can start from.
fn sources(view: &View) -> Vec<(String, AppThemeRef)> {
    AppBuiltIn::ALL
        .into_iter()
        .map(|built_in| (built_in.name().to_owned(), AppThemeRef::BuiltIn(built_in)))
        .chain(
            view.customs
                .iter()
                .map(|custom| (custom.name.clone(), AppThemeRef::Custom(custom.id))),
        )
        .collect()
}

/// Carries out what a tile or a button asked for.
fn apply(action: Action, state: &mut State, host: &AppThemeHost) {
    state.status = None;
    match action {
        Action::Select(None) => host.set_mode(AppTheme::System),
        Action::Select(Some(theme)) => host.select(theme),
        Action::Edit(id) => {
            host.preview(AppThemeRef::Custom(id));
            edit(state, host, id);
        }
        Action::Customize(source) => match host.duplicate(source) {
            Ok(id) => edit(state, host, id),
            Err(error) => state.status = Some((error.to_string(), true)),
        },
        Action::Duplicate(source) => {
            state.status = host
                .duplicate(source)
                .err()
                .map(|error| (error.to_string(), true));
        }
        Action::Rename(id) => {
            let name = host.theme(id).map(|theme| theme.name).unwrap_or_default();
            state.dialog = Some(Dialog::Rename {
                id,
                name,
                focus: true,
                error: None,
            });
        }
        Action::Export(source) => match host.save_file(source) {
            Ok((stem, job)) => state.flow = Some(Flow::Export(job, stem)),
            Err(error) => state.status = Some((error.to_string(), true)),
        },
        Action::Delete(id) => state.dialog = Some(Dialog::Delete(id)),
    }
}

fn edit(state: &mut State, host: &AppThemeHost, id: ThemeId) {
    if let Some(theme) = host.theme(id) {
        state.editing = Some(Box::new(Editing::new(theme, &host.view())));
    }
}

/// A miniature of the app in `palette`: the tab strip, a chart with its grid and candles, and a
/// side panel with a list.
pub(in crate::ui) fn miniature(painter: &egui::Painter, rect: Rect, palette: &AppPalette) {
    let color = |key: AppColor| {
        let Rgba { r, g, b, a } = palette.get(key);
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    let radius = MINIATURE_RADIUS as u8;
    painter.rect_filled(rect, MINIATURE_RADIUS, color(AppColor::Background));
    let strip = Rect::from_min_size(rect.min, vec2(rect.width(), 12.0));
    painter.rect_filled(
        strip,
        CornerRadius {
            nw: radius,
            ne: radius,
            sw: 0,
            se: 0,
        },
        color(AppColor::TabStrip),
    );
    painter.rect_filled(
        Rect::from_min_size(strip.min + vec2(5.0, 3.0), vec2(34.0, 9.0)),
        3.0,
        color(AppColor::Background),
    );
    painter.rect_filled(
        Rect::from_min_size(strip.min + vec2(9.0, 6.0), vec2(22.0, 3.0)),
        1.5,
        color(AppColor::TextPrimary),
    );

    let body = Rect::from_min_max(
        pos2(rect.left() + 4.0, strip.bottom() + 4.0),
        rect.max - Vec2::splat(4.0),
    );
    let panel_width = (body.width() * 0.3).floor();
    let chart = Rect::from_min_max(
        body.min,
        pos2(body.right() - panel_width - 4.0, body.bottom()),
    );
    painter.rect_filled(chart, 3.0, color(AppColor::ChartBackground));
    for fraction in [0.33, 0.66] {
        painter.hline(
            chart.x_range(),
            chart.top() + chart.height() * fraction,
            Stroke::new(1.0, color(AppColor::ChartGrid)),
        );
    }
    // Candles: how far down the chart each begins, its height, and whether it rose.
    let candles = [
        (0.55, 0.25, false),
        (0.45, 0.28, true),
        (0.34, 0.2, true),
        (0.4, 0.22, false),
        (0.28, 0.3, true),
        (0.2, 0.2, true),
        (0.26, 0.24, false),
        (0.14, 0.3, true),
    ];
    let step = (chart.width() - 16.0) / candles.len() as f32;
    for (index, (top, height, rose)) in candles.into_iter().enumerate() {
        let ink = color(if rose {
            AppColor::CandleUp
        } else {
            AppColor::CandleDown
        });
        let x = chart.left() + 4.0 + (index as f32 + 0.5) * step;
        let body_top = chart.top() + chart.height() * top;
        let body_height = chart.height() * height;
        painter.vline(
            x,
            body_top - 3.0..=body_top + body_height + 3.0,
            Stroke::new(1.0, ink),
        );
        painter.rect_filled(
            Rect::from_min_size(
                pos2(x - step * 0.3, body_top),
                vec2(step * 0.6, body_height),
            ),
            0.5,
            ink,
        );
    }
    for fraction in [0.2, 0.5, 0.8] {
        painter.rect_filled(
            Rect::from_min_size(
                pos2(chart.right() - 7.0, chart.top() + chart.height() * fraction),
                vec2(5.0, 2.0),
            ),
            1.0,
            color(AppColor::ChartText),
        );
    }

    let panel = Rect::from_min_max(pos2(chart.right() + 4.0, body.top()), body.max);
    painter.rect_filled(panel, 3.0, color(AppColor::Surface));
    let rows = [AppColor::Up, AppColor::Down, AppColor::Up, AppColor::Accent];
    let row = panel.height() / rows.len() as f32;
    for (index, mark) in rows.into_iter().enumerate() {
        let top = panel.top() + index as f32 * row;
        if index == 0 {
            painter.rect_filled(
                Rect::from_min_size(pos2(panel.left(), top), vec2(panel.width(), row)),
                2.0,
                color(AppColor::SurfaceSelected),
            );
        }
        let y = top + row / 2.0 - 1.5;
        painter.rect_filled(
            Rect::from_min_size(pos2(panel.left() + 4.0, y), vec2(panel.width() * 0.42, 3.0)),
            1.5,
            color(if index < 2 {
                AppColor::TextPrimary
            } else {
                AppColor::TextSecondary
            }),
        );
        painter.rect_filled(
            Rect::from_min_size(
                pos2(panel.right() - 4.0 - panel.width() * 0.24, y),
                vec2(panel.width() * 0.24, 3.0),
            ),
            1.5,
            color(mark),
        );
    }
    painter.rect_stroke(
        rect,
        MINIATURE_RADIUS,
        Stroke::new(1.0, theme::separator()),
        egui::StrokeKind::Inside,
    );
}

// MARK: Files

fn poll(state: &mut State, host: &AppThemeHost) {
    let Some(flow) = state.flow.take() else {
        return;
    };
    match flow {
        Flow::Import(mut job) => match job.poll() {
            Some(Ok(Some(text))) => {
                state.status = Some(match host.import(&text) {
                    Ok(imported) => {
                        let name = &imported.name;
                        (
                            theme_parts::imported_message(name, &imported.skipped),
                            false,
                        )
                    }
                    Err(error) => (error.to_string(), true),
                });
            }
            Some(Ok(None)) => {}
            Some(Err(error)) => state.status = Some((error.to_string(), true)),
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
            Some(Err(error)) => state.status = Some((error.to_string(), true)),
            None if job.is_pending() => state.flow = Some(Flow::Export(job, name)),
            None => {}
        },
    }
}

// MARK: Dialogs

/// Why `name` cannot be used, once something has been typed.
fn name_problem(host: &AppThemeHost, name: &str, renaming: Option<ThemeId>) -> Option<String> {
    (!name.trim().is_empty())
        .then(|| host.name_problem(name, renaming))
        .flatten()
}

fn dialogs(ctx: &egui::Context, state: &mut State, host: &AppThemeHost, view: &View) {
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
            let sources = sources(view);
            let names: Vec<&str> = sources.iter().map(|(name, _)| name.as_str()).collect();
            let problem = name_problem(host, &name, None);
            match name_dialog(
                ctx,
                "app-theme-create",
                tr!("Create Theme"),
                tr!("Start from a theme you like, then change what you want."),
                &mut name,
                &mut focus,
                problem.as_deref().or(error.as_deref()),
                tr!("Create Theme"),
                Some((&mut source, &names)),
            ) {
                Outcome::Confirm => {
                    match host.create(&name, sources[source.min(sources.len() - 1)].1) {
                        Ok(id) => {
                            edit(state, host, id);
                            None
                        }
                        Err(refused) => {
                            error = Some(refused.to_string());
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
                "app-theme-rename",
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
                        if let (Some(editing), Some(theme)) = (&mut state.editing, host.theme(id)) {
                            editing.renamed(&theme.name);
                        }
                        None
                    }
                    Err(refused) => {
                        error = Some(refused.to_string());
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
            let worn = AppThemeRef::Custom(id);
            let message = if view.light == worn || view.dark == worn {
                tr!(
                    "“{name}” will be deleted. The built-in theme takes its place.",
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
                Id::unique("app-theme-delete"),
                &kit::Confirm {
                    icon: Icon::Trash,
                    title: tr!("Delete this theme?"),
                    message: &message,
                    destructive: tr!("Delete Theme"),
                },
            ) {
                Some(kit::ConfirmOutcome::Confirmed) => {
                    state.status = host.delete(id).err().map(|error| (error.to_string(), true));
                    None
                }
                Some(kit::ConfirmOutcome::Cancelled) => None,
                None => Some(Dialog::Delete(id)),
            }
        }
        Dialog::ResetAll(id) => {
            let name = host.theme(id).map(|theme| theme.name).unwrap_or_default();
            let message = tr!(
                "Every color of “{name}” goes back to the theme it started from. Reset Changes will bring them back until you leave the editor.",
                name = name
            );
            match kit::confirm(
                ctx,
                Id::unique("app-theme-reset"),
                &kit::Confirm {
                    icon: Icon::Undo,
                    title: tr!("Reset this theme?"),
                    message: &message,
                    destructive: tr!("Reset Theme"),
                },
            ) {
                Some(kit::ConfirmOutcome::Confirmed) => {
                    state.status = host
                        .reset_all(id)
                        .err()
                        .map(|error| (error.to_string(), true));
                    None
                }
                Some(kit::ConfirmOutcome::Cancelled) => None,
                None => Some(Dialog::ResetAll(id)),
            }
        }
    };
}

mod editor;
#[cfg(test)]
mod tests;
