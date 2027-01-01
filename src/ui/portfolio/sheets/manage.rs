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
        } else {
            let mut rects = Vec::with_capacity(input.rows.len());
            let mut drag_started = None;
            let mut drag_stopped = false;
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    sheet::inset(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = MANAGE_GAP;
                        for (index, row) in input.rows.iter().enumerate() {
                            let (rect, started, stopped) =
                                manage_row(ui, state, input, row, index, &mut actions);
                            rects.push(rect);
                            if started {
                                drag_started = Some(index);
                            }
                            drag_stopped |= stopped;
                        }
                    });
                });
            if let Some(index) = drag_started {
                state.dragging = Some(index);
            }
            if let Some(source) = state.dragging {
                let destination = ui
                    .input(|input| input.pointer.latest_pos())
                    .filter(|pointer| {
                        rects
                            .first()
                            .zip(rects.last())
                            .is_some_and(|(first, last)| {
                                pointer.x >= first.left() - 12.0
                                    && pointer.x <= first.right() + 12.0
                                    && pointer.y >= first.top() - 18.0
                                    && pointer.y <= last.bottom() + 18.0
                            })
                    })
                    .map(|pointer| {
                        rects
                            .iter()
                            .position(|rect| rect.center().y > pointer.y)
                            .unwrap_or(rects.len())
                    });
                if let Some(destination) = destination {
                    // Where the row would land: a line in the gap between two rows.
                    let y = match rects.get(destination) {
                        Some(rect) => rect.top() - MANAGE_GAP / 2.0,
                        None => rects.last().map_or(0.0, |rect| rect.bottom()) + MANAGE_GAP / 2.0,
                    };
                    if let Some(first) = rects.first() {
                        ui.painter().line_segment(
                            [
                                egui::Pos2::new(first.left(), y),
                                egui::Pos2::new(first.right(), y),
                            ],
                            egui::Stroke::new(2.0, theme::text_primary()),
                        );
                    }
                    if drag_stopped && destination != source && destination != source + 1 {
                        actions.push(ManageAction::Reorder {
                            from: vec![source],
                            destination,
                        });
                    }
                }
                if drag_stopped {
                    state.dragging = None;
                }
            }
        }
        ui.add_space(8.0);
        let (mut new, mut done) = (false, false);
        sheet::footer_split(
            ui,
            |ui| {
                if kit::footer_button(
                    ui,
                    tr!("New Portfolio\u{2026}"),
                    kit::FooterButton::Secondary,
                    true,
                    0.0,
                )
                .clicked()
                {
                    new = true;
                }
            },
            |ui| {
                if kit::footer_button(ui, tr!("Done"), kit::FooterButton::Primary, true, 90.0)
                    .clicked()
                {
                    done = true;
                }
            },
        );
        if new {
            actions.push(ManageAction::New);
        }
        if done {
            actions.push(ManageAction::Done);
        }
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
/// holds, then its badges and actions. Returns the card's rect and whether a drag started or
/// stopped on its grip.
fn manage_row(
    ui: &mut egui::Ui,
    state: &mut ManageState,
    input: &ManageInput,
    row: &ManageRow,
    index: usize,
    actions: &mut Vec<ManageAction>,
) -> (egui::Rect, bool, bool) {
    let portfolio = row.portfolio;
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), MANAGE_ROW), Sense::hover());
    let middle = rect.center().y;
    let primary = theme::text_primary();
    let secondary = theme::text_secondary();
    let current = input.current == Some(portfolio.id);
    let moving = state.dragging == Some(index);
    card_background(ui, rect, current.then(|| theme::up().gamma_multiply(0.45)));

    // The grip: two columns of dots, the drag handle.
    let grip = egui::Rect::from_min_size(rect.min, Vec2::new(GRIP_WIDTH, MANAGE_ROW));
    let grip_response = ui
        .interact(
            grip,
            Id::unique(("portfolio-manage-grip", portfolio.id)),
            Sense::drag(),
        )
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(tr!("Drag to reorder"));
    let grip_color = if grip_response.hovered() || moving {
        primary
    } else {
        theme::text_tertiary()
    };
    for column in [-2.5, 2.5] {
        for line in [-5.0, 0.0, 5.0] {
            ui.painter().circle_filled(
                egui::pos2(grip.center().x + column, middle + line),
                1.3,
                grip_color,
            );
        }
    }

    // The base currency on a tile of its own.
    let tile = egui::Rect::from_center_size(
        egui::pos2(rect.left() + GRIP_WIDTH + CODE_TILE / 2.0, middle),
        Vec2::splat(CODE_TILE),
    );
    ui.painter().rect_filled(tile, 10.0, theme::quaternary(1.0));
    let code = kit::galley(
        ui,
        portfolio.base_currency.code(),
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        secondary,
        CODE_TILE,
    );
    ui.painter().galley(
        tile.center() - code.size() / 2.0,
        code,
        Color32::PLACEHOLDER,
    );

    // From the trailing edge in: the two actions, then the badges.
    let mut right = rect.right() - 12.0;
    let buttons = egui::Rect::from_min_max(
        egui::pos2(right - 2.0 * ROW_BUTTON - 4.0, middle - ROW_BUTTON / 2.0),
        egui::pos2(right, middle + ROW_BUTTON / 2.0),
    );
    let mut button_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(buttons)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    button_ui.spacing_mut().item_spacing.x = 4.0;
    if icons::button(
        &mut button_ui,
        Icon::Trash,
        ROW_BUTTON,
        secondary,
        tr!("Delete portfolio"),
    )
    .clicked()
    {
        state.pending_delete = Some(portfolio.id);
    }
    if icons::button(
        &mut button_ui,
        Icon::CopyDoc,
        ROW_BUTTON,
        secondary,
        tr!("Duplicate, including its transactions"),
    )
    .clicked()
    {
        actions.push(ManageAction::Duplicate(portfolio.id));
    }
    right = buttons.left() - 12.0;
    for (label, tint) in [
        portfolio
            .is_archived
            .then_some((tr!("Archived"), theme::text_tertiary())),
        current.then_some((tr!("Viewing"), theme::up())),
    ]
    .into_iter()
    .flatten()
    {
        let width = kit::galley(ui, label, kit::size::CAPTION, kit::SEMIBOLD, tint, 200.0)
            .size()
            .x
            + 14.0;
        pill(ui, right - width, middle, label, tint);
        right -= width + 6.0;
    }

    // The name, editable in place; the holdings line under it, or why the name is refused.
    let text_left = tile.right() + 14.0;
    let field = egui::Rect::from_min_max(
        egui::pos2(text_left - 8.0, middle - 25.0),
        egui::pos2((right - 4.0).max(text_left + 80.0), middle + 1.0),
    );
    let name_id = Id::unique(("portfolio-manage-name", portfolio.id));
    let focused = ui.memory(|memory| memory.has_focus(name_id));
    let draft = state
        .drafts
        .entry(portfolio.id)
        .or_insert_with(|| portfolio.name.clone());
    let clashes = focused && rename_clashes(draft, portfolio.id, input.rows);
    if focused || ui.rect_contains_pointer(field) {
        ui.painter().rect_filled(field, 7.0, theme::quaternary(0.7));
        ui.painter().rect_stroke(
            field,
            7.0,
            Stroke::new(
                if focused { 1.5 } else { 1.0 },
                if clashes {
                    theme::down()
                } else if focused {
                    secondary
                } else {
                    theme::separator()
                },
            ),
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
        name_id,
        draft,
        tr!("Portfolio name"),
        kit::size::BODY + 1.0,
        kit::SEMIBOLD,
        field.width() - 16.0,
    );
    if draft.chars().count() > MAX_NAME_LENGTH {
        *draft = draft.chars().take(MAX_NAME_LENGTH).collect();
    }
    if kit::focus::left_by_escape(&response) {
        *draft = portfolio.name.clone();
    } else if response.lost_focus() {
        match rename_commit(draft, &portfolio.name) {
            Some(_) if rename_clashes(draft, portfolio.id, input.rows) => {
                *draft = portfolio.name.clone();
            }
            Some(name) => actions.push(ManageAction::Rename {
                id: portfolio.id,
                name,
            }),
            // A blank or unchanged name is put back.
            None => *draft = portfolio.name.clone(),
        }
    } else if !response.has_focus() && *draft != portfolio.name {
        // Renamed elsewhere while not editing: follow it.
        *draft = portfolio.name.clone();
    }
    let (caption, caption_color) = if clashes {
        (
            tr!("Another portfolio already has this name").to_owned(),
            theme::down(),
        )
    } else {
        (holdings_line(row.transactions, row.assets), secondary)
    };
    let caption = kit::galley(
        ui,
        &caption,
        kit::size::CAPTION + 0.5,
        kit::REGULAR,
        caption_color,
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
    (
        rect,
        grip_response.drag_started(),
        grip_response.drag_stopped(),
    )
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
