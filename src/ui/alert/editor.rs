//! Create or edit one price alert: what to watch for, at what level, how often, a note
//! and the webhooks it posts to. A pure view over a `PriceAlertEditorState`; all the
//! parsing, hints and summary live on its `model::alert::draft::PriceAlertDraft` so they are
//! testable and the host (which owns the quote layer and the alert store) only feeds prices in
//! and takes the alert out.

use crate::i18n::tr;
use crate::model::alert::draft::{Direction, HintTone, PriceAlertDraft};
use crate::model::alert::{
    AlertAsset, AlertFrequency, AlertSound, AlertSoundRepeat, FxRates, PriceAlert, PriceUnit,
};
use crate::model::webhook::WebhookEndpoint;
use crate::service::sound::{Sounder, SystemSounder};
use crate::service::watchlist_quotes::WatchlistQuoteBook;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, SEMIBOLD, size};
use crate::ui::{theme, webhook::picker};
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Stroke, Vec2};

pub const PERCENT_OPTIONS: [u32; 5] = [1, 2, 5, 10, 20];

/// The price-alert sheet: the draft it edits, and what only the sheet needs.
#[derive(Clone, Debug)]
pub struct PriceAlertEditorState {
    pub draft: PriceAlertDraft,
    /// Set by the host when an identical alert already exists.
    pub identical: bool,
    focus_value: bool,
    /// Whether the sound card shows its options.
    sound_open: bool,
}

impl PriceAlertEditorState {
    pub fn new(asset: AlertAsset, existing: Option<PriceAlert>) -> Self {
        Self {
            draft: PriceAlertDraft::new(asset, existing),
            identical: false,
            focus_value: true,
            sound_open: false,
        }
    }

    /// Reads the market from the shared quote book.
    pub fn feed_from_book(&mut self, book: &WatchlistQuoteBook, rates: &FxRates) {
        let quote = book.get_by_key(&self.draft.asset().key());
        self.draft.feed_quote(quote.as_ref(), rates);
    }
}

// MARK: View

/// Quote-demand owner for a sheet open in tab `tab`, clear of the tab ids the watchlist
/// sidebars use and of the alert runtime's own owner.
pub fn quote_owner(tab: u64) -> u64 {
    (1 << 62) + tab
}

/// Quote-demand owner for the sheet the Alerts window hosts (Edit).
pub const ALERTS_WINDOW_QUOTE_OWNER: u64 = u64::MAX - 2;

#[derive(Clone, Debug, PartialEq)]
pub enum PriceAlertEditorOutcome {
    Save(Box<PriceAlert>),
    Cancel,
    /// "Add in Settings" from the empty webhook list; the sheet stays open.
    OpenWebhookSettings,
}

const WIDTH: f32 = 480.0;
const INSET: f32 = 24.0;
const MAX_FORM_HEIGHT: f32 = 620.0;

fn direction_icon(direction: Direction) -> Icon {
    match direction {
        Direction::Crossing => Icon::ArrowUpDown,
        Direction::Above => Icon::ArrowUpRight,
        Direction::Below => Icon::ArrowDownRight,
        Direction::Rises => Icon::ArrowUp,
        Direction::Falls => Icon::ArrowDown,
    }
}

pub fn show(
    ctx: &egui::Context,
    state: &mut PriceAlertEditorState,
    endpoints: &[WebhookEndpoint],
    now_ms: i64,
) -> Option<PriceAlertEditorOutcome> {
    let mut outcome = None;
    let modal_id = kit::sheet::window_id(ctx, Id::unique("price-alert-editor"));
    let shown = egui::Modal::new(modal_id)
        .backdrop_color(Color32::from_black_alpha(110))
        .frame(
            egui::Frame::new()
                .fill(theme::floating())
                .corner_radius(12.0)
                .stroke(Stroke::new(1.0, theme::ink(22)))
                .shadow(egui::Shadow {
                    offset: [0, 12],
                    blur: 40,
                    spread: 0,
                    color: Color32::from_black_alpha(130),
                }),
        )
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            egui::ScrollArea::vertical()
                .id_salt("price-alert-form")
                .max_height(MAX_FORM_HEIGHT.min(ctx.content_rect().height() - 140.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::same(INSET as i8))
                        .show(ui, |ui| {
                            ui.set_width(WIDTH - INSET * 2.0);
                            if form(ui, state, endpoints, now_ms) {
                                outcome = Some(PriceAlertEditorOutcome::OpenWebhookSettings);
                            }
                        });
                });
            let (line, _) = ui.allocate_exact_size(Vec2::new(WIDTH, 1.0), Sense::hover());
            ui.painter().hline(
                line.x_range(),
                line.center().y,
                Stroke::new(1.0, theme::separator()),
            );
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(INSET as i8, 16))
                .show(ui, |ui| {
                    ui.set_width(WIDTH - INSET * 2.0);
                    if let Some(footer) = footer(ui, state, now_ms) {
                        outcome = Some(footer);
                    }
                });
        });
    // A click on the dimmed area around the sheet cancels it, like Escape. A click that only
    // closed a pop-up (a menu, the date picker) does not.
    if shown.backdrop_response.clicked() && !shown.any_popup_open {
        outcome = Some(PriceAlertEditorOutcome::Cancel);
    }
    let (escape, enter) = ctx.input(|input| {
        (
            input.key_pressed(egui::Key::Escape),
            input.key_pressed(egui::Key::Enter) && !input.modifiers.shift,
        )
    });
    let typing_message = ctx.memory(|memory| {
        memory.has_focus(
            Id::unique("price-alert-webhooks")
                .with("message")
                .with("text"),
        )
    });
    if escape {
        outcome = Some(PriceAlertEditorOutcome::Cancel);
    } else if enter && !typing_message && outcome.is_none() && state.draft.can_save() {
        outcome = state
            .draft
            .result(now_ms)
            .map(|alert| PriceAlertEditorOutcome::Save(Box::new(alert)));
    }
    outcome
}

fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(kit::text(
        title,
        size::SUBHEADLINE + 1.0,
        SEMIBOLD,
        theme::text_primary(),
    ));
}

fn hint(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(kit::text(text, size::CAPTION + 0.5, kit::REGULAR, color)).wrap());
}

/// Returns whether "Add in Settings" was clicked in the webhook section.
fn form(
    ui: &mut egui::Ui,
    state: &mut PriceAlertEditorState,
    endpoints: &[WebhookEndpoint],
    now_ms: i64,
) -> bool {
    header(ui, state);
    ui.add_space(18.0);
    price_card(ui, state);
    if let Some(note) = state.draft.freshness_note() {
        ui.add_space(8.0);
        hint(ui, &note, theme::text_secondary());
    }
    ui.add_space(18.0);

    section_title(ui, tr!("Alert me when the price"));
    ui.add_space(8.0);
    let items: Vec<kit::TabItem<Direction>> = Direction::ALL
        .into_iter()
        .map(|direction| kit::TabItem {
            value: direction,
            title: direction.title(),
            icon: direction_icon(direction),
            count: 0,
        })
        .collect();
    let before = state.draft.direction;
    kit::tab_bar_tight(
        ui,
        Id::unique("price-alert-direction"),
        &items,
        &mut state.draft.direction,
    );
    if state.draft.direction != before {
        state.focus_value = true;
    }
    ui.add_space(8.0);
    hint(ui, state.draft.direction.blurb(), theme::text_secondary());
    ui.add_space(18.0);

    value_section(ui, state);
    ui.add_space(18.0);

    // How often: a slim row, since most alerts keep the default.
    ui.horizontal(|ui| {
        ui.label(kit::text(
            tr!("How often"),
            size::SUBHEADLINE + 1.0,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            kit::segmented(
                ui,
                Id::unique("price-alert-frequency"),
                &[
                    (AlertFrequency::Once, tr!("Once")),
                    (AlertFrequency::EveryTime, tr!("Every time")),
                ],
                &mut state.draft.frequency,
            );
        });
    })
    .response
    .on_hover_text(if state.draft.frequency == AlertFrequency::Once {
        tr!("Fires once, then waits until you turn it back on.")
    } else {
        tr!("Fires on each crossing, re-arming in between.")
    });
    ui.add_space(18.0);

    let note_id = Id::unique("price-alert-note");
    let focused = ui.memory(|memory| memory.has_focus(note_id));
    kit::field_frame(focused).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            icons::inline(ui, Icon::List, 13.0, theme::text_secondary());
            let width = ui.available_width();
            kit::plain_field(
                ui,
                note_id,
                &mut state.draft.note,
                tr!("Add a note (optional)"),
                size::BODY,
                kit::REGULAR,
                width,
            );
        });
    });
    ui.add_space(18.0);

    sound_section(ui, &mut state.draft, &mut state.sound_open);
    ui.add_space(18.0);

    let context = state.draft.example_context(now_ms);
    let mut message = std::mem::take(&mut state.draft.webhook_message);
    let open_settings = picker::send_section(
        ui,
        Id::unique("price-alert-webhooks"),
        &mut state.draft.sends_to_webhooks,
        &mut state.draft.webhook_ids,
        endpoints,
        Some((&mut message, &context)),
    );
    state.draft.webhook_message = message;

    if state.identical {
        ui.add_space(18.0);
        kit::notice_card(
            ui,
            Icon::TriangleFill,
            kit::ORANGE,
            tr!("An identical alert already exists"),
            Some(tr!("Saving adds a second one that fires at the same time.")),
            None,
        );
    }
    open_settings
}

/// The sound this alert plays: a card with a switch, which folds the sound, a button to hear it
/// and how often it repeats. Folded, it says what is chosen.
fn sound_section(ui: &mut egui::Ui, draft: &mut PriceAlertDraft, open: &mut bool) {
    let detail = if draft.sound_enabled {
        tr!(
            "{sound} · {repeat}",
            sound = draft.picked_sound.sound.label(),
            repeat = draft.picked_sound.repeat.label()
        )
    } else {
        tr!("Play a sound when this alert triggers.").to_string()
    };
    let mut picked = draft.picked_sound;
    kit::folding_toggle_card(
        ui,
        Id::unique("price-alert-sound"),
        Icon::Waveform,
        tr!("Sound alert"),
        &detail,
        &mut draft.sound_enabled,
        open,
        |ui| {
            option_label(ui, tr!("Sound"));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // The choices take what the button leaves, so both rows span the card.
                let play = kit::sheet_button_width(ui, tr!("Play"), false);
                let sounds: Vec<(AlertSound, &str)> = AlertSound::ALL
                    .iter()
                    .map(|sound| (*sound, sound.label()))
                    .collect();
                kit::segmented_filling(
                    ui,
                    Id::unique("price-alert-sound-pick"),
                    &sounds,
                    &mut picked.sound,
                    ui.available_width() - play - 8.0,
                );
                // Hearing it needs no alert to fire; the master switch is for alerts, not for this.
                if kit::sheet_button_beside_segments(ui, tr!("Play")).clicked() {
                    SystemSounder.play_alert(picked);
                }
            });
            ui.add_space(14.0);
            option_label(ui, tr!("Repeat"));
            let repeats: Vec<(AlertSoundRepeat, String)> = AlertSoundRepeat::ALL
                .iter()
                .map(|repeat| (*repeat, repeat.label()))
                .collect();
            let repeats: Vec<(AlertSoundRepeat, &str)> = repeats
                .iter()
                .map(|(repeat, label)| (*repeat, label.as_str()))
                .collect();
            kit::segmented_filling(
                ui,
                Id::unique("price-alert-sound-repeat"),
                &repeats,
                &mut picked.repeat,
                ui.available_width(),
            );
        },
    );
    draft.picked_sound = picked;
}

/// The name of an option, above its control.
fn option_label(ui: &mut egui::Ui, label: &str) {
    ui.label(kit::text(
        label,
        size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_secondary(),
    ));
    ui.add_space(4.0);
}

fn header(ui: &mut egui::Ui, state: &PriceAlertEditorState) {
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::hover());
    let icon = Rect::from_min_size(row.min + Vec2::new(0.0, 1.0), Vec2::splat(40.0));
    super::alert_icon(ui, icon, state.draft.asset());
    kit::source_badge(ui, icon, state.draft.asset().source());
    let left = icon.right() + 3.0 + 14.0;
    let width = row.right() - left;
    let title = kit::galley(
        ui,
        if state.draft.is_new() {
            tr!("Create Price Alert")
        } else {
            tr!("Edit Price Alert")
        },
        size::TITLE2 + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        width,
    );
    let subtitle = kit::galley(
        ui,
        &format!(
            "{} · {}",
            state.draft.asset().name,
            state
                .draft
                .asset()
                .source()
                .name_beside(&state.draft.asset().instrument.symbol)
        ),
        size::SUBHEADLINE + 1.0,
        kit::REGULAR,
        theme::text_secondary(),
        width,
    );
    let top = row.center().y - (title.size().y + 2.0 + subtitle.size().y) / 2.0;
    let title_height = title.size().y;
    ui.painter()
        .galley(Pos2::new(left, top), title, theme::text_primary());
    ui.painter().galley(
        Pos2::new(left, top + title_height + 2.0),
        subtitle,
        theme::text_secondary(),
    );
}

fn price_card(ui: &mut egui::Ui, state: &PriceAlertEditorState) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 66.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, theme::quaternary(0.35));
    painter.rect_stroke(
        rect,
        12.0,
        Stroke::new(1.0, kit::hairline()),
        egui::StrokeKind::Inside,
    );
    let caption = kit::galley(
        ui,
        tr!("Current price"),
        size::CAPTION + 0.5,
        kit::REGULAR,
        theme::text_secondary(),
        200.0,
    );
    let value = kit::digits(
        ui,
        &state
            .draft
            .current_price()
            .map_or_else(|| "—".to_owned(), |price| state.draft.format_price(price)),
        size::TITLE2 + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        rect.width() - 160.0,
    );
    let top = rect.center().y - (caption.size().y + 2.0 + value.size().y) / 2.0;
    let caption_height = caption.size().y;
    ui.painter().galley(
        Pos2::new(rect.left() + 14.0, top),
        caption,
        theme::text_secondary(),
    );
    ui.painter().galley(
        Pos2::new(rect.left() + 14.0, top + caption_height + 2.0),
        value,
        theme::text_primary(),
    );
    let (label, tone) = price_badge(
        state.draft.current_price().is_some(),
        state.draft.current_delay(),
    );
    kit::paint_status_badge(ui, rect.right() - 14.0, rect.center().y, &label, tone);
}

/// What the current price card says of its price: "Live" only for a market published as it trades.
fn price_badge(has_price: bool, delay: Option<std::time::Duration>) -> (String, kit::Tone) {
    match (has_price, delay) {
        (false, _) => (tr!("No price yet").to_owned(), kit::Tone::Warning),
        (true, Some(delay)) => (crate::model::labels::data_delay(delay), kit::Tone::Warning),
        (true, None) => (tr!("Live").to_owned(), kit::Tone::Good),
    }
}

/// The value input with its label in front of it, like a row in a settings form.
fn value_field(ui: &mut egui::Ui, id: Id, label: &str, content: impl FnOnce(&mut egui::Ui, bool)) {
    let focused = ui.memory(|memory| memory.has_focus(id));
    // Clicking anywhere on the row, label included, focuses the field. The hit area is last
    // frame's row, registered before the contents so the currency menu still gets its clicks.
    let row_key = id.with("row");
    let row_clicked = ui
        .data(|data| data.get_temp::<Rect>(row_key))
        .is_some_and(|rect| {
            ui.interact(rect, row_key, Sense::click())
                .on_hover_cursor(egui::CursorIcon::Text)
                .clicked()
        });
    let response = kit::field_frame(focused)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(kit::text(
                    label,
                    size::SUBHEADLINE + 1.0,
                    kit::MEDIUM,
                    theme::text_secondary(),
                ));
                let (divider, _) = ui.allocate_exact_size(Vec2::new(1.0, 18.0), Sense::hover());
                ui.painter().vline(
                    divider.center().x,
                    divider.y_range(),
                    Stroke::new(1.0, theme::separator()),
                );
                content(ui, focused);
            });
        })
        .response;
    ui.data_mut(|data| data.insert_temp(row_key, response.rect));
    // After the text box exists: its own press check gives up a focus taken before it, as the
    // press was not on it.
    if row_clicked {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
}

fn value_section(ui: &mut egui::Ui, state: &mut PriceAlertEditorState) {
    let focus = std::mem::take(&mut state.focus_value);
    if state.draft.direction.is_percent() {
        let id = Id::unique("price-alert-percent");
        value_field(ui, id, "By", |ui, _| {
            let width = ui.available_width() - 24.0;
            let response =
                kit::plain_field(ui, id, &mut state.draft.percent, "0", 15.0, SEMIBOLD, width);
            if focus {
                response.request_focus();
            }
            ui.label(kit::text("%", 15.0, kit::REGULAR, theme::text_secondary()));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for option in PERCENT_OPTIONS {
                let text = option.to_string();
                if kit::value_chip(ui, &format!("{option}%"), state.draft.percent == text).clicked()
                {
                    state.draft.percent = text;
                }
            }
        });
        if let Some(blocker) = state.draft.percentage_blocker() {
            ui.add_space(8.0);
            hint(ui, blocker, kit::ORANGE);
        } else if let Some(level) = state
            .draft
            .condition()
            .and_then(|condition| condition.target())
        {
            ui.add_space(8.0);
            hint(
                ui,
                &tr!("Fires at {price}", price = state.draft.format_price(level)),
                theme::text_secondary(),
            );
        }
        return;
    }

    let id = Id::unique("price-alert-target");
    let mut unit = state.draft.unit();
    let asset = state.draft.asset().clone();
    value_field(ui, id, tr!("Target price"), |ui, _| {
        ui.label(kit::text(
            unit.glyph(&asset),
            15.0,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        let width = ui.available_width() - 52.0;
        let response = kit::plain_field(
            ui,
            id,
            &mut state.draft.target,
            "0.00",
            15.0,
            SEMIBOLD,
            width,
        );
        if focus {
            response.request_focus();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            currency_menu(ui, &asset, &mut unit);
        });
    });
    state.draft.set_unit(unit);
    let offsets = state.draft.offset_options();
    if !offsets.is_empty() {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for offset in offsets {
                if kit::value_chip(
                    ui,
                    &offset.label(),
                    state.draft.target == offset.target_text,
                )
                .clicked()
                {
                    state.draft.target = offset.target_text;
                }
            }
        });
    }
    if let Some((text, tone)) = state.draft.target_hint() {
        ui.add_space(8.0);
        hint(
            ui,
            &text,
            match tone {
                HintTone::Warning => kit::ORANGE,
                HintTone::Neutral => theme::text_secondary(),
            },
        );
    }
}

/// The currency the alert is checked in, as a borderless menu at the end of the price field.
fn currency_menu(ui: &mut egui::Ui, asset: &AlertAsset, unit: &mut PriceUnit) {
    let label = kit::galley(
        ui,
        &unit.short_label(asset),
        size::BODY - 0.5,
        SEMIBOLD,
        theme::text_primary(),
        60.0,
    );
    let (rect, response) =
        ui.allocate_exact_size(label.size() + Vec2::new(22.0, 6.0), Sense::click());
    let response = crate::ui::accessibility::label(response, tr!("Currency"))
        .on_hover_text(tr!("Currency the alert is checked in"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter().rect_filled(rect, 5.0, kit::primary(0.08));
    }
    ui.painter().galley(
        Pos2::new(rect.left() + 4.0, rect.center().y - label.size().y / 2.0),
        label,
        theme::text_primary(),
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(rect.right() - 7.0, rect.center().y),
            Vec2::splat(8.0),
        ),
        Icon::ChevronUpDown,
        theme::text_secondary(),
    );
    let choices = PriceUnit::choices(asset);
    let labels: Vec<String> = choices
        .iter()
        .map(|choice| choice.menu_label(asset))
        .collect();
    kit::fitted_menu(ui, &response, egui::RectAlign::BOTTOM_END, &labels, |ui| {
        for (option, label) in choices.iter().copied().zip(&labels) {
            let icon = if option == *unit {
                Icon::Check
            } else {
                Icon::Circle
            };
            // Only the chosen one carries a mark.
            if kit::menu_item_marked(ui, icon, label, option == *unit) {
                *unit = option;
                ui.close();
            }
        }
    });
}

fn footer(
    ui: &mut egui::Ui,
    state: &PriceAlertEditorState,
    now_ms: i64,
) -> Option<PriceAlertEditorOutcome> {
    let mut outcome = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let summary = state
            .draft
            .summary()
            .unwrap_or_else(|| state.draft.missing().to_owned());
        let width = ui.available_width() - 76.0 - 120.0 - 24.0;
        ui.allocate_ui_with_layout(
            Vec2::new(width, 30.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(width);
                ui.add(
                    egui::Label::new(kit::text(
                        summary,
                        size::CAPTION + 0.5,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let label = if state.draft.is_new() {
                tr!("Create Alert")
            } else {
                tr!("Save Changes")
            };
            if kit::sheet_button(ui, label, true, state.draft.can_save()).clicked() {
                outcome = state
                    .draft
                    .result(now_ms)
                    .map(|alert| PriceAlertEditorOutcome::Save(Box::new(alert)));
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                outcome = Some(PriceAlertEditorOutcome::Cancel);
            }
        });
    });
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::ui::render_tests::Screen;
    use degenview_market_core::{DataSource, InstrumentId};

    /// The sound card is one place: a click on its header turns it on and opens it, the next folds
    /// it down to what is chosen, and the one after opens it again.
    #[test]
    fn the_sound_card_opens_folds_and_says_what_is_chosen() {
        use crate::model::alert::{AlertSoundChoice, AlertSoundRepeat};
        use crate::ui::render_tests::Clicker;
        let mut draft = PriceAlertDraft::new(
            AlertAsset::new(
                degenview_market_core::InstrumentId::new(
                    degenview_market_core::DataSource::Binance,
                    "BTCUSDT",
                ),
                "BTC",
                "Bitcoin",
            ),
            None,
        );
        draft.picked_sound = AlertSoundChoice {
            sound: AlertSound::Bell,
            repeat: AlertSoundRepeat::Twice,
        };
        let mut open = false;
        let mut screen = Clicker::new(egui::vec2(480.0, 400.0));
        let frame = |screen: &mut Clicker, draft: &mut PriceAlertDraft, open: &mut bool| {
            screen.frame(Vec::new(), &mut |ui| sound_section(ui, draft, open));
            screen.words()
        };
        let words = frame(&mut screen, &mut draft, &mut open);
        assert!(words.contains(&"Play a sound when this alert triggers.".to_owned()));
        assert!(!words.contains(&"Play".to_owned()), "off: no options");

        screen.click_text("Sound alert", &mut |ui| {
            sound_section(ui, &mut draft, &mut open)
        });
        assert!(
            draft.sound_enabled && open,
            "a click turns it on and opens it"
        );
        let words = frame(&mut screen, &mut draft, &mut open);
        assert!(words.contains(&"Play".to_owned()));
        assert!(words.contains(&"Repeat".to_owned()));

        screen.click_text("Sound alert", &mut |ui| {
            sound_section(ui, &mut draft, &mut open)
        });
        assert!(draft.sound_enabled && !open, "the next click only folds it");
        let words = frame(&mut screen, &mut draft, &mut open);
        assert!(!words.contains(&"Play".to_owned()));
        assert!(
            words.contains(&"Bell · 2 times".to_owned()),
            "folded, it says what is chosen: {words:?}"
        );

        screen.click_text("Sound alert", &mut |ui| {
            sound_section(ui, &mut draft, &mut open)
        });
        assert!(draft.sound_enabled && open, "and the one after opens it");
    }

    /// A press anywhere on the row, past the typed number included, focuses the number.
    #[test]
    fn a_press_on_the_blank_part_of_the_value_row_focuses_the_number() {
        use crate::ui::render_tests::Clicker;
        let id = Id::unique("price-alert-focus-test");
        let mut text = "65000".to_owned();
        let mut body = |ui: &mut egui::Ui| {
            value_field(ui, id, "Price", |ui, _| {
                kit::plain_field(ui, id, &mut text, "0", 15.0, SEMIBOLD, 60.0);
            });
        };
        let mut screen = Clicker::new(egui::vec2(480.0, 200.0));
        screen.frame(Vec::new(), &mut body);
        screen.click_at(egui::Pos2::new(420.0, 20.0), &mut body);
        assert!(screen.context().memory(|memory| memory.has_focus(id)));
    }

    #[test]
    fn a_late_price_is_not_called_live() {
        let late = Some(std::time::Duration::from_secs(900));
        assert_eq!(price_badge(true, late).0, "15 min delayed");
        assert_eq!(price_badge(true, None).0, "Live");
        assert_eq!(price_badge(false, late).0, "No price yet");

        use crate::model::watchlist::quote::{Freshness, WatchlistQuote};
        let asset = AlertAsset::new(
            InstrumentId::new(DataSource::Ibkr, "NVDA"),
            "NVDA",
            "Nvidia",
        );
        let mut draft = PriceAlertDraft::new(asset, None);
        let mut quote = WatchlistQuote {
            last: Some(135.0),
            freshness: Freshness::Live,
            feed_delay: late,
            ..Default::default()
        };
        let badge = |draft: &PriceAlertDraft| {
            price_badge(draft.current_price().is_some(), draft.current_delay()).0
        };
        draft.feed_quote(Some(&quote), &FxRates::default());
        assert_eq!(badge(&draft), "15 min delayed");
        draft.feed_quote(None, &FxRates::default());
        assert_eq!(badge(&draft), "15 min delayed");
        quote.feed_delay = None;
        draft.feed_quote(Some(&quote), &FxRates::default());
        assert_eq!(badge(&draft), "Live");
    }

    fn asset() -> AlertAsset {
        AlertAsset::new(
            InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTC",
            "Bitcoin",
        )
    }

    /// How much of the sheet must come out unbounded in a locale. The pseudo-locale is longer
    /// than any real language; a row of five titles may then ellipsize, but the segments must
    /// still stay in the sheet.
    #[derive(Clone, Copy)]
    enum Cuts {
        Nothing,
        NotInTheRow,
        RowMayCut,
    }

    /// Draws the sheet in `locale` and checks its condition row: every type on screen, the last
    /// segment inside the sheet, and the titles whole where the language has a real length.
    fn the_row_fits(locale: Locale, cuts: Cuts) {
        crate::i18n::with_locale(locale, || {
            let mut screen = Screen::new(egui::vec2(560.0, 1000.0));
            let mut state = PriceAlertEditorState::new(asset(), None);
            let mut output = None;
            for _ in 0..4 {
                output = Some(screen.run(Vec::new(), |ui| {
                    show(ui.ctx(), &mut state, &[], 0);
                }));
            }
            let output = output.expect("the sheet drew");
            let words = Screen::words(&output);
            let titles: Vec<&str> = Direction::ALL
                .iter()
                .map(|direction| direction.title())
                .collect();
            for title in &titles {
                assert!(
                    words.iter().any(|word| word == title),
                    "{locale:?}: {title:?} is not on screen"
                );
            }
            // The modal is centred in the 560 pt screen, so it starts at 40 pt. The title's own
            // right edge is what may hang past the sheet: its left edge alone would pass even
            // with the title painted 24 pt out into the backdrop.
            let sheet_right = (560.0 - WIDTH) / 2.0 + WIDTH;
            let form_right = sheet_right - INSET;
            let last = Screen::rect_of(&output, titles[4]).expect("the fifth title drew");
            assert!(
                last.right() <= form_right + 0.5,
                "{locale:?}: the fifth title ends at {}, past the sheet's {form_right}",
                last.right()
            );
            let truncated = Screen::truncated_text(&output);
            match cuts {
                Cuts::Nothing => assert!(truncated.is_empty(), "{locale:?} cut {truncated:?}"),
                Cuts::NotInTheRow => {
                    for title in &titles {
                        assert!(
                            !truncated.iter().any(|text| text == title),
                            "{locale:?} cut the condition {title:?}: {truncated:?}"
                        );
                    }
                }
                Cuts::RowMayCut => {}
            }
        });
    }

    #[test]
    fn all_five_condition_types_fit_one_row() {
        the_row_fits(Locale::ENGLISH, Cuts::Nothing);
        // Polish is the measured worst case (252 pt of titles against a 432 pt form), and any
        // longer pl/de/zh/hi translation must fail here rather than start to ellipsize.
        for locale in Locale::all().filter(|locale| locale.is_natural()) {
            the_row_fits(locale, Cuts::NotInTheRow);
        }
    }

    #[test]
    fn the_condition_row_stays_inside_the_sheet_in_the_pseudo_locale() {
        the_row_fits(Locale::PSEUDO, Cuts::RowMayCut);
    }

    #[test]
    #[ignore = "renders sample sheets for visual inspection"]
    fn gallery_of_the_price_alert_sound() {
        use crate::model::alert::{AlertSoundChoice, AlertSoundRepeat};
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::AppTheme;
        use degenview_market_core::{DataSource, InstrumentId};
        if gallery_dir().is_none() {
            return;
        }
        let asset = AlertAsset::new(
            InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTC",
            "Bitcoin",
        );
        for (name, theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for case in ["off", "folded", "open"] {
                let mut state = PriceAlertEditorState::new(asset.clone(), None);
                state.draft.sound_enabled = case != "off";
                state.sound_open = case == "open";
                state.draft.picked_sound = AlertSoundChoice {
                    sound: AlertSound::Bell,
                    repeat: AlertSoundRepeat::Twice,
                };
                let mut screen = Screen::new(egui::vec2(640.0, 900.0));
                egui_extras::install_image_loaders(&screen.ctx);
                crate::ui::theme::apply(&screen.ctx, theme);
                let mut last = None;
                for _ in 0..9 {
                    crate::ui::theme::sync(&screen.ctx);
                    last = Some(screen.run(Vec::new(), |ui| {
                        let _ = show(ui.ctx(), &mut state, &[], 1_000);
                    }));
                }
                screen.save(&format!("price-alert-sound-{case}-{name}"), last.unwrap());
            }
            // The card by itself, whole, as the documentation shows it.
            let mut draft = PriceAlertDraft::new(asset.clone(), None);
            draft.sound_enabled = true;
            draft.picked_sound = AlertSoundChoice {
                sound: AlertSound::Bell,
                repeat: AlertSoundRepeat::Twice,
            };
            let mut open = true;
            let mut screen = Screen::new(egui::vec2(480.0, 250.0));
            crate::ui::theme::apply(&screen.ctx, theme);
            let mut last = None;
            for _ in 0..9 {
                crate::ui::theme::sync(&screen.ctx);
                last = Some(screen.run(Vec::new(), |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().inner_margin(egui::Margin::same(8)))
                        .show(ui, |ui| sound_section(ui, &mut draft, &mut open));
                }));
            }
            screen.save(&format!("price-alert-sound-card-{name}"), last.unwrap());
        }
    }
}
