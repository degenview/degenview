//! The Flex query id and the Flex token, and where IBKR's site shows both. The card is a Settings
//! page's: its fields save as they are typed, so closing the tab loses nothing, and the token itself
//! is in the Keychain, never drawn.

use super::Ibkr;
use crate::host::ibkr::{IbkrHost, IbkrSnapshot};
use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, Tone, disclosure, field, size};
use crate::ui::theme;
use eframe::egui::{self, Align, Layout, Ui};

/// Where IBKR keeps the queries a statement is built from, and the token it is read with.
const FLEX_QUERIES_URL: &str =
    "https://www.interactivebrokers.com/portal/#/performanceandstatements/flex.htm";
const FLEX_TOKEN_URL: &str =
    "https://www.interactivebrokers.com/portal/#/performanceandstatements/flex3.htm";

/// The card: what is saved, the two fields, and the steps that find both on IBKR's site.
pub(super) fn card(ui: &mut Ui, page: &mut Ibkr, host: &mut IbkrHost, snapshot: &IbkrSnapshot) {
    let mut remove_token = false;
    kit::card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(kit::text(
                tr!("Connection"),
                size::HEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if snapshot.token_saved {
                    kit::status_badge(ui, tr!("Token saved"), Tone::Good);
                } else {
                    kit::status_badge(ui, tr!("No token"), Tone::Neutral);
                }
            });
        });
        ui.add_space(10.0);
        let query = field(
            ui,
            "ibkr-query-id",
            tr!("Flex query id"),
            Some(tr!(
                "The number beside the query in IBKR's Flex Web Service configuration."
            )),
            tr!("123456"),
            &mut page.query_draft,
            false,
        );
        page.query_autosave.watch(&query, false);
        ui.add_space(12.0);
        let token = kit::stored_secret_field(
            ui,
            "ibkr-token",
            tr!("Flex token"),
            Some(crate::platform::ibkr_token_hint()),
            tr!("Paste the token"),
            &mut page.token_draft,
            snapshot.token_saved,
        );
        page.token_autosave.watch(&token, true);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if snapshot.token_saved
                && kit::push_button(ui, Some(Icon::Trash), tr!("Remove token"), true).clicked()
            {
                remove_token = true;
            }
            ui.label(kit::text(
                tr!("Reading a statement changes nothing at IBKR."),
                size::CAPTION + 0.5,
                kit::REGULAR,
                theme::text_secondary(),
            ));
        });
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let response = disclosure::row(
            ui,
            egui::Id::new("ibkr-help"),
            page.help_open,
            tr!("Where do I find the query id and the token?"),
            "",
            &[],
            true,
        );
        if response.clicked() {
            page.help_open = !page.help_open;
        }
        if page.help_open {
            steps(ui);
        }
    });
    let ctx = ui.ctx().clone();
    if page.query_autosave.due(&ctx) {
        let query = page.query_draft.clone();
        host.set_query_id(&query);
    }
    // A token is saved once its field is left, and the field is emptied straight after: the saved
    // one is never drawn back into it. An empty field never removes the token, which is what the
    // button beside it is for.
    if !page.token_draft.trim().is_empty() && page.token_autosave.due(&ctx) {
        let token = page.token_draft.trim().to_owned();
        host.set_token(&token);
        if host.snapshot().token_saved {
            page.token_draft.clear();
        }
    }
    if remove_token {
        host.remove_token();
    }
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
        kit::open_button(ui, tr!("Open Flex Queries"), FLEX_QUERIES_URL);
        ui.add_space(8.0);
        kit::open_button(ui, tr!("Open Flex Web Service"), FLEX_TOKEN_URL);
    });
}
