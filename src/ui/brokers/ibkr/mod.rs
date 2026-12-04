//! IBKR's page in the Broker section: what the account was worth, the statement it last sent, the
//! query id and token it is read with, and the steps that find both on IBKR's site. Read-only: the
//! page states the account's value, lists what it holds, the options it is still short and the fills
//! it made, and a chart of one of those stocks draws a line at what it cost. Nothing here places an
//! order.
//!
//! The statement lives in `host::ibkr`, which owns the fetch, the statement last read and the token
//! in the Keychain. The page keeps only what is being typed, and asks the host to save it as a
//! Settings page does, so closing the tab loses nothing.

mod bonds;
mod connect;
mod not_charted;
mod option_fills;
mod positions;
mod sold_options;
mod summary;
mod trades;

use super::{Broker, PAGE_MARGIN, centred};
use crate::clock::now_ms;
use crate::host::ibkr::{IbkrHost, IbkrSnapshot};
use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, Autosave, size, time_text::relative_time};
use crate::ui::settings::card;
use crate::ui::theme;
use eframe::egui::{self, ScrollArea, Ui};

/// What the page keeps between frames: the fields being typed, and whether the steps and the rows
/// with no chart are unfolded.
pub(super) struct Ibkr {
    id: u64,
    /// Whether the saved query id has been read into its field.
    loaded: bool,
    query_draft: String,
    /// A token being typed. It is handed to the host and the field emptied: the saved token is
    /// never drawn (the field shows a mask instead), and typing nothing never removes it.
    token_draft: String,
    query_autosave: Autosave,
    token_autosave: Autosave,
    /// Whether the steps that find the query id and the token are unfolded.
    help_open: bool,
    /// Whether the rows the statement carried that no chart takes are unfolded.
    skips_open: bool,
}

impl Ibkr {
    pub(super) fn new(id: u64) -> Self {
        Self {
            id,
            loaded: false,
            query_draft: String::new(),
            token_draft: String::new(),
            query_autosave: Autosave::default(),
            token_autosave: Autosave::default(),
            help_open: false,
            skips_open: false,
        }
    }

    /// Reads the saved query id into its field the first time the page is drawn.
    fn load(&mut self, snapshot: &IbkrSnapshot) {
        if !self.loaded {
            self.loaded = true;
            snapshot.query_id.clone_into(&mut self.query_draft);
        }
    }

    pub(super) fn page(
        &mut self,
        ui: &mut Ui,
        host: &mut IbkrHost,
        snapshot: &IbkrSnapshot,
        broker: Broker,
    ) {
        self.load(snapshot);
        if let Some(problem) = snapshot.problem.clone() {
            egui::Panel::top(egui::Id::new(("ibkr-problem", self.id)))
                .frame(
                    egui::Frame::new()
                        .fill(theme::background())
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 16,
                            top: 12,
                            bottom: 0,
                        }),
                )
                .show(ui, |ui| {
                    centred(ui, |ui| {
                        kit::notice_card(
                            ui,
                            Icon::TriangleFill,
                            kit::ORANGE,
                            tr!("The statement could not be read"),
                            Some(&problem),
                            None,
                        );
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(egui::Margin::same(8)),
            )
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("ibkr-page", self.id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        centred(ui, |ui| self.body(ui, host, snapshot, broker));
                    });
            });
    }

    /// The page, from its heading down: what the statement is, the fields it is read with, what the
    /// account was worth, and the tables the statement fills — the positions it holds, the shares it
    /// traded, the contracts it bought and sold and the bonds it traded.
    fn body(&mut self, ui: &mut Ui, host: &mut IbkrHost, snapshot: &IbkrSnapshot, broker: Broker) {
        ui.add_space(PAGE_MARGIN);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(kit::text(
            broker.name(),
            size::TITLE2,
            kit::BOLD,
            theme::text_primary(),
        ));
        ui.add_space(4.0);
        ui.label(kit::text(
            statement_note(snapshot),
            size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.add_space(14.0);
        connect::card(ui, self, host, snapshot);
        ui.add_space(18.0);
        // What the account was worth, above the positions that add up to it. A statement whose query
        // does not ask for the summary leaves the page exactly as it was.
        if summary::card(ui, snapshot) {
            ui.add_space(18.0);
        }

        let Some(report) = &snapshot.report else {
            let area =
                egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 220.0));
            kit::empty_state(
                ui,
                area,
                Icon::Briefcase,
                tr!("No statement yet"),
                tr!(
                    "Set the Flex query id and the Flex token, then refresh. The positions and the \
                     fills of the statement appear here, and charts of those stocks draw a line at \
                     what they cost."
                ),
            );
            ui.advance_cursor_after_rect(area);
            return;
        };

        card::section_title(ui, tr!("Current positions"), None);
        if report.positions.is_empty() {
            positions::empty(ui, report);
        } else {
            positions::table(ui, &report.positions);
        }
        // The options the account is still short sit beside the positions they were sold against:
        // the chart draws each as a band, and this is the list of what is open now.
        if sold_options::any_open(report) {
            ui.add_space(20.0);
            card::section_title(
                ui,
                tr!("Options sold"),
                Some(tr!(
                    "The contracts the account is still short, soonest expiry first; distance is \
                     from the statement's mark."
                )),
            );
            sold_options::table(ui, report, now_ms());
        }
        ui.add_space(20.0);
        card::section_title(
            ui,
            tr!("Past trades"),
            Some(tr!("The fills the statement carries, newest first.")),
        );
        if report.trades.is_empty() {
            trades::empty(ui, report);
        } else {
            trades::table(ui, &report.trades);
        }
        // The contracts are a table of their own: a premium is not a share's price, and a statement
        // of shares only leaves the section out, rather than draw a table with no rows.
        if !report.option_fills.is_empty() {
            ui.add_space(20.0);
            card::section_title(
                ui,
                tr!("Option fills"),
                Some(tr!(
                    "The contracts the statement bought and sold, newest first."
                )),
            );
            option_fills::table(ui, &report.option_fills);
        }
        // Bonds too, and for the same reason: a bond is quoted as a percentage of its face value.
        if !report.bond_fills.is_empty() {
            ui.add_space(20.0);
            card::section_title(
                ui,
                tr!("Bond fills"),
                Some(tr!(
                    "The bonds the statement bought and sold, newest first, each priced as a \
                     percentage of its face value."
                )),
            );
            bonds::table(ui, &report.bond_fills);
        }
        trades::notes(ui, report);
        if !report.skipped.is_empty() || report.unreadable > 0 {
            ui.add_space(10.0);
            not_charted::section(ui, report, &mut self.skips_open);
        }
    }
}

/// What the bar's Refresh button says it will do: the statement is IBKR's, and the two settings it
/// is read with are its Flex ones.
pub(super) fn refresh_tip(snapshot: &IbkrSnapshot) -> String {
    if snapshot.is_connected() {
        tr!("Ask IBKR for the Flex statement again").to_owned()
    } else {
        tr!("Set the Flex query id and the token first").to_owned()
    }
}

/// The line under the heading: what the statement is and how old it is. One being fetched says so,
/// since IBKR can take half a minute to build one.
fn statement_note(snapshot: &IbkrSnapshot) -> String {
    if snapshot.reading {
        return tr!("Reading the statement…").to_owned();
    }
    let Some(report) = &snapshot.report else {
        return if snapshot.is_connected() {
            tr!("Refresh to read the statement.").to_owned()
        } else {
            tr!("No statement has been read yet.").to_owned()
        };
    };
    let read = match snapshot.read_at {
        Some(at) => relative_time(now_ms(), at),
        None => tr!("at an unknown time").to_owned(),
    };
    match report.account() {
        Some(account) => tr!("{account} · read {when}", account = account, when = read),
        None => tr!("Read {when}", when = read),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_never_read_asks_for_the_query_id_and_the_token() {
        assert_eq!(
            statement_note(&IbkrSnapshot::default()),
            tr!("No statement has been read yet.")
        );
        let ready = IbkrSnapshot {
            query_id: "123456".to_owned(),
            token_saved: true,
            ..IbkrSnapshot::default()
        };
        assert_eq!(
            statement_note(&ready),
            tr!("Refresh to read the statement.")
        );
    }

    #[test]
    fn a_statement_being_read_says_so_rather_than_how_old_the_last_one_is() {
        let snapshot = IbkrSnapshot {
            reading: true,
            read_at: Some(now_ms()),
            ..IbkrSnapshot::default()
        };
        assert_eq!(statement_note(&snapshot), tr!("Reading the statement…"));
    }

    /// The page with the steps unfolded, as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo
    /// test --lib broker_help_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib broker_help_gallery -- --ignored"]
    fn broker_help_gallery() {
        use crate::service::keychain::api_keys::MemoryBackend;
        use crate::service::keychain::flex_token::FlexTokenStore;
        use crate::store::Store;
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{AppTheme, apply};
        use eframe::egui::vec2;
        use std::sync::{Arc, Mutex};
        let store = Arc::new(Mutex::new(
            Store::open_in_memory().expect("in-memory store"),
        ));
        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        let mut host = IbkrHost::new(store, tokens, crate::host::ibkr::no_rates());
        let snapshot = host.snapshot();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1000.0, 700.0));
            apply(&screen.ctx, app_theme);
            let mut page = Ibkr::new(1);
            page.help_open = true;
            screen.run(Vec::new(), |ui| {
                page.page(ui, &mut host, &snapshot, Broker::InteractiveBrokers);
            });
            let output = screen.run(Vec::new(), |ui| {
                page.page(ui, &mut host, &snapshot, Broker::InteractiveBrokers);
            });
            if gallery_dir().is_some() {
                screen.save(&format!("broker-help-{name}"), output);
            }
        }
    }
}
