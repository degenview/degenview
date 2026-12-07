//! Settings ▸ Brokers: the Flex query id and the Flex token the Interactive Brokers statement is
//! read with, and where IBKR's site shows both. The card is a Settings page's: its fields save as
//! they are typed, so closing the window loses nothing, and the token itself is in the Keychain,
//! never drawn.
//!
//! The statement, the fetch and the token stay in `host::ibkr`; this view only holds what is being
//! typed and returns what the host should save.

use crate::host::ibkr::IbkrSnapshot;
use crate::i18n::tr;
use crate::ui::brokers::Broker;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, Autosave, Tone, disclosure, field, size};
use crate::ui::settings::window::status_message;
use crate::ui::theme;
use eframe::egui::{self, Ui};

/// Where IBKR keeps the Flex Web Service token a statement is read with.
const FLEX_TOKEN_URL: &str =
    "https://www.interactivebrokers.com/portal/#/performanceandstatements/flex3.htm";

/// What the card asks the host to save.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IbkrSettingsAction {
    /// The saved query id, empty to remove it.
    SetQueryId(String),
    /// The token being entered, saved to the secret store.
    SetToken(String),
    /// Remove the saved token.
    RemoveToken,
    /// Ask IBKR for the statement again now.
    Refresh,
}

/// What the card keeps between frames: the fields being typed, and whether the steps are unfolded.
#[derive(Default)]
pub struct IbkrSettingsState {
    /// Whether the saved query id has been read into its field.
    loaded: bool,
    query_draft: String,
    /// A token being typed. It is handed to the host and the field emptied: the saved token is
    /// never drawn (the field shows a mask instead), and typing nothing never removes it.
    token_draft: String,
    query_autosave: Autosave,
    token_autosave: Autosave,
    /// A token was handed over, and its field waits to hear that the store saved it.
    token_pending: bool,
    /// Whether the steps that find the query id and the token are unfolded.
    help_open: bool,
    /// Whether the card itself is unfolded. `None` until the first draw picks the default: open
    /// while the statement is not set up, folded once it is.
    open: Option<bool>,
}

impl IbkrSettingsState {
    /// Reads the saved query id into its field the first time the card is drawn.
    fn load(&mut self, snapshot: &IbkrSnapshot) {
        if !self.loaded {
            self.loaded = true;
            snapshot.query_id.clone_into(&mut self.query_draft);
        }
    }

    /// Settles a token handed over in an earlier frame: the field is emptied once the store has it,
    /// and kept with its error when the store refused it.
    fn settle_token(&mut self, snapshot: &IbkrSnapshot) {
        if !self.token_pending {
            return;
        }
        if snapshot.token_problem.is_some() {
            self.token_pending = false;
        } else if snapshot.token_saved {
            self.token_draft.clear();
            self.token_pending = false;
        }
    }

    /// Whether the card is unfolded, picking the first answer from what the statement is set up
    /// with: open while it is not ready, folded once it reads one. A click on the header replaces
    /// that answer for good.
    fn is_open(&mut self, snapshot: &IbkrSnapshot) -> bool {
        *self
            .open
            .get_or_insert_with(|| !snapshot.is_connected() || snapshot.token_problem.is_some())
    }
}

/// The card: what is saved, the two fields, and the steps that find both on IBKR's site. Its
/// header folds it, as a live broker's card does.
pub fn card(
    ui: &mut Ui,
    state: &mut IbkrSettingsState,
    snapshot: &IbkrSnapshot,
    actions: &mut Vec<IbkrSettingsAction>,
) {
    state.load(snapshot);
    state.settle_token(snapshot);
    // A card that is not set up starts unfolded, so the way in from the Broker tab lands on the
    // fields; one already reading a statement starts folded, as the live brokers do. Once the user
    // folds or unfolds it, that choice stays.
    let open = state.is_open(snapshot);
    let mut remove_token = false;
    let mut refresh = false;
    let width = ui.available_width();
    let mut prepared = kit::card_frame(false).begin(ui);
    let inner = &mut prepared.content_ui;
    inner.set_width(width - 28.0 - 2.0);
    let head = header(inner, snapshot, open);
    if head.clicked() {
        state.open = Some(!open);
    }
    if open {
        inner.add_space(12.0);
        kit::divider(inner);
        inner.add_space(14.0);
        let query = field(
            inner,
            "ibkr-query-id",
            tr!("Flex query id"),
            Some(tr!(
                "The number beside the query in IBKR's Flex Web Service configuration."
            )),
            tr!("123456"),
            &mut state.query_draft,
            false,
        );
        state.query_autosave.watch(&query, false);
        inner.add_space(12.0);
        let token = kit::stored_secret_field(
            inner,
            "ibkr-token",
            tr!("Flex token"),
            Some(crate::platform::ibkr_token_hint()),
            tr!("Paste the token"),
            &mut state.token_draft,
            snapshot.token_saved,
        );
        state.token_autosave.watch(&token, true);
        if let Some(problem) = &snapshot.token_problem {
            inner.add_space(8.0);
            status_message(inner, problem, true);
        }
        inner.add_space(10.0);
        inner.horizontal_wrapped(|ui| {
            let enabled = snapshot.is_connected() && !snapshot.reading;
            let button = kit::push_button(ui, Some(Icon::Repeat), tr!("Refresh"), enabled);
            if button.clicked() {
                refresh = true;
            }
            if !snapshot.is_connected() {
                button.on_hover_text(tr!("Set the Flex query id and the token first"));
            } else if snapshot.reading {
                button.on_hover_text(tr!("Reading the statement…"));
            }
            if snapshot.token_saved
                && kit::push_button(ui, Some(Icon::Trash), tr!("Remove token"), true).clicked()
            {
                remove_token = true;
            }
        });
        if snapshot.reading {
            inner.add_space(8.0);
            inner.horizontal(|ui| {
                ui.add(
                    crate::ui::kit::loading::LoadingIndicator::new()
                        .size(14.0)
                        .color(theme::text_secondary()),
                );
                ui.label(kit::text(
                    tr!("Reading the statement…"),
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
        }
        if let Some(problem) = &snapshot.problem {
            inner.add_space(8.0);
            status_message(inner, problem, true);
        }
        inner.add_space(6.0);
        inner.add(
            egui::Label::new(kit::text(
                tr!("Reading a statement changes nothing at IBKR."),
                size::CAPTION + 0.5,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
        inner.add_space(6.0);
        inner.spacing_mut().item_spacing.y = 0.0;
        let response = disclosure::row(
            inner,
            egui::Id::unique("ibkr-help"),
            state.help_open,
            tr!("Where do I find the query id and the token?"),
            "",
            &[],
            true,
        );
        if response.clicked() {
            state.help_open = !state.help_open;
        }
        if state.help_open {
            steps(inner);
        }
    }
    prepared.frame = kit::card_frame(head.hovered());
    prepared.end(ui);

    let ctx = ui.ctx().clone();
    if state.query_autosave.due(&ctx) {
        actions.push(IbkrSettingsAction::SetQueryId(state.query_draft.clone()));
    }
    // A token is saved once its field is left, and the field is emptied once the store has it: the
    // saved one is never drawn back into it. An empty field never removes the token, which is what
    // the button beside it is for.
    if !state.token_draft.trim().is_empty() && state.token_autosave.due(&ctx) {
        let token = state.token_draft.trim().to_owned();
        state.token_pending = true;
        actions.push(IbkrSettingsAction::SetToken(token));
    }
    if remove_token {
        actions.push(IbkrSettingsAction::RemoveToken);
    }
    if refresh {
        actions.push(IbkrSettingsAction::Refresh);
    }
}

/// The row that stays when the card is folded: the broker's mark, its name, the token badge and the
/// chevron. A narrow page leaves the state to a dot so the name keeps its room, as the live
/// brokers' headers do.
fn header(ui: &mut Ui, snapshot: &IbkrSnapshot, open: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    let response = crate::ui::accessibility::label(
        response,
        if open {
            tr!("{name}, expanded", name = Broker::InteractiveBrokers.name())
        } else {
            tr!(
                "{name}, collapsed",
                name = Broker::InteractiveBrokers.name()
            )
        },
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand);

    let tile = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 15.0),
        egui::vec2(30.0, 30.0),
    );
    crate::ui::brokers::logo::paint(ui, tile);
    ui.painter().rect_stroke(
        tile,
        tile.width() * 0.22,
        egui::Stroke::new(1.0, theme::ink(14)),
        egui::StrokeKind::Inside,
    );
    let chevron = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 8.0, rect.center().y),
        egui::vec2(16.0, 16.0),
    );
    crate::ui::icons::paint(
        ui.painter(),
        chevron,
        if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        theme::text_secondary(),
    );

    let left = tile.right() + 12.0;
    let state_label = if snapshot.token_saved {
        tr!("Token saved")
    } else {
        tr!("No token")
    };
    let tone = if snapshot.token_saved {
        Tone::Good
    } else {
        Tone::Neutral
    };
    let right = chevron.left() - 10.0;
    // A narrow page gives the words the room and leaves the state to a dot.
    let compact = right - left < 240.0;
    let state_left = if compact {
        let dot = egui::pos2(right - 4.0, rect.center().y);
        ui.painter().circle_filled(dot, 4.0, tone.dot());
        right - 8.0
    } else {
        kit::paint_status_badge(ui, right, rect.center().y, state_label, tone).left()
    };
    let title = crate::ui::settings::brokers::fitted(
        ui,
        Broker::InteractiveBrokers.name(),
        size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        state_left - 12.0 - left,
    );
    ui.painter().galley(
        egui::pos2(left, rect.center().y - title.size().y / 2.0),
        title,
        theme::text_primary(),
    );
    response
}

/// The steps that find the query id and the token, under the card's last row: numbered, since the
/// token is no use before the query it reads.
fn steps(ui: &mut Ui) {
    let steps = [
        tr!(
            "On IBKR's site, open Performance & Reports ▸ Flex Queries and make an Activity Flex \
             Query with the Open Positions, Trades and Equity Summary in Base sections, in the CSV \
             format."
        ),
        tr!("Its query id is the number IBKR lists beside it. Type it above."),
        tr!(
            "Open Flex Web Service Configuration, generate a token and paste it above: a new token \
             cancels the one before it."
        ),
    ];
    for (at, step) in steps.iter().enumerate() {
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            ui.add_space(disclosure::BODY_INDENT);
            ui.label(kit::text(
                format!("{}.", at + 1),
                size::CAPTION + 0.5,
                kit::MEDIUM,
                theme::text_tertiary(),
            ));
            ui.add(
                egui::Label::new(kit::text(
                    *step,
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(disclosure::BODY_INDENT);
        kit::open_button(ui, tr!("Open Flex Web Service"), FLEX_TOKEN_URL);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_query_id_reaches_the_field_once() {
        let mut state = IbkrSettingsState::default();
        let snapshot = IbkrSnapshot {
            query_id: "123456".to_owned(),
            ..IbkrSnapshot::default()
        };
        state.load(&snapshot);
        assert_eq!(state.query_draft, "123456");
        // Typing is not overwritten by a later frame.
        state.query_draft = "typing".to_owned();
        state.load(&snapshot);
        assert_eq!(state.query_draft, "typing");
    }

    #[test]
    fn a_handed_over_token_is_emptied_once_the_store_has_it() {
        let mut state = IbkrSettingsState {
            token_draft: "TOKEN123".to_owned(),
            token_pending: true,
            ..IbkrSettingsState::default()
        };
        state.settle_token(&IbkrSnapshot {
            token_saved: false,
            ..IbkrSnapshot::default()
        });
        assert_eq!(state.token_draft, "TOKEN123", "still waiting");
        state.settle_token(&IbkrSnapshot {
            token_saved: true,
            ..IbkrSnapshot::default()
        });
        assert!(state.token_draft.is_empty());
        assert!(!state.token_pending);
    }

    #[test]
    fn a_token_the_store_refused_keeps_the_text_to_try_again() {
        let mut state = IbkrSettingsState {
            token_draft: "TOKEN123".to_owned(),
            token_pending: true,
            ..IbkrSettingsState::default()
        };
        state.settle_token(&IbkrSnapshot {
            token_saved: true,
            token_problem: Some("the keychain refused".to_owned()),
            ..IbkrSnapshot::default()
        });
        assert_eq!(state.token_draft, "TOKEN123");
        assert!(!state.token_pending);
    }

    #[test]
    fn the_card_starts_open_while_not_set_up_and_folded_once_it_is() {
        let ready = IbkrSnapshot {
            query_id: "123456".to_owned(),
            token_saved: true,
            ..IbkrSnapshot::default()
        };
        let mut state = IbkrSettingsState::default();
        assert!(state.is_open(&IbkrSnapshot::default()));
        // The answer picked at the first draw stays, even after the token removes itself.
        assert!(state.is_open(&IbkrSnapshot::default()));

        let mut ready_state = IbkrSettingsState::default();
        assert!(!ready_state.is_open(&ready));
        assert!(!ready_state.is_open(&IbkrSnapshot::default()));
        // A click unfolds it, and that choice lasts too.
        ready_state.open = Some(true);
        assert!(ready_state.is_open(&ready));
    }

    /// The card with the steps unfolded, as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo
    /// test --lib settings_ibkr_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib settings_ibkr_gallery -- --ignored"]
    fn settings_ibkr_gallery() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::window::{
            SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell,
        };
        use crate::ui::theme::{AppTheme, apply};
        use eframe::egui::{UiBuilder, vec2};
        use std::time::Duration;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - vec2(SIDEBAR_WIDTH, 0.0));
            apply(&screen.ctx, app_theme);
            // The mark is an image: like the live brokers' gallery, give the loader a moment.
            egui_extras::install_image_loaders(&screen.ctx);
            let snapshot = IbkrSnapshot {
                query_id: "123456".to_owned(),
                token_saved: true,
                ..IbkrSnapshot::default()
            };
            let mut state = IbkrSettingsState {
                help_open: true,
                open: Some(true),
                ..IbkrSettingsState::default()
            };
            let mut actions = Vec::new();
            let mut draw = |screen: &mut Screen, state: &mut IbkrSettingsState| {
                screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(
                        &mut page,
                        SettingsSection::Brokers,
                        "Connect a broker to trade for real from your charts. Read-only broker statements and paper trading are separate.",
                        |ui| card(ui, state, &snapshot, &mut actions),
                    );
                })
            };
            draw(&mut screen, &mut state);
            std::thread::sleep(Duration::from_millis(300));
            draw(&mut screen, &mut state);
            let output = draw(&mut screen, &mut state);
            assert!(
                crate::ui::render_tests::Screen::truncated_text(&output).is_empty(),
                "{:?}",
                crate::ui::render_tests::Screen::truncated_text(&output)
            );
            if gallery_dir().is_some() {
                screen.save(&format!("settings-ibkr-{name}"), output);
            }
            state.open = Some(false);
            draw(&mut screen, &mut state);
            let folded = draw(&mut screen, &mut state);
            if gallery_dir().is_some() {
                screen.save(&format!("settings-ibkr-folded-{name}"), folded);
            }
        }
    }
}
