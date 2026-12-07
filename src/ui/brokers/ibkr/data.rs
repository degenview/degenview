//! What the Flex query carried: every section, how many rows it holds and the columns under its
//! header, including the sections this app has no table for.
//!
//! Read-only and in memory: the panel says what arrived, and nothing here writes a statement down
//! or decides what a view shows. The typed tables under it are still what the page lists.

use super::data_table;
use super::table_cache::TableCache;
use crate::host::ibkr::IbkrSnapshot;
use crate::i18n::{tr, tr_n};
use crate::model::statement::columns::{SectionColumns, column_key};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, sheet, size};
use crate::ui::theme;
use degenview_broker_core::{Report, is_read_section};
use eframe::egui::{self, Ui};
use std::collections::BTreeSet;

/// What the panel keeps between frames: which section the table below it shows, which sections
/// have their column list unfolded, and the column chooser while it is open. All are kept by name
/// so a refresh keeps the choice.
#[derive(Default)]
pub(super) struct DataState {
    selected: Option<String>,
    columns_open: BTreeSet<String>,
    chooser: Option<Chooser>,
}

/// The column chooser being edited: its section, and the choices the sheet changes.
struct Chooser {
    section: String,
    choices: SectionColumns,
}

/// What the panel asks the host to save.
pub(super) struct DataChange {
    pub section: String,
    pub choices: SectionColumns,
}

/// What one frame of the panel produced.
pub(super) struct PanelOutcome {
    pub drawn: bool,
    pub change: Option<DataChange>,
}

/// The panel, under the page's heading. `drawn` is false when no statement has been read, so the
/// page leaves the room it would have taken rather than draw an empty card.
pub(super) fn panel(
    ui: &mut Ui,
    snapshot: &IbkrSnapshot,
    state: &mut DataState,
    cache: &mut TableCache,
) -> PanelOutcome {
    let Some(report) = &snapshot.report else {
        // A statement written down before the report was kept: the typed page is unchanged, and
        // the next refresh fills the panel.
        if snapshot.positions.is_some() && snapshot.is_connected() {
            ui.label(kit::text(
                tr!("Refresh to see every section and column the query carries."),
                size::CAPTION + 0.5,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            return PanelOutcome {
                drawn: true,
                change: None,
            };
        }
        return PanelOutcome {
            drawn: false,
            change: None,
        };
    };
    crate::ui::settings::card::section_title(
        ui,
        tr!("What this query carries"),
        Some(tr!("The sections and columns the Flex statement returned.")),
    );
    state
        .columns_open
        .retain(|name| report.sections.iter().any(|section| &section.name == name));
    for section in &report.sections {
        let open = state.columns_open.contains(&section.name);
        let rows = tr_n!(section.rows.len(), "{count} row", "{count} rows");
        let columns = tr_n!(section.columns.len(), "{count} column", "{count} columns");
        let response = kit::disclosure::row(
            ui,
            ui.scope_id()
                .with(("ibkr-data-columns", section.name.as_str())),
            open,
            &section.name,
            &rows,
            &[columns],
            true,
        );
        if response.clicked() {
            if open {
                state.columns_open.remove(&section.name);
            } else {
                state.columns_open.insert(section.name.clone());
            }
        }
        if open && !section.columns.is_empty() {
            ui.horizontal_top(|ui| {
                ui.add_space(kit::disclosure::BODY_INDENT);
                ui.add(
                    egui::Label::new(kit::text(
                        section.columns.join(" · "),
                        size::CAPTION + 0.5,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            });
            ui.horizontal(|ui| {
                ui.add_space(kit::disclosure::BODY_INDENT);
                if kit::push_button(ui, Some(Icon::TableTool), tr!("Show as table"), true).clicked()
                {
                    state.selected = Some(section.name.clone());
                }
            });
        }
        if !is_read_section(&section.name) {
            ui.horizontal_top(|ui| {
                ui.add_space(kit::disclosure::BODY_INDENT);
                ui.label(kit::text(
                    tr!("This app does not read this section yet."),
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_tertiary(),
                ));
            });
        }
    }
    table_for_selected(ui, report, snapshot, state, cache);
    let change = draw_chooser(ui.ctx(), state, report);
    PanelOutcome {
        drawn: true,
        change,
    }
}

/// The table under the panel: any section the query carried, with a picker over every section
/// and the columns chooser beside it. An unread section is shown first; a section the page
/// already reads is shown when its row's button asks for it.
fn table_for_selected(
    ui: &mut Ui,
    report: &Report,
    snapshot: &IbkrSnapshot,
    state: &mut DataState,
    cache: &mut TableCache,
) {
    if let Some(name) = &state.selected
        && report.section(name).is_none()
    {
        state.selected = None;
    }
    if state.selected.is_none() {
        if let Some(section) = report
            .sections
            .iter()
            .find(|section| !is_read_section(&section.name))
        {
            state.selected = Some(section.name.clone());
        }
    }
    let Some(mut selected) = state.selected.as_ref().and_then(|name| {
        report
            .sections
            .iter()
            .position(|section| &section.name == name)
    }) else {
        if !report.sections.is_empty() {
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(kit::text(
                    tr!(
                        "Every section in this query is read by the page. Open a section and choose \
                         Show as table to see all its columns."
                    ),
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_tertiary(),
                ))
                .wrap(),
            );
        }
        return;
    };
    let labels: Vec<String> = report
        .sections
        .iter()
        .map(|section| section.name.clone())
        .collect();
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if report.sections.len() > 1
            && let Some(index) = kit::menu_picker_fitted(ui, 140.0, &labels, selected, true)
        {
            selected = index;
            state.selected = Some(report.sections[index].name.clone());
        }
        let section = &report.sections[selected];
        if kit::push_button(ui, Some(Icon::SplitColumns), tr!("Columns"), true).clicked() {
            let choices = snapshot
                .data_columns
                .section(&section.name)
                .cloned()
                .unwrap_or_default()
                .merged(section);
            state.chooser = Some(Chooser {
                section: section.name.clone(),
                choices,
            });
        }
    });
    let section = &report.sections[selected];
    ui.add_space(10.0);
    data_table::table(
        ui,
        section,
        snapshot.data_columns.section(&section.name),
        cache,
        snapshot,
    );
}

/// The column chooser sheet, when it is open. Returns the choices to save when the sheet changed
/// them; Done, Esc, or a section the new statement no longer carries closes it.
fn draw_chooser(ctx: &egui::Context, state: &mut DataState, report: &Report) -> Option<DataChange> {
    let gone = state
        .chooser
        .as_ref()
        .is_some_and(|chooser| report.section(&chooser.section).is_none());
    if gone {
        state.chooser = None;
        return None;
    }
    let Some(section) = state
        .chooser
        .as_ref()
        .and_then(|chooser| report.section(&chooser.section))
    else {
        return None;
    };
    let mut close = false;
    let mut changed = false;
    let (_, escaped) = {
        let chooser = state.chooser.as_mut()?;
        sheet::show_escapable(ctx, egui::Id::unique("ibkr-columns-sheet"), 620.0, |ui| {
            ui.add_space(24.0);
            sheet::inset(ui, |ui| {
                sheet::header(
                    ui,
                    Icon::SplitColumns,
                    tr!("Columns"),
                    tr!(
                        "Choose which columns the table shows, in what order, and what each is \
                         called."
                    ),
                    theme::ACCENT,
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if kit::push_button(ui, None, tr!("Show all"), true).clicked() {
                        for choice in &mut chooser.choices.columns {
                            if !choice.shown {
                                choice.shown = true;
                                changed = true;
                            }
                        }
                    }
                    if kit::push_button(ui, None, tr!("Hide all"), true).clicked() {
                        for choice in &mut chooser.choices.columns {
                            if choice.shown {
                                choice.shown = false;
                                changed = true;
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                kit::divider(ui);
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt(("ibkr-columns", chooser.section.as_str()))
                    .max_height(360.0)
                    .show(ui, |ui| {
                        let count = chooser.choices.columns.len();
                        let last = count.saturating_sub(1);
                        let section_name = chooser.section.clone();
                        for index in 0..count {
                            let mut move_up = false;
                            let mut move_down = false;
                            let mut rename = None;
                            {
                                let choice = &mut chooser.choices.columns[index];
                                let title = choice.title().to_owned();
                                ui.horizontal(|ui| {
                                    ui.set_min_height(32.0);
                                    let shown_before = choice.shown;
                                    kit::switch(ui, &mut choice.shown, &title);
                                    if choice.shown != shown_before {
                                        changed = true;
                                    }
                                    let hint = section
                                        .columns
                                        .iter()
                                        .find(|name| column_key(name) == choice.key)
                                        .cloned()
                                        .unwrap_or_else(|| choice.name.clone());
                                    let mut text = choice.title.clone().unwrap_or_default();
                                    let id = ui.scope_id().with((
                                        "ibkr-column-name",
                                        section_name.as_str(),
                                        index,
                                        choice.key.as_str(),
                                    ));
                                    let response = kit::field_frame(false)
                                        .show(ui, |ui| {
                                            kit::plain_field(
                                                ui,
                                                id,
                                                &mut text,
                                                &hint,
                                                size::BODY,
                                                kit::REGULAR,
                                                240.0,
                                            )
                                        })
                                        .inner;
                                    if response.changed() {
                                        rename = Some(if text.trim().is_empty() {
                                            None
                                        } else {
                                            Some(text)
                                        });
                                        changed = true;
                                    }
                                    let up = ui
                                        .add_enabled_ui(index > 0, |ui| {
                                            icons::button(
                                                ui,
                                                Icon::ChevronUp,
                                                22.0,
                                                theme::text_secondary(),
                                                tr!("Move up"),
                                            )
                                        })
                                        .inner
                                        .clicked();
                                    if up {
                                        move_up = true;
                                    }
                                    let down = ui
                                        .add_enabled_ui(index < last, |ui| {
                                            icons::button(
                                                ui,
                                                Icon::ChevronDown,
                                                22.0,
                                                theme::text_secondary(),
                                                tr!("Move down"),
                                            )
                                        })
                                        .inner
                                        .clicked();
                                    if down {
                                        move_down = true;
                                    }
                                });
                            }
                            if let Some(title) = rename {
                                chooser.choices.columns[index].title = title;
                            }
                            if move_up {
                                chooser.choices.columns.swap(index, index - 1);
                            }
                            if move_down {
                                chooser.choices.columns.swap(index, index + 1);
                            }
                        }
                    });
                let missing = chooser.choices.effective(section).missing;
                if !missing.is_empty() {
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(kit::text(
                            tr!(
                                "Not in this statement: {columns}",
                                columns = missing.join(" · ")
                            ),
                            size::CAPTION + 0.5,
                            kit::REGULAR,
                            theme::text_tertiary(),
                        ))
                        .wrap(),
                    );
                }
            });
            sheet::footer(ui, |ui| {
                if kit::sheet_button(ui, tr!("Done"), true, true).clicked() {
                    close = true;
                }
            });
        })
    };
    let saved = if changed {
        state.chooser.as_ref().map(|chooser| DataChange {
            section: chooser.section.clone(),
            choices: chooser.choices.clone(),
        })
    } else {
        None
    };
    if close || escaped {
        state.chooser = None;
    }
    saved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::{Cell, Report, Section};
    use eframe::egui::vec2;
    use std::sync::Arc;

    fn report() -> Report {
        Report {
            sections: vec![
                Section {
                    name: "Open Positions".to_owned(),
                    columns: vec!["Symbol".to_owned(), "Position".to_owned()],
                    rows: vec![vec![
                        Cell::Text("AAPL".to_owned()),
                        Cell::Text("10".to_owned()),
                    ]],
                },
                Section {
                    name: "Cash Transactions".to_owned(),
                    columns: vec!["ReportDate".to_owned(), "Amount".to_owned()],
                    rows: vec![
                        vec![
                            Cell::Text("2026-12-02".to_owned()),
                            Cell::Text("12.34".to_owned()),
                        ],
                        vec![Cell::Text("2026-12-03".to_owned()), Cell::Empty],
                    ],
                },
            ],
        }
    }

    fn draw_with(snapshot: &IbkrSnapshot, state: &mut DataState) -> Vec<String> {
        let mut screen = Screen::new(vec2(900.0, 700.0));
        let mut cache = TableCache::default();
        let output = screen.run(Vec::new(), |ui| {
            panel(ui, snapshot, state, &mut cache);
        });
        Screen::words(&output)
    }

    fn draw(snapshot: &IbkrSnapshot) -> Vec<String> {
        draw_with(snapshot, &mut DataState::default())
    }

    /// A statement with no report draws nothing: there is nothing to say about a query.
    #[test]
    fn a_statement_with_no_report_has_no_panel() {
        let words = draw(&IbkrSnapshot::default());
        assert!(words.is_empty(), "{words:?}");
    }

    /// A statement written down before the report existed still shows the typed page, and the panel
    /// says a refresh is what fills it.
    #[test]
    fn a_statement_without_a_report_asks_for_a_refresh() {
        let snapshot = IbkrSnapshot {
            query_id: "123456".to_owned(),
            token_saved: true,
            positions: Some(Arc::new(degenview_broker_core::ParsedPositions::default())),
            ..IbkrSnapshot::default()
        };
        let words = draw(&snapshot);
        assert!(
            words
                .iter()
                .any(|word| word == "Refresh to see every section and column the query carries."),
            "{words:?}"
        );
    }

    /// Every section is named, with its row count and its columns; a section the app does not read
    /// says so rather than looking like a table that is merely empty.
    #[test]
    fn the_panel_names_every_section_and_its_columns() {
        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(report())),
            ..IbkrSnapshot::default()
        };
        let words = draw(&snapshot);
        for expected in [
            "What this query carries",
            "Open Positions",
            "1 row",
            "2 columns",
            "Cash Transactions",
            "2 rows",
            "This app does not read this section yet.",
            // The table under the panel writes the section's own headers and cells.
            "ReportDate",
            "Amount",
            "2026-12-02",
            "12.34",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the panel: {words:?}"
            );
        }
    }

    /// A section's column names stay folded until its row is opened.
    #[test]
    fn a_sections_columns_are_shown_only_when_it_is_opened() {
        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(report())),
            ..IbkrSnapshot::default()
        };
        let mut state = DataState::default();
        let folded = draw_with(&snapshot, &mut state);
        assert!(
            !folded.iter().any(|word| word == "ReportDate · Amount"),
            "{folded:?}"
        );

        state.columns_open.insert("Cash Transactions".to_owned());
        let opened = draw_with(&snapshot, &mut state);
        assert!(
            opened.iter().any(|word| word == "ReportDate · Amount"),
            "{opened:?}"
        );
    }

    /// A query whose every section is read has no table until one is asked for, and says how.
    #[test]
    fn a_query_with_only_read_sections_says_how_to_show_one() {
        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(Report {
                sections: vec![Section {
                    name: "Open Positions".to_owned(),
                    columns: vec!["Symbol".to_owned(), "Position".to_owned()],
                    rows: vec![Vec::new()],
                }],
            })),
            ..IbkrSnapshot::default()
        };
        let words = draw(&snapshot);
        assert!(
            words.iter().any(|word| word
                == "Every section in this query is read by the page. Open a section and choose \
                    Show as table to see all its columns."),
            "{words:?}"
        );
    }

    /// A section the page already reads can still be shown raw: the columns the typed tables drop
    /// — a fee's description and amount, for one — are in the report and in this table.
    #[test]
    fn a_section_the_page_reads_can_be_shown_as_a_table() {
        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(Report {
                sections: vec![Section {
                    name: "Trades".to_owned(),
                    columns: vec!["TaxDescription".to_owned(), "TaxAmount".to_owned()],
                    rows: vec![vec![
                        Cell::Text("ExchTrade".to_owned()),
                        Cell::Text("1.25".to_owned()),
                    ]],
                }],
            })),
            ..IbkrSnapshot::default()
        };
        let mut state = DataState::default();
        let before = draw_with(&snapshot, &mut state);
        assert!(
            before.iter().any(|word| word
                == "Every section in this query is read by the page. Open a section and choose \
                    Show as table to see all its columns."),
            "{before:?}"
        );

        state.selected = Some("Trades".to_owned());
        let words = draw_with(&snapshot, &mut state);
        for expected in ["TaxDescription", "TaxAmount", "ExchTrade", "1.25"] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// More than one section the app does not read gets a picker: the first is shown until another
    /// is picked, and the choice is kept by name.
    #[test]
    fn more_than_one_unread_section_gets_a_picker_and_the_choice_is_kept() {
        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(Report {
                sections: vec![
                    Section {
                        name: "Cash Transactions".to_owned(),
                        columns: vec!["Amount".to_owned()],
                        rows: vec![vec![Cell::Text("12.34".to_owned())]],
                    },
                    Section {
                        name: "Dividends".to_owned(),
                        columns: vec!["GrossAmount".to_owned()],
                        rows: vec![vec![Cell::Text("15".to_owned())]],
                    },
                ],
            })),
            ..IbkrSnapshot::default()
        };
        let mut state = DataState::default();
        let words = draw_with(&snapshot, &mut state);
        assert_eq!(state.selected.as_deref(), Some("Cash Transactions"));
        assert!(words.iter().any(|word| word == "12.34"), "{words:?}");

        state.selected = Some("Dividends".to_owned());
        let words = draw_with(&snapshot, &mut state);
        assert!(words.iter().any(|word| word == "15"), "{words:?}");
    }

    /// The column chooser over the panel in both themes: `DEGENVIEW_GALLERY_DIR=<dir>
    /// cargo test --lib ibkr_column_chooser_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_column_chooser_gallery -- --ignored"]
    fn ibkr_column_chooser_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let report = report();
        let section = report
            .section("Cash Transactions")
            .expect("the unread section");
        let section_name = section.name.clone();
        let choices = SectionColumns::defaults(section);
        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(report)),
            ..IbkrSnapshot::default()
        };
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(900.0, 700.0));
            apply(&screen.ctx, app_theme);
            let mut state = DataState {
                chooser: Some(Chooser {
                    section: section_name.clone(),
                    choices: choices.clone(),
                }),
                ..DataState::default()
            };
            let mut output = None;
            let mut cache = TableCache::default();
            for _ in 0..4 {
                output = Some(screen.run(Vec::new(), |ui| {
                    panel(ui, &snapshot, &mut state, &mut cache);
                }));
            }
            if let Some(output) = output
                && gallery_dir().is_some()
            {
                screen.save(&format!("ibkr-column-chooser-{name}"), output);
            }
        }
    }

    /// The panel and its one unread-section table in both themes: `DEGENVIEW_GALLERY_DIR=<dir>
    /// cargo test --lib ibkr_query_sections_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_query_sections_gallery -- --ignored"]
    fn ibkr_query_sections_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};

        fn frame(
            screen: &mut Screen,
            snapshot: &IbkrSnapshot,
            state: &mut DataState,
        ) -> eframe::egui::FullOutput {
            let size = screen.size;
            screen.run(Vec::new(), |ui| {
                let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
                ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                    eframe::egui::Frame::new()
                        .fill(theme::background())
                        .inner_margin(8)
                        .show(ui, |ui| {
                            crate::ui::brokers::centred(ui, |ui| {
                                let mut cache = TableCache::default();
                                panel(ui, snapshot, state, &mut cache);
                            });
                        });
                });
            })
        }

        let snapshot = IbkrSnapshot {
            report: Some(Arc::new(report())),
            ..IbkrSnapshot::default()
        };
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(900.0, 700.0));
            apply(&screen.ctx, app_theme);
            let unread = frame(&mut screen, &snapshot, &mut DataState::default());
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-query-sections-{name}"), unread);
            }

            // A section the page already reads, with its columns open and its raw table chosen.
            let mut state = DataState {
                selected: Some("Open Positions".to_owned()),
                ..DataState::default()
            };
            state.columns_open.insert("Open Positions".to_owned());
            let typed = frame(&mut screen, &snapshot, &mut state);
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-query-sections-typed-{name}"), typed);
            }
        }
    }
}
