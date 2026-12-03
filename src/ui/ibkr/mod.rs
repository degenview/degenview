//! The IBKR tab: what the account holds, read from an IBKR Flex statement, and the query id and
//! token it is read with. Read-only: the tab lists the positions and the charts of those stocks
//! draw a line at what they cost. Nothing here places an order.
//!
//! The statement lives in `host::ibkr`, which owns the fetch, the statement last read and the token
//! in the Keychain. The tab keeps only what is being typed, and asks the host to save it as a
//! Settings page does, so closing the tab loses nothing.

mod positions;

use crate::clock::now_ms;
use crate::host::ibkr::{IbkrHost, IbkrSnapshot};
use crate::i18n::{tr, tr_n};
use crate::service::notify::Notify;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, Autosave, Tone, field, time_text::relative_time};
use crate::ui::theme;
use degenview_broker_core::ParsedPositions;
use eframe::egui::{self, Align, Layout, Ui, UiBuilder};

/// What the tab's buttons ask for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarAction {
    Refresh,
}

type BarItem = kit::bar::Item<BarAction, ()>;
type BarButton = kit::bar::Button<BarAction, ()>;

/// The width the page keeps its content in, so a wide window keeps a readable line length.
const CONTENT_MAX_WIDTH: f32 = 1120.0;
/// The room the page keeps beside its content.
const PAGE_MARGIN: f32 = 16.0;
/// The width of the "not charted" list, when the statement has rows that are not shares.
const SKIPPED_WIDTH: f32 = 260.0;

/// Per-window state for the IBKR tab: the fields being typed, and when they are to be saved. The
/// statement, the token and what went wrong stay in the host.
pub struct IbkrTab {
    id: u64,
    /// Whether the saved query id has been read into its field.
    loaded: bool,
    query_draft: String,
    /// A token being typed. It is handed to the host and the field emptied: the saved token is
    /// never drawn (the field shows a mask instead), and typing nothing never removes it.
    token_draft: String,
    query_autosave: Autosave,
    token_autosave: Autosave,
}

impl IbkrTab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            loaded: false,
            query_draft: String::new(),
            token_draft: String::new(),
            query_autosave: Autosave::default(),
            token_autosave: Autosave::default(),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn title(&self) -> String {
        tr!("IBKR").to_owned()
    }

    /// Reads the saved query id into its field the first time the tab is drawn.
    fn load(&mut self, snapshot: &IbkrSnapshot) {
        if !self.loaded {
            self.loaded = true;
            snapshot.query_id.clone_into(&mut self.query_draft);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, host: &mut IbkrHost) {
        let ctx = ui.ctx().clone();
        let snapshot = host.snapshot();
        self.load(&snapshot);
        let mut refresh = false;

        egui::Panel::top(egui::Id::new(("ibkr-bar", self.id)))
            .exact_size(kit::bar::HEIGHT)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| {
                let (left, right) = bar_items(&snapshot);
                refresh = kit::bar::show(ui, &left, &right, |_, _, _, _| {})
                    .contains(&BarAction::Refresh);
            });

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

        egui::Panel::top(egui::Id::new(("ibkr-connection", self.id)))
            .frame(
                egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 12,
                        bottom: 10,
                    }),
            )
            .show(ui, |ui| {
                centred(ui, |ui| {
                    if self.connection(ui, host, &snapshot) {
                        refresh = true;
                    }
                    ui.add_space(8.0);
                    ui.label(kit::text(
                        statement_note(&snapshot),
                        kit::size::CAPTION + 0.5,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            });

        if let Some(report) = &snapshot.report
            && !(report.skipped.is_empty() && report.unreadable == 0)
        {
            egui::Panel::right(egui::Id::new(("ibkr-skipped", self.id)))
                .exact_size(SKIPPED_WIDTH)
                .frame(
                    egui::Frame::new()
                        .fill(theme::chrome())
                        .inner_margin(egui::Margin::same(14)),
                )
                .show(ui, |ui| positions::not_charted(ui, report));
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(egui::Margin::same(8)),
            )
            .show(ui, |ui| match &snapshot.report {
                Some(report) if !report.positions.is_empty() => {
                    // The table is the page's content, in the column of the fields above it: a wide
                    // window must not stretch its one long column across the whole tab.
                    centred(ui, |ui| {
                        positions::table(ui, &report.positions);
                        fills_note(ui, report);
                    });
                }
                _ => {
                    let area = ui.max_rect();
                    let (icon, title, detail) = no_table(&snapshot);
                    centred(ui, |ui| kit::empty_state(ui, area, icon, &title, &detail));
                }
            });

        if refresh {
            host.refresh(Notify::from(&ctx));
            ui.ctx().request_repaint();
        }
    }

    /// The query id and the token. Returns whether the saved token is to be removed.
    fn connection(&mut self, ui: &mut Ui, host: &mut IbkrHost, snapshot: &IbkrSnapshot) -> bool {
        let mut remove_token = false;
        kit::card_frame(false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(kit::text(
                    tr!("Connection"),
                    kit::size::HEADLINE,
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
                &mut self.query_draft,
                false,
            );
            self.query_autosave.watch(&query, false);
            ui.add_space(12.0);
            let token = kit::stored_secret_field(
                ui,
                "ibkr-token",
                tr!("Flex token"),
                Some(crate::platform::ibkr_token_hint()),
                tr!("Paste the token"),
                &mut self.token_draft,
                snapshot.token_saved,
            );
            self.token_autosave.watch(&token, true);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if snapshot.token_saved
                    && kit::push_button(ui, Some(Icon::Trash), tr!("Remove token"), true).clicked()
                {
                    remove_token = true;
                }
                ui.label(kit::text(
                    tr!("Reading a statement changes nothing at IBKR."),
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
        });
        let ctx = ui.ctx().clone();
        if self.query_autosave.due(&ctx) {
            let query = self.query_draft.clone();
            host.set_query_id(&query);
        }
        // A token is saved once its field is left, and the field is emptied straight after: the
        // saved one is never drawn back into it. An empty field never removes the token, which is
        // what the button beside it is for.
        if !self.token_draft.trim().is_empty() && self.token_autosave.due(&ctx) {
            let token = self.token_draft.trim().to_owned();
            host.set_token(&token);
            if host.snapshot().token_saved {
                self.token_draft.clear();
            }
        }
        if remove_token {
            host.remove_token();
        }
        remove_token
    }
}

/// The bar's items: Refresh, which asks IBKR for the statement, at the right.
fn bar_items(snapshot: &IbkrSnapshot) -> (Vec<BarItem>, Vec<BarItem>) {
    let tip = if snapshot.is_connected() {
        tr!("Ask IBKR for the Flex statement again")
    } else {
        tr!("Set the Flex query id and the token first")
    };
    (
        Vec::new(),
        vec![BarItem::Button(
            BarButton::new("ibkr-refresh", tip)
                .icon(Icon::Repeat)
                .label(tr!("Refresh"))
                .busy(snapshot.reading)
                .enabled(snapshot.is_connected() && !snapshot.reading)
                .on_click(BarAction::Refresh),
        )],
    )
}

/// The line under the fields: what the statement is and how old it is. One being fetched says so,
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

/// A sentence about the statement's fills, after the one that says what the statement is: an
/// account that has closed everything still trades, and its charts still show where.
fn with_fills(detail: String, report: &ParsedPositions) -> String {
    if report.trades.is_empty() {
        return detail;
    }
    crate::i18n::join_sentences(&[
        detail,
        tr!("Its fills are drawn on the charts of those stocks.").to_owned(),
    ])
}
/// What became of the statement's fills, under the table: each fill of a share is an arrow on that
/// stock's chart, and the rest is counted rather than dropped in silence.
fn fills_note(ui: &mut Ui, report: &ParsedPositions) {
    for line in fill_lines(report) {
        ui.add_space(4.0);
        ui.label(kit::text(
            line,
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    }
}

/// The captions [`fills_note`] writes, in the language in use: a statement with no fills and no
/// options says nothing at all.
fn fill_lines(report: &ParsedPositions) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    if !report.trades.is_empty() {
        lines.push(tr_n!(
            report.trades.len(),
            "{count} fill is drawn on the chart of its stock.",
            "{count} fills are drawn on the charts of their stocks."
        ));
    }
    if let Some(line) = options_line(report) {
        lines.push(line);
    }
    if report.trades_skipped > 0 {
        lines.push(tr_n!(
            report.trades_skipped,
            "{count} fill is not a share and has no chart.",
            "{count} fills are not shares and have no chart."
        ));
    }
    lines
}

/// The caption counting the options the statement holds short, when it holds any: each is drawn on
/// its underlying's chart, from its strike to where the trade breaks even.
fn options_line(report: &ParsedPositions) -> Option<String> {
    (!report.options.is_empty()).then(|| {
        tr_n!(
            report.options.len(),
            "{count} sold option is drawn at its strike on its stock's chart.",
            "{count} sold options are drawn at their strikes on their stocks' charts."
        )
    })
}

/// What the centre says when there is no table to draw. A statement that arrived and held no shares
/// is never shown as one that was never asked for: it says what it did carry, since a query set up
/// for another section is the usual reason for an empty account, and the tab is the only place that
/// can tell the two apart.
fn no_table(snapshot: &IbkrSnapshot) -> (Icon, String, String) {
    let Some(report) = &snapshot.report else {
        return (
            Icon::Briefcase,
            tr!("No IBKR Positions").to_owned(),
            tr!(
                "Set the Flex query id and the Flex token, then refresh. Positions appear here, \
                 and charts of those stocks draw a line at what you paid."
            )
            .to_owned(),
        );
    };
    // A statement whose only holdings are the options the account sold still draws something: the
    // centre says where, rather than reading like an account that holds nothing or an empty table.
    if let Some(detail) = options_line(report) {
        return (
            Icon::Briefcase,
            tr!("No shares in the statement").to_owned(),
            with_fills(detail, report),
        );
    }
    if !report.skipped.is_empty() {
        return (
            Icon::List,
            tr!("No shares in the statement").to_owned(),
            tr!(
                "Every row it carried is listed at the right, with the reason it cannot be charted."
            )
            .to_owned(),
        );
    }
    if report.unreadable > 0 {
        return (
            Icon::TriangleFill,
            tr!("The statement's rows could not be read").to_owned(),
            tr_n!(
                report.unreadable,
                "{count} row came without the header that names its columns, so no share could be \
                 matched to it.",
                "{count} rows came without the header that names their columns, so no share could \
                 be matched to them."
            )
            .to_owned(),
        );
    }
    if report.has_positions_section() {
        return (
            Icon::Briefcase,
            tr!("The statement holds no open positions").to_owned(),
            with_fills(
                tr!(
                    "Its Open Positions section has no rows: the account held nothing on the \
                     statement's report date."
                )
                .to_owned(),
                report,
            ),
        );
    }
    let carried: Vec<&str> = report.section_names().collect();
    let detail = if carried.is_empty() {
        tr!(
            "The query carries no section this app reads. Ask for an Open Positions section, in \
             the CSV format, on IBKR's site, then refresh."
        )
        .to_owned()
    } else {
        tr!(
            "The query carries {sections}. Ask for an Open Positions section, in the CSV format, \
             on IBKR's site, then refresh.",
            sections = carried.join(", ")
        )
        .to_owned()
    };
    (
        Icon::TriangleFill,
        tr!("The statement has no Open Positions section").to_owned(),
        with_fills(detail, report),
    )
}

/// Runs `content` in the page's centred column, inset from the window's edges.
fn centred<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let full = ui.max_rect();
    let width = full.width().min(CONTENT_MAX_WIDTH) - 2.0 * PAGE_MARGIN;
    let left = full.center().x - width / 2.0;
    let column = egui::Rect::from_min_max(
        egui::pos2(left, full.top()),
        egui::pos2(left + width, full.bottom()),
    );
    ui.scope_builder(UiBuilder::new().max_rect(column), content)
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_broker_core::{ParsedPositions, Skipped};
    use std::sync::Arc;

    fn statement(parsed: ParsedPositions) -> IbkrSnapshot {
        IbkrSnapshot {
            report: Some(Arc::new(parsed)),
            ..IbkrSnapshot::default()
        }
    }

    fn carried(sections: &[&str]) -> ParsedPositions {
        ParsedPositions {
            sections: sections.iter().map(|name| (*name).to_owned()).collect(),
            ..ParsedPositions::default()
        }
    }

    /// One fill of `symbol`, at `price`.
    fn fill(symbol: &str, price: f64) -> degenview_broker_core::Trade {
        degenview_broker_core::Trade {
            account: "U1234567".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            category: degenview_broker_core::AssetCategory::Stock,
            currency: "USD".to_owned(),
            side: degenview_broker_core::TradeSide::Buy,
            quantity: 10.0,
            price,
            at_ms: 1_770_126_000_000,
        }
    }

    #[test]
    fn a_statement_never_read_asks_for_the_query_id_and_the_token() {
        let (_, title, detail) = no_table(&IbkrSnapshot::default());
        assert_eq!(title, tr!("No IBKR Positions"));
        assert!(detail.contains("Flex"), "{detail}");
    }

    #[test]
    fn a_query_that_asks_for_another_section_names_what_it_did_carry() {
        let (_, title, detail) = no_table(&statement(carried(&["Trades", "Cash Report"])));
        assert_eq!(title, tr!("The statement has no Open Positions section"));
        assert!(detail.contains("Trades"), "{detail}");
        assert!(detail.contains("Cash Report"), "{detail}");
    }

    #[test]
    fn a_statement_with_nothing_in_it_says_so_rather_than_naming_a_gap() {
        let (_, title, detail) = no_table(&statement(carried(&[])));
        assert_eq!(title, tr!("The statement has no Open Positions section"));
        assert!(!detail.contains("{sections}"), "{detail}");
    }

    #[test]
    fn an_empty_positions_section_is_not_the_same_as_a_missing_one() {
        let empty = no_table(&statement(carried(&["Open Positions", "Trades"]))).1;
        let missing = no_table(&statement(carried(&["Trades"]))).1;
        assert_eq!(empty, tr!("The statement holds no open positions"));
        assert_ne!(empty, missing);
    }

    #[test]
    fn rows_that_are_not_shares_point_at_the_list_beside_the_table() {
        let parsed = ParsedPositions {
            skipped: vec![Skipped {
                symbol: "AAPL  260116C00200000".to_owned(),
                category: degenview_broker_core::AssetCategory::Other("OPT".to_owned()),
                reason: degenview_broker_core::SkipReason::NotAChartable,
            }],
            ..carried(&["Open Positions"])
        };
        let (_, title, detail) = no_table(&statement(parsed));
        assert_eq!(title, tr!("No shares in the statement"));
        assert!(detail.contains("right"), "{detail}");
    }

    #[test]
    fn rows_without_a_header_are_reported_before_an_empty_statement() {
        let parsed = ParsedPositions {
            unreadable: 3,
            ..carried(&["Open Positions"])
        };
        let (_, title, detail) = no_table(&statement(parsed));
        assert_eq!(title, tr!("The statement's rows could not be read"));
        assert!(detail.contains('3'), "{detail}");
    }

    /// A statement of fills alone holds no positions: the tab says so, and says where the fills
    /// went, rather than looking like an account that never traded.
    #[test]
    fn a_statement_of_fills_alone_says_the_charts_hold_them() {
        let parsed = ParsedPositions {
            trades: vec![fill("HIMS", 16.0)],
            ..carried(&["Trades"])
        };
        let (_, title, detail) = no_table(&statement(parsed));
        assert_eq!(title, tr!("The statement has no Open Positions section"));
        assert!(
            detail.contains(tr!("Its fills are drawn on the charts of those stocks.")),
            "{detail}"
        );
    }

    #[test]
    fn the_fills_drawn_and_the_fills_without_a_chart_are_counted_apart() {
        let report = ParsedPositions {
            trades: vec![fill("HIMS", 16.0), fill("AAPL", 190.0)],
            trades_skipped: 1,
            ..carried(&["Trades"])
        };
        let lines = fill_lines(&report);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with('2'), "{lines:?}");
        assert!(lines[1].starts_with('1'), "{lines:?}");
        // A statement with no fills of any kind has nothing to say about them.
        assert!(fill_lines(&carried(&["Open Positions"])).is_empty());
    }
    /// One option the account sold of `symbol`, at `strike`.
    fn sold(symbol: &str, strike: f64) -> degenview_broker_core::SoldOption {
        degenview_broker_core::SoldOption {
            underlying: symbol.to_owned(),
            symbol: format!("{symbol:<6}260116C{:08.0}", strike * 1000.0),
            conid: None,
            right: degenview_broker_core::OptionRight::Call,
            strike,
            expiry_ms: 1_800_029_000_000,
            contracts: 1.0,
            premium: 4.5,
            currency: "USD".to_owned(),
            sold_at_ms: None,
            closed_at_ms: None,
            bought_back: None,
        }
    }

    /// A statement of options alone is not an account that holds nothing: the centre says the
    /// options are drawn on their stocks' charts.
    #[test]
    fn a_statement_of_sold_options_says_where_they_are_drawn() {
        let parsed = ParsedPositions {
            options: vec![sold("AAPL", 210.0)],
            ..carried(&["Open Positions"])
        };
        let (_, title, detail) = no_table(&statement(parsed));
        assert_eq!(title, tr!("No shares in the statement"));
        assert!(
            !detail.contains(tr!(
                "Its Open Positions section has no rows: the account held nothing on the \
                 statement's report date."
            )),
            "not the empty account's sentence: {detail}"
        );
    }

    /// The options a chart draws are counted under the table, in the language in use.
    #[test]
    fn the_options_drawn_are_counted_under_the_table() {
        let report = ParsedPositions {
            options: vec![sold("AAPL", 210.0), sold("AAPL", 220.0)],
            ..carried(&[])
        };
        let lines = fill_lines(&report);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with('2'), "{lines:?}");
        // A statement that holds none of them says nothing about them.
        assert!(fill_lines(&carried(&["Open Positions"])).is_empty());
    }
}
