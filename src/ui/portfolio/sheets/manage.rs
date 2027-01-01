//! "Manage Portfolios": rename, reorder, duplicate and delete them.

use crate::i18n::{tr, tr_n};
use crate::model::portfolio::{MAX_NAME_LENGTH, Portfolio, is_duplicate_name, normalize_name};
use crate::ui::chart::picker_kit::{art, widgets};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::sheet;
use crate::ui::kit::sheet_parts::{card_background, pill};
use crate::ui::kit::{self, Confirm, ConfirmOutcome};
use crate::ui::portfolio::empty;
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Sense, Stroke, Vec2};

#[derive(Clone, Debug, PartialEq)]
pub enum ManageAction {
    Rename {
        id: u64,
        name: String,
    },
    Duplicate(u64),
    Delete(u64),
    /// Same meaning as `PortfolioLedger::reorder`: move `from` to sit before `destination`.
    Reorder {
        from: Vec<usize>,
        destination: usize,
    },
    /// "New Portfolio" was pressed; the host opens the create sheet.
    New,
    Done,
}

/// One portfolio's summary line input.
pub struct ManageRow<'a> {
    pub portfolio: &'a Portfolio,
    pub transactions: usize,
    pub assets: usize,
}

pub struct ManageInput<'a> {
    pub rows: &'a [ManageRow<'a>],
    pub current: Option<u64>,
}

#[derive(Default)]
pub struct ManageState {
    /// Name edits in progress, by portfolio id.
    drafts: std::collections::HashMap<u64, String>,
    pending_delete: Option<u64>,
    dragging: Option<usize>,
}

/// A renamed portfolio's new name, or `None` when the draft is blank (put the old one back)
/// or unchanged.
pub fn rename_commit(draft: &str, current: &str) -> Option<String> {
    let cleaned = normalize_name(draft);
    (!cleaned.is_empty() && cleaned != current).then_some(cleaned)
}

pub fn delete_message(transactions: usize) -> String {
    tr_n!(
        transactions,
        "This permanently deletes the portfolio and its {count} transaction. It can't be undone.",
        "This permanently deletes the portfolio and its {count} transactions. It can't be undone."
    )
}

const MANAGE_SIZE: Vec2 = Vec2::new(620.0, 640.0);
/// The footer's hairline, padding and 28 pt buttons.
const MANAGE_FOOTER: f32 = 58.0;
const MANAGE_ROW: f32 = 68.0;
const MANAGE_GAP: f32 = 8.0;
const GRIP_WIDTH: f32 = 30.0;
const CODE_TILE: f32 = 40.0;
const ROW_BUTTON: f32 = 28.0;

pub fn show_manage(
    ctx: &egui::Context,
    state: &mut ManageState,
    input: &ManageInput,
) -> Vec<ManageAction> {
    let mut actions = Vec::new();
    sheet::show(ctx, Id::unique("portfolio-manage"), MANAGE_SIZE.x, |ui| {
        ui.set_height(MANAGE_SIZE.y);
        let top = ui.cursor().top();
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            widgets::header(
                ui,
                art::Scene::Portfolio,
                tr!("Manage Portfolios"),
                &manage_subtitle(input.rows.len()),
            );
        });
        ui.add_space(16.0);
        // `set_height` made the sheet's own rect tall, so measure from the cursor.
        let height = MANAGE_SIZE.y - (ui.cursor().top() - top) - MANAGE_FOOTER - 8.0;
        if input.rows.is_empty() {
            show_empty(ui, height);
        } else {
            show_rows(ui, height, state, input, &mut actions);
        }
        ui.add_space(8.0);
        footer(ui, &mut actions);
    });
    delete_dialog(ctx, state, input, &mut actions);
    // A name being edited has spent its own Esc by now.
    if actions.is_empty()
        && state.pending_delete.is_none()
        && ctx.input(|input| input.key_pressed(egui::Key::Escape))
    {
        actions.push(ManageAction::Done);
    }
    actions
}

fn show_empty(ui: &mut egui::Ui, height: f32) {
    sheet::inset(ui, |ui| {
        let (area, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        card_background(ui, area, None);
        empty::compact(
            ui,
            area,
            empty::Scene::Portfolios,
            tr!("No Portfolios"),
            tr!("Create a portfolio to start tracking investments."),
        );
    });
}

/// The portfolios in a scrolling column, and the one being dragged.
fn show_rows(
    ui: &mut egui::Ui,
    height: f32,
    state: &mut ManageState,
    input: &ManageInput,
    actions: &mut Vec<ManageAction>,
) {
    let mut rects = Vec::with_capacity(input.rows.len());
    let mut dropped = false;
    egui::ScrollArea::vertical()
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            sheet::inset(ui, |ui| {
                ui.spacing_mut().item_spacing.y = MANAGE_GAP;
                // Taken up only after the rows, which draw the one held before this frame.
                let mut taken = None;
                for (index, row) in input.rows.iter().enumerate() {
                    let (rect, grip) = manage_row(ui, state, input, row, index, actions);
                    rects.push(rect);
                    if grip.drag_started() {
                        taken = Some(index);
                    }
                    dropped |= grip.drag_stopped();
                }
                state.dragging = taken.or(state.dragging);
            });
        });
    let Some(source) = state.dragging else {
        return;
    };
    let pointer = ui.input(|input| input.pointer.latest_pos());
    if let Some((destination, y)) = pointer.and_then(|pointer| drop_gap(&rects, pointer)) {
        // Where the row would land: a line in the gap between two rows.
        ui.painter().line_segment(
            [
                egui::pos2(rects[0].left(), y),
                egui::pos2(rects[0].right(), y),
            ],
            Stroke::new(2.0, theme::text_primary()),
        );
        if dropped && destination != source && destination != source + 1 {
            actions.push(ManageAction::Reorder {
                from: vec![source],
                destination,
            });
        }
    }
    if dropped {
        state.dragging = None;
    }
}

/// The gap a row dropped at `pointer` would go into: the index of the row it lands before, and the
/// gap's height. None while the pointer is off the list.
fn drop_gap(rows: &[egui::Rect], pointer: egui::Pos2) -> Option<(usize, f32)> {
    let (first, last) = rows.first().zip(rows.last())?;
    let near = egui::Rect::from_min_max(
        first.min - Vec2::new(12.0, 18.0),
        last.max + Vec2::new(12.0, 18.0),
    );
    if !near.contains(pointer) {
        return None;
    }
    let destination = rows
        .iter()
        .position(|rect| rect.center().y > pointer.y)
        .unwrap_or(rows.len());
    let y = match rows.get(destination) {
        Some(rect) => rect.top() - MANAGE_GAP / 2.0,
        None => last.bottom() + MANAGE_GAP / 2.0,
    };
    Some((destination, y))
}

fn footer(ui: &mut egui::Ui, actions: &mut Vec<ManageAction>) {
    let (mut new, mut done) = (false, false);
    sheet::footer_split(
        ui,
        |ui| {
            let title = tr!("New Portfolio\u{2026}");
            new = kit::footer_button(ui, title, kit::FooterButton::Secondary, true, 0.0).clicked();
        },
        |ui| {
            let title = tr!("Done");
            done = kit::footer_button(ui, title, kit::FooterButton::Primary, true, 90.0).clicked();
        },
    );
    if new {
        actions.push(ManageAction::New);
    }
    if done {
        actions.push(ManageAction::Done);
    }
}

/// "3 portfolios · Drag to reorder, click a name to rename."
pub fn manage_subtitle(count: usize) -> String {
    if count == 0 {
        return tr!("No portfolios yet \u{00B7} Create one to start tracking.").to_owned();
    }
    tr_n!(
        count,
        "{count} portfolio \u{00B7} Drag to reorder, click a name to rename.",
        "{count} portfolios \u{00B7} Drag to reorder, click a name to rename."
    )
}

/// The caption under a portfolio's name: what it holds, without the currency (which has its own
/// tile).
pub fn holdings_line(transactions: usize, assets: usize) -> String {
    format!(
        "{} \u{00B7} {}",
        tr_n!(transactions, "{count} transaction", "{count} transactions"),
        tr_n!(assets, "{count} asset", "{count} assets")
    )
}

/// Whether renaming portfolio `id` to `draft` would clash with another portfolio's name.
pub fn rename_clashes(draft: &str, id: u64, rows: &[ManageRow]) -> bool {
    let others: Vec<String> = rows
        .iter()
        .filter(|row| row.portfolio.id != id)
        .map(|row| row.portfolio.name.clone())
        .collect();
    is_duplicate_name(draft, &others)
}

/// One portfolio as a fixed-height card: a grip, its currency, its editable name over what it
/// holds, then its badges and actions. Returns the card's rect and the grip's response.
fn manage_row(
    ui: &mut egui::Ui,
    state: &mut ManageState,
    input: &ManageInput,
    row: &ManageRow,
    index: usize,
    actions: &mut Vec<ManageAction>,
) -> (egui::Rect, egui::Response) {
    let portfolio = row.portfolio;
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), MANAGE_ROW), Sense::hover());
    let middle = rect.center().y;
    let current = input.current == Some(portfolio.id);
    let moving = state.dragging == Some(index);
    card_background(ui, rect, current.then(|| theme::up().gamma_multiply(0.45)));

    let grip = egui::Rect::from_min_size(rect.min, Vec2::new(GRIP_WIDTH, MANAGE_ROW));
    let grip_response = show_grip(ui, grip, portfolio.id, moving);
    let tile = egui::Rect::from_center_size(
        egui::pos2(grip.right() + CODE_TILE / 2.0, middle),
        Vec2::splat(CODE_TILE),
    );
    paint_currency(ui, tile, portfolio);
    // From the trailing edge in: the two actions, then the badges.
    let buttons = egui::pos2(rect.right() - 12.0, middle);
    let badges = show_buttons(ui, buttons, portfolio.id, state, actions) - 12.0;
    let right = paint_badges(
        ui,
        egui::pos2(badges, middle),
        portfolio.is_archived,
        current,
    );

    // The name, editable in place; the holdings line under it, or why the name is refused.
    let text_left = tile.right() + 14.0;
    let field = egui::Rect::from_min_max(
        egui::pos2(text_left - 8.0, middle - 25.0),
        egui::pos2((right - 4.0).max(text_left + 80.0), middle + 1.0),
    );
    let (caption, color) = if show_name(ui, field, state, input, portfolio, actions) {
        (
            tr!("Another portfolio already has this name").to_owned(),
            theme::down(),
        )
    } else {
        (
            holdings_line(row.transactions, row.assets),
            theme::text_secondary(),
        )
    };
    let caption = kit::galley(
        ui,
        &caption,
        kit::size::CAPTION + 0.5,
        kit::REGULAR,
        color,
        (right - text_left).max(60.0),
    );
    ui.painter().galley(
        egui::pos2(text_left, middle + 6.0),
        caption,
        Color32::PLACEHOLDER,
    );

    if moving {
        ui.painter()
            .rect_filled(rect, 12.0, theme::chrome().gamma_multiply(0.55));
    }
    (rect, grip_response)
}

/// The drag handle: two columns of dots.
fn show_grip(ui: &egui::Ui, grip: egui::Rect, portfolio: u64, moving: bool) -> egui::Response {
    let response = ui
        .interact(
            grip,
            Id::unique(("portfolio-manage-grip", portfolio)),
            Sense::drag(),
        )
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(tr!("Drag to reorder"));
    let color = if response.hovered() || moving {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    for column in [-2.5, 2.5] {
        for line in [-5.0, 0.0, 5.0] {
            let dot = grip.center() + Vec2::new(column, line);
            ui.painter().circle_filled(dot, 1.3, color);
        }
    }
    response
}

/// The base currency on a tile of its own.
fn paint_currency(ui: &egui::Ui, tile: egui::Rect, portfolio: &Portfolio) {
    ui.painter().rect_filled(tile, 10.0, theme::quaternary(1.0));
    let code = kit::galley(
        ui,
        portfolio.base_currency.code(),
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        theme::text_secondary(),
        CODE_TILE,
    );
    ui.painter().galley(
        tile.center() - code.size() / 2.0,
        code,
        Color32::PLACEHOLDER,
    );
}

/// Duplicate and Delete, ending at `right`. Returns their left edge.
fn show_buttons(
    ui: &mut egui::Ui,
    right: egui::Pos2,
    portfolio: u64,
    state: &mut ManageState,
    actions: &mut Vec<ManageAction>,
) -> f32 {
    let area = egui::Rect::from_min_max(
        right - Vec2::new(2.0 * ROW_BUTTON + 4.0, ROW_BUTTON / 2.0),
        right + Vec2::new(0.0, ROW_BUTTON / 2.0),
    );
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut button = |icon: Icon, tip: &str| {
        icons::button(&mut ui, icon, ROW_BUTTON, theme::text_secondary(), tip).clicked()
    };
    if button(Icon::Trash, tr!("Delete portfolio")) {
        state.pending_delete = Some(portfolio);
    }
    if button(Icon::CopyDoc, tr!("Duplicate, including its transactions")) {
        actions.push(ManageAction::Duplicate(portfolio));
    }
    area.left()
}

/// "Viewing" and "Archived", ending at `right`. Returns what is left of the row's right edge.
fn paint_badges(ui: &egui::Ui, right: egui::Pos2, archived: bool, current: bool) -> f32 {
    let mut edge = right.x;
    for (label, tint) in [
        archived.then_some((tr!("Archived"), theme::text_tertiary())),
        current.then_some((tr!("Viewing"), theme::up())),
    ]
    .into_iter()
    .flatten()
    {
        let text = kit::galley(ui, label, kit::size::CAPTION, kit::SEMIBOLD, tint, 200.0);
        let width = text.size().x + 14.0;
        pill(ui, edge - width, right.y, label, tint);
        edge -= width + 6.0;
    }
    edge
}

/// The portfolio's name in a field that shows itself only under the pointer or while it is
/// edited. Returns whether what is typed clashes with another portfolio's name.
fn show_name(
    ui: &mut egui::Ui,
    field: egui::Rect,
    state: &mut ManageState,
    input: &ManageInput,
    portfolio: &Portfolio,
    actions: &mut Vec<ManageAction>,
) -> bool {
    let id = Id::unique(("portfolio-manage-name", portfolio.id));
    let focused = ui.memory(|memory| memory.has_focus(id));
    let draft = state
        .drafts
        .entry(portfolio.id)
        .or_insert_with(|| portfolio.name.clone());
    let clashes = focused && rename_clashes(draft, portfolio.id, input.rows);
    if focused || ui.rect_contains_pointer(field) {
        let color = if clashes {
            theme::down()
        } else if focused {
            theme::text_secondary()
        } else {
            theme::separator()
        };
        ui.painter().rect_filled(field, 7.0, theme::quaternary(0.7));
        ui.painter().rect_stroke(
            field,
            7.0,
            Stroke::new(if focused { 1.5 } else { 1.0 }, color),
            egui::StrokeKind::Inside,
        );
    }
    let mut name_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field.shrink2(Vec2::new(8.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let response = kit::plain_field(
        &mut name_ui,
        id,
        draft,
        tr!("Portfolio name"),
        kit::size::BODY + 1.0,
        kit::SEMIBOLD,
        field.width() - 16.0,
    );
    if draft.chars().count() > MAX_NAME_LENGTH {
        *draft = draft.chars().take(MAX_NAME_LENGTH).collect();
    }
    let left = response.lost_focus() && !kit::focus::left_by_escape(&response);
    let renamed = left
        .then(|| rename_commit(draft, &portfolio.name))
        .flatten()
        .filter(|_| !rename_clashes(draft, portfolio.id, input.rows));
    if let Some(name) = renamed {
        actions.push(ManageAction::Rename {
            id: portfolio.id,
            name,
        });
    } else if response.lost_focus() || !response.has_focus() {
        // Escaped, blank, unchanged or taken: put back. Renamed elsewhere while not editing:
        // followed.
        draft.clone_from(&portfolio.name);
    }
    clashes
}

fn delete_dialog(
    ctx: &egui::Context,
    state: &mut ManageState,
    input: &ManageInput,
    actions: &mut Vec<ManageAction>,
) {
    let Some(id) = state.pending_delete else {
        return;
    };
    let Some(row) = input.rows.iter().find(|row| row.portfolio.id == id) else {
        state.pending_delete = None;
        return;
    };
    let title = tr!("Delete {name}?", name = row.portfolio.name);
    let message = delete_message(row.transactions);
    let result = kit::confirm(
        ctx,
        Id::unique("portfolio-delete"),
        &Confirm {
            icon: Icon::Trash,
            title: &title,
            message: &message,
            destructive: tr!("Delete Portfolio"),
        },
    );
    if result == Some(ConfirmOutcome::Confirmed) {
        actions.push(ManageAction::Delete(id));
    }
    if result.is_some() {
        state.pending_delete = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_commits_only_a_changed_non_blank_name() {
        assert_eq!(rename_commit("  Growth ", "Main"), Some("Growth".into()));
        assert_eq!(rename_commit("Main", "Main"), None);
        assert_eq!(
            rename_commit("   ", "Main"),
            None,
            "a blank name is put back"
        );
        assert_eq!(
            rename_commit(&"y".repeat(60), "Main")
                .unwrap()
                .chars()
                .count(),
            MAX_NAME_LENGTH
        );
    }

    #[test]
    fn deleting_warns_with_the_transaction_count() {
        assert!(delete_message(1).contains("its 1 transaction."));
        assert!(delete_message(5).contains("its 5 transactions."));
        assert!(delete_message(0).contains("0 transactions"));
    }

    #[test]
    fn the_subtitle_and_holdings_line_pluralise() {
        assert_eq!(
            manage_subtitle(1),
            "1 portfolio \u{00B7} Drag to reorder, click a name to rename."
        );
        assert!(manage_subtitle(3).starts_with("3 portfolios"));
        assert!(manage_subtitle(0).starts_with("No portfolios yet"));
        assert_eq!(holdings_line(1, 1), "1 transaction \u{00B7} 1 asset");
        assert_eq!(holdings_line(0, 4), "0 transactions \u{00B7} 4 assets");
    }

    #[test]
    fn a_rename_clashes_with_other_portfolios_only() {
        let main = Portfolio::new(1, "Main", 0);
        let growth = Portfolio::new(2, "Growth", 0);
        let rows = [
            ManageRow {
                portfolio: &main,
                transactions: 0,
                assets: 0,
            },
            ManageRow {
                portfolio: &growth,
                transactions: 0,
                assets: 0,
            },
        ];
        assert!(
            rename_clashes(" growth ", 1, &rows),
            "case and spaces are ignored"
        );
        assert!(
            !rename_clashes("Growth", 2, &rows),
            "its own name is not a clash"
        );
        assert!(!rename_clashes("Savings", 1, &rows));
    }

    #[test]
    fn escape_in_a_name_drops_the_rename_before_the_sheet_closes() {
        use crate::ui::kit::focus::testing::{key, type_into};
        use egui::{Event, Key, Modifiers};
        let portfolio = Portfolio::new(1, "Main".to_owned(), 0);
        let rows = [ManageRow {
            portfolio: &portfolio,
            transactions: 0,
            assets: 0,
        }];
        let input = ManageInput {
            rows: &rows,
            current: Some(1),
        };
        let ctx = egui::Context::default();
        let mut state = ManageState::default();
        let mut frame = |events: Vec<Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 780.0),
                )),
                events,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(raw, |ui| {
                actions = show_manage(ui.ctx(), &mut state, &input)
            });
            output.textures_delta.clear();
            actions
        };
        let edit = Id::unique(("portfolio-manage-name", 1_u64));
        let press = |pressed| vec![key(pressed, Modifiers::NONE)];

        type_into(&ctx, edit, Some("Other"), |events| {
            frame(events);
        });
        assert!(
            frame(press(Key::Escape)).is_empty(),
            "no rename, and the sheet stays"
        );
        assert!(
            frame(Vec::new()).is_empty(),
            "nothing on the second frame either"
        );
        assert!(matches!(
            frame(press(Key::Escape)).as_slice(),
            [ManageAction::Done]
        ));

        type_into(&ctx, edit, Some("Other"), |events| {
            frame(events);
        });
        let kept = frame(press(Key::Enter));
        assert!(
            matches!(kept.as_slice(), [ManageAction::Rename { id: 1, name }] if name == "Other")
        );
    }
}
