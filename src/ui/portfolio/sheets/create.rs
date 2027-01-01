//! "New Portfolio": a name and a base currency.

use crate::i18n::tr;
use crate::model::portfolio::format::PORTFOLIO_CURRENCIES;
use crate::model::portfolio::{
    MAX_NAME_LENGTH, PortfolioCurrency, is_duplicate_name, is_valid_name, normalize_name,
};
use crate::ui::chart::picker_kit::{art, widgets};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, sheet};
use crate::ui::theme;
use eframe::egui::{self, Align2, Color32, Id, Sense, Vec2};

#[derive(Clone, Debug, PartialEq)]
pub enum CreateOutcome {
    Create {
        name: String,
        currency: PortfolioCurrency,
    },
    Cancel,
}

pub struct CreateState {
    pub name: String,
    pub currency: PortfolioCurrency,
    focus: bool,
}

impl Default for CreateState {
    fn default() -> Self {
        Self {
            name: String::new(),
            currency: PortfolioCurrency::Usd,
            focus: true,
        }
    }
}

impl CreateState {
    pub fn is_valid(&self) -> bool {
        is_valid_name(&self.name)
    }

    pub fn is_duplicate(&self, existing: &[String]) -> bool {
        is_duplicate_name(&self.name, existing)
    }

    /// The name is cut to the limit as it is typed.
    pub fn clamp_name(&mut self) {
        if self.name.chars().count() > MAX_NAME_LENGTH {
            self.name = self.name.chars().take(MAX_NAME_LENGTH).collect();
        }
    }

    /// `outcome`, but nothing when the name is already taken (the ledger would refuse it).
    pub fn outcome_unless(&self, duplicate: bool) -> Option<CreateOutcome> {
        if duplicate { None } else { self.outcome() }
    }

    pub fn outcome(&self) -> Option<CreateOutcome> {
        self.is_valid().then(|| CreateOutcome::Create {
            name: normalize_name(&self.name),
            currency: self.currency,
        })
    }
}

/// Space between a section's label and its control.
const LABEL_GAP: f32 = 8.0;
/// Gap between the currency tiles, across and down.
const TILE_GAP: f32 = 8.0;
const TILE_HEIGHT: f32 = 48.0;
/// The line under the name field is always this tall, so the sheet does not resize when the
/// duplicate-name warning comes and goes.
const STATUS_HEIGHT: f32 = 16.0;

fn section_label(ui: &mut egui::Ui, title: &str) {
    ui.label(kit::text(
        title,
        kit::size::SUBHEADLINE + 1.0,
        kit::MEDIUM,
        theme::text_primary(),
    ));
    ui.add_space(LABEL_GAP);
}

pub fn show_create(
    ctx: &egui::Context,
    state: &mut CreateState,
    existing_names: &[String],
) -> Option<CreateOutcome> {
    let mut outcome = None;
    sheet::show(ctx, Id::unique("portfolio-create"), 480.0, |ui| {
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            widgets::header(
                ui,
                art::Scene::Portfolio,
                tr!("New Portfolio"),
                tr!("Group transactions and track them together."),
            );
            ui.add_space(24.0);
            section_label(ui, tr!("Name"));
            let id = Id::unique("portfolio-create-name");
            let focused = ui.memory(|memory| memory.has_focus(id));
            let response = kit::field_frame(focused)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        icons::inline(ui, Icon::Briefcase, 13.0, theme::text_secondary());
                        let width = ui.available_width();
                        kit::plain_field(
                            ui,
                            id,
                            &mut state.name,
                            tr!("e.g. Long-term holds"),
                            kit::size::BODY,
                            kit::REGULAR,
                            width,
                        )
                    })
                    .inner
                })
                .inner;
            if std::mem::take(&mut state.focus) {
                response.request_focus();
            }
            state.clamp_name();
            let duplicate = state.is_duplicate(existing_names);
            if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                outcome = state.outcome_unless(duplicate);
            }
            ui.add_space(6.0);
            let (status, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), STATUS_HEIGHT),
                Sense::hover(),
            );
            if duplicate {
                // The system orange is too pale to read as small text on a light sheet.
                let warning = theme::pick(kit::ORANGE, Color32::from_rgb(190, 100, 0));
                let message = kit::galley(
                    ui,
                    tr!("A portfolio with this name already exists."),
                    kit::size::CAPTION + 1.0,
                    kit::REGULAR,
                    warning,
                    status.width() - 16.0,
                );
                icons::paint(
                    ui.painter(),
                    egui::Rect::from_center_size(
                        status.left_center() + Vec2::new(5.5, 0.0),
                        Vec2::splat(11.0),
                    ),
                    Icon::TriangleFill,
                    warning,
                );
                ui.painter().galley(
                    egui::pos2(
                        status.left() + 16.0,
                        status.center().y - message.size().y / 2.0,
                    ),
                    message,
                    Color32::PLACEHOLDER,
                );
            }
            ui.add_space(6.0);
            section_label(ui, tr!("Base currency"));
            currency_grid(ui, &mut state.currency);
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(kit::text(
                    tr!(
                        "Transactions in this portfolio are valued in {currency}. You can still view it in any currency later.",
                        currency = state.currency.code()
                    ),
                    kit::size::CAPTION + 1.0,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
            ui.add_space(24.0);
        });
        let duplicate = state.is_duplicate(existing_names);
        sheet::footer(ui, |ui| {
            if kit::footer_button(
                ui,
                tr!("Create Portfolio"),
                kit::FooterButton::Primary,
                state.is_valid() && !duplicate,
                150.0,
            )
            .clicked()
            {
                outcome = state.outcome_unless(duplicate);
            }
            if kit::footer_button(ui, tr!("Cancel"), kit::FooterButton::Secondary, true, 0.0)
                .clicked()
            {
                outcome = Some(CreateOutcome::Cancel);
            }
        });
    });
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        outcome = Some(CreateOutcome::Cancel);
    }
    outcome
}

/// Three columns of selectable currency tiles: glyph, code and name. The tiles are one width
/// and [`TILE_GAP`] apart in both directions, and each is a button: focusable, labelled for
/// screen readers, with a ring while it has keyboard focus.
fn currency_grid(ui: &mut egui::Ui, selected: &mut PortfolioCurrency) {
    let columns = 3;
    let tile_width = (ui.available_width() - TILE_GAP * (columns - 1) as f32) / columns as f32;
    for (row_index, row) in PORTFOLIO_CURRENCIES.chunks(columns).enumerate() {
        if row_index > 0 {
            ui.add_space(TILE_GAP);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TILE_GAP;
            for currency in row {
                if currency_tile(ui, *currency, *selected == *currency, tile_width).clicked() {
                    *selected = *currency;
                }
            }
        });
    }
}

fn currency_tile(
    ui: &mut egui::Ui,
    currency: PortfolioCurrency,
    is_selected: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, TILE_HEIGHT), Sense::click());
    let response = crate::ui::accessibility::label(
        response,
        format!("{}, {}", currency.code(), currency.display_name()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand);
    // The chosen tile is the one in full ink; the rest are quiet.
    let tint = if is_selected {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        10.0,
        if is_selected {
            theme::text_primary().gamma_multiply(0.09)
        } else if response.is_pointer_button_down_on() {
            theme::ink(24)
        } else if response.hovered() {
            theme::ink(18)
        } else {
            theme::ink(8)
        },
    );
    painter.rect_stroke(
        rect,
        10.0,
        egui::Stroke::new(
            if is_selected { 1.5 } else { 1.0 },
            if is_selected {
                theme::text_primary().gamma_multiply(0.85)
            } else {
                theme::border()
            },
        ),
        egui::StrokeKind::Inside,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            12.0,
            egui::Stroke::new(2.0, theme::with_alpha(theme::text_secondary(), 0.5)),
            egui::StrokeKind::Outside,
        );
    }
    let badge = rect.left_center() + Vec2::new(12.0 + 14.0, 0.0);
    painter.circle_filled(badge, 14.0, tint.gamma_multiply(0.18));
    painter.text(
        badge,
        Align2::CENTER_CENTER,
        currency.glyph(),
        egui::FontId::proportional(14.0),
        tint,
    );
    let text_left = rect.left() + 12.0 + 28.0 + 10.0;
    let text_width = (rect.right() - 8.0 - text_left).max(0.0);
    let code = kit::galley(
        ui,
        currency.code(),
        kit::size::BODY,
        kit::SEMIBOLD,
        theme::text_primary(),
        text_width,
    );
    let name = kit::galley(
        ui,
        currency.display_name(),
        kit::size::CAPTION + 0.5,
        kit::REGULAR,
        theme::text_secondary(),
        text_width,
    );
    let block = code.size().y + 1.0 + name.size().y;
    let top = rect.center().y - block / 2.0;
    let name_top = top + code.size().y + 1.0;
    ui.painter()
        .galley(egui::pos2(text_left, top), code, Color32::PLACEHOLDER);
    ui.painter()
        .galley(egui::pos2(text_left, name_top), name, Color32::PLACEHOLDER);
    if is_selected {
        icons::paint(
            ui.painter(),
            egui::Rect::from_center_size(
                egui::pos2(rect.right() - 14.0, rect.center().y),
                Vec2::splat(11.0),
            ),
            Icon::Check,
            theme::text_primary(),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_create_sheet_needs_a_name_and_trims_it() {
        let mut state = CreateState::default();
        assert!(!state.is_valid() && state.outcome().is_none());
        state.name = "   ".into();
        assert!(state.outcome().is_none());
        state.name = "  Long-term holds ".into();
        state.currency = PortfolioCurrency::Eur;
        assert_eq!(
            state.outcome(),
            Some(CreateOutcome::Create {
                name: "Long-term holds".into(),
                currency: PortfolioCurrency::Eur
            })
        );
    }

    #[test]
    fn names_are_cut_to_the_limit_and_duplicates_are_flagged_case_insensitively() {
        let mut state = CreateState {
            name: "x".repeat(60),
            ..CreateState::default()
        };
        state.clamp_name();
        assert_eq!(state.name.chars().count(), MAX_NAME_LENGTH);
        state.name = " main ".into();
        let existing = vec!["Main".to_owned(), "Other".to_owned()];
        assert!(state.is_duplicate(&existing));
        state.name = "Mainframe".into();
        assert!(!state.is_duplicate(&existing));
        state.name = "".into();
        assert!(
            !state.is_duplicate(&existing),
            "blank is invalid, not a duplicate"
        );
        assert_eq!(CreateState::default().currency, PortfolioCurrency::Usd);
    }

    #[test]
    fn a_taken_name_creates_nothing() {
        let state = CreateState {
            name: "Main".into(),
            ..CreateState::default()
        };
        assert!(state.outcome_unless(false).is_some());
        assert_eq!(state.outcome_unless(true), None);
        assert!(state.is_duplicate(&["main".to_owned()]));
    }
}
