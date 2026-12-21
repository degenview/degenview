//! The sheet that adds MetaTrader 5, or changes it: what the running terminal has to choose from,
//! its server clock and how much history. Windows only, where the terminal can be asked;
//! elsewhere MetaTrader sends to a push source (`push.rs`).

use super::{Action, Input, State};
use crate::i18n::{tr, tr_n};
use crate::model::custom::{ClockChoice, MetaTraderForm, Replaced, replaced};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::settings::window::status_message;
use crate::ui::theme;
use degenview_data::metatrader::{ServerClock, Survey, TerminalSymbol};
use eframe::egui::{self, Id, Sense, Vec2, pos2, vec2};

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 640.0;
/// The list of symbols: its height and one row of it.
const LIST_HEIGHT: f32 = 208.0;
const ROW: f32 = 26.0;

/// What the terminal has answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Answer {
    #[default]
    Asking,
    Read(Survey),
    Failed {
        /// In the user's language.
        problem: String,
        /// The running terminals to choose from, when there is more than one.
        terminals: Vec<String>,
    },
}

/// The sheet while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaTraderSheet {
    /// The source being changed; `None` while adding one.
    pub editing: Option<String>,
    pub form: MetaTraderForm,
    pub answer: Answer,
    pub search: String,
    /// Why the last Add did not work, in the user's language.
    pub problem: Option<String>,
    /// Whether replacing a source is being asked about.
    pub confirming: bool,
}

impl MetaTraderSheet {
    /// The terminal's answer, Market Watch first and then by name. A symbol of the source that
    /// the terminal no longer lists is listed too, so that it can be unselected.
    pub fn read(&mut self, mut survey: Survey) {
        let gone: Vec<TerminalSymbol> = self
            .form
            .picked
            .iter()
            .filter(|name| survey.symbols.iter().all(|symbol| symbol.name != **name))
            .map(|name| TerminalSymbol {
                name: name.clone(),
                description: String::new(),
                path: String::new(),
                digits: 0,
                tick_size: 0.0,
                currency: String::new(),
                in_market_watch: false,
            })
            .collect();
        survey.symbols.extend(gone);
        survey
            .symbols
            .sort_by(|a, b| (!a.in_market_watch, &a.name).cmp(&(!b.in_market_watch, &b.name)));
        self.answer = Answer::Read(survey);
    }

    fn ready(&self) -> bool {
        matches!(self.answer, Answer::Read(_)) && !self.form.picked.is_empty()
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(kit::text(
        text,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_primary(),
    ));
}

/// The sources that adding what is picked would replace.
fn replacing(open: &MetaTraderSheet, input: &Input) -> Vec<Replaced> {
    replaced(
        &open.form.codes(),
        input
            .rows
            .iter()
            .map(|row| (&row.source, row.series.as_slice())),
    )
}

pub(super) fn show(
    ctx: &egui::Context,
    state: &mut State,
    input: &Input,
    actions: &mut Vec<Action>,
) {
    let Some(open) = state.metatrader.as_mut() else {
        return;
    };
    let screen = ctx.content_rect().size();
    let width = WIDTH.min(screen.x - 40.0);
    let height = HEIGHT.min(screen.y - 150.0).max(240.0);
    let replaced = replacing(open, input);
    let (close, escaped) =
        sheet::show_escapable(ctx, Id::unique("metatrader-sheet"), width, |ui| {
            ui.add_space(18.0);
            sheet::inset(ui, |ui| {
                let title = match open.editing {
                    Some(_) => tr!("Edit MetaTrader 5"),
                    None => tr!("Add MetaTrader 5"),
                };
                ui.label(kit::text(
                    title,
                    size::TITLE2 + 1.0,
                    SEMIBOLD,
                    theme::text_primary(),
                ));
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .id_salt("metatrader-form")
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    sheet::inset(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        body(ui, open, actions);
                        ui.add_space(8.0);
                    });
                });
            // Under the form, not in it: the form is longer than the sheet.
            if let Some(problem) = &open.problem {
                sheet::inset(ui, |ui| status_message(ui, problem, true));
            }
            footer(ui, open, &replaced, actions)
        });
    if open.confirming {
        confirm(ctx, open, &replaced, actions);
    } else if close || escaped {
        state.metatrader = None;
    }
}

fn body(ui: &mut egui::Ui, open: &mut MetaTraderSheet, actions: &mut Vec<Action>) {
    note(
        ui,
        &tr!(
            "Candles read straight from MetaTrader 5 while it runs on this computer and is logged in. Each symbol becomes a series such as {example}. DegenView only reads: it never trades.",
            example = "CUSTOM:MT5_EURUSD"
        ),
    );
    let MetaTraderSheet {
        answer,
        form,
        search,
        ..
    } = open;
    match answer {
        Answer::Asking => {
            ui.horizontal(|ui| {
                ui.add(LoadingIndicator::new().size(14.0));
                note(ui, tr!("Asking MetaTrader 5…"));
            });
        }
        Answer::Failed { problem, terminals } => {
            status_message(ui, problem, true);
            let mut chosen = None;
            for terminal in terminals.iter() {
                if kit::push_button(ui, None, terminal, true).clicked() {
                    chosen = Some(terminal.clone());
                }
            }
            let mut again = false;
            let mut other = false;
            if terminals.is_empty() {
                // The one named, which did not answer: without a way off it, a source whose
                // terminal is gone could never be given another.
                if !form.terminal.is_empty() {
                    note(ui, &form.terminal);
                }
                ui.horizontal(|ui| {
                    again = kit::push_button(ui, None, tr!("Try again"), true).clicked();
                    other = !form.terminal.is_empty()
                        && kit::push_button(ui, None, tr!("Choose another terminal"), true)
                            .clicked();
                });
            }
            if let Some(terminal) = chosen {
                form.terminal = terminal;
                actions.push(Action::AskTerminal);
            } else if other {
                form.terminal.clear();
                actions.push(Action::AskTerminal);
            } else if again {
                actions.push(Action::AskTerminal);
            }
        }
        Answer::Read(survey) => choices(ui, form, search, survey),
    }
}

fn choices(ui: &mut egui::Ui, form: &mut MetaTraderForm, search: &mut String, survey: &Survey) {
    let width = ui.available_width();
    kit::search_field(
        ui,
        Id::unique("metatrader-search"),
        search,
        tr!("Search symbols"),
        width,
    );
    symbol_list(ui, form, search, &survey.symbols);
    note(
        ui,
        &tr_n!(
            form.picked.len(),
            "{count} symbol selected",
            "{count} symbols selected"
        ),
    );
    clock(ui, form, &survey.clocks);
    ui.scope(|ui| {
        kit::field(
            ui,
            "metatrader-history",
            tr!("History bars"),
            Some(tr!(
                "One-minute bars for each symbol. Empty takes all MetaTrader 5 has; for more, raise Max bars in chart there."
            )),
            "",
            &mut form.history,
            false,
        );
    });
    ui.horizontal(|ui| {
        let label = tr!("Use traded volume where there is any");
        kit::switch(ui, &mut form.real_volume, label);
        caption(ui, label);
    });
}

fn symbol_list(
    ui: &mut egui::Ui,
    form: &mut MetaTraderForm,
    search: &str,
    symbols: &[TerminalSymbol],
) {
    let needle = search.trim().to_lowercase();
    let shown: Vec<&TerminalSymbol> = symbols
        .iter()
        .filter(|symbol| {
            needle.is_empty()
                || symbol.name.to_lowercase().contains(&needle)
                || symbol.description.to_lowercase().contains(&needle)
        })
        .collect();
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, theme::separator()))
        .corner_radius(8.0)
        .inner_margin(4.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt("metatrader-symbols")
                .max_height(LIST_HEIGHT)
                .min_scrolled_height(LIST_HEIGHT)
                .auto_shrink([false, false])
                .show_rows(ui, ROW, shown.len(), |ui, range| {
                    if shown.is_empty() {
                        note(ui, tr!("No matches"));
                    }
                    for symbol in &shown[range] {
                        symbol_row(ui, form, symbol);
                    }
                });
        });
}

fn symbol_row(ui: &mut egui::Ui, form: &mut MetaTraderForm, symbol: &TerminalSymbol) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let response = crate::ui::accessibility::label(response, &symbol.name);
    let picked = form.picked.contains(&symbol.name);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, theme::quaternary(0.5));
    }
    if picked {
        icons::paint(
            ui.painter(),
            egui::Rect::from_center_size(
                pos2(rect.left() + 12.0, rect.center().y),
                vec2(12.0, 12.0),
            ),
            Icon::Check,
            theme::text_primary(),
        );
    }
    let left = rect.left() + 26.0;
    let name = kit::galley_rows(
        ui,
        &symbol.name,
        size::BODY,
        REGULAR,
        theme::text_primary(),
        rect.right() - left - 8.0,
        1,
    );
    let after = left + name.size().x + 10.0;
    let at = |height: f32, x: f32| pos2(x, rect.center().y - height / 2.0);
    ui.painter()
        .galley(at(name.size().y, left), name, theme::text_primary());
    if after < rect.right() - 40.0 {
        let description = kit::galley_rows(
            ui,
            &symbol.description,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
            rect.right() - after - 8.0,
            1,
        );
        ui.painter().galley(
            at(description.size().y, after),
            description,
            theme::text_secondary(),
        );
    }
    if response.clicked() && !form.picked.remove(&symbol.name) {
        form.picked.insert(symbol.name.clone());
    }
}

fn clock_label(choice: ClockChoice, detected: &[ServerClock]) -> String {
    match choice {
        ClockChoice::Detect => match detected.first() {
            Some(&ServerClock::NEW_YORK_CLOSE) => {
                tr!("Detected: New York close (GMT+2, +3)").to_owned()
            }
            Some(&ServerClock::EUROPE) => tr!("Detected: European (GMT+2, +3)").to_owned(),
            Some(&ServerClock::UTC) => tr!("Detected: UTC").to_owned(),
            _ => tr!("Detect automatically").to_owned(),
        },
        ClockChoice::NewYorkClose => tr!("New York close (GMT+2, +3)").to_owned(),
        ClockChoice::Europe => tr!("European (GMT+2, +3)").to_owned(),
        // A standard's name: not interface text.
        ClockChoice::Utc => "UTC".to_owned(),
        ClockChoice::Other => tr!("Another clock").to_owned(),
    }
}

fn clock(ui: &mut egui::Ui, form: &mut MetaTraderForm, detected: &[ServerClock]) {
    caption(ui, tr!("Broker's server clock"));
    let labels: Vec<String> = ClockChoice::ALL
        .iter()
        .map(|choice| clock_label(*choice, detected))
        .collect();
    let at = ClockChoice::ALL
        .iter()
        .position(|choice| *choice == form.clock)
        .unwrap_or_default();
    if let Some(picked) = kit::menu_picker_fitted(ui, 160.0, &labels, at, true) {
        form.clock = ClockChoice::ALL[picked];
    }
    match form.clock {
        ClockChoice::Detect if detected.is_empty() => note(
            ui,
            tr!(
                "No live price to tell the clock by: markets may be shut. Choose your broker's clock, or try again when they open."
            ),
        ),
        ClockChoice::Other => {
            ui.scope(|ui| {
                kit::field(
                    ui,
                    "metatrader-clock",
                    tr!("Hours ahead of UTC"),
                    Some(tr!(
                        "Such as +5.5 all year, or us:+3 and eu:+1 with one hour more in summer."
                    )),
                    "+3",
                    &mut form.offset,
                    false,
                );
            });
        }
        _ => {}
    }
}

fn footer(
    ui: &mut egui::Ui,
    open: &mut MetaTraderSheet,
    replaced: &[Replaced],
    actions: &mut Vec<Action>,
) -> bool {
    let mut cancelled = false;
    let ready = open.ready();
    let label = match open.editing {
        Some(_) => tr!("Save"),
        None => tr!("Add"),
    };
    sheet::footer_split(
        ui,
        |ui| {
            cancelled = kit::sheet_button(ui, tr!("Cancel"), false, true).clicked();
        },
        |ui| {
            if kit::sheet_button(ui, label, true, ready).clicked() {
                if replaced.is_empty() {
                    actions.push(Action::SaveMetaTrader(Box::new(open.clone())));
                } else {
                    open.confirming = true;
                }
            }
        },
    );
    cancelled
}

fn confirm(
    ctx: &egui::Context,
    open: &mut MetaTraderSheet,
    replaced: &[Replaced],
    actions: &mut Vec<Action>,
) {
    let names: Vec<&str> = replaced.iter().map(|one| one.name.as_str()).collect();
    let title = tr!("Replace {name}?", name = names.join(", "));
    let left: usize = replaced.iter().map(|one| one.left_behind).sum();
    let message = if left == 0 {
        tr!(
            "That source holds these symbols. It is removed with its stored history, which is read from MetaTrader 5 again and may be shorter there. Close the bridge app."
        )
        .to_owned()
    } else {
        tr_n!(
            left,
            "That source holds these symbols. It is removed with its stored history, which is read from MetaTrader 5 again and may be shorter there. {count} symbol you did not select goes too. Close the bridge app.",
            "That source holds these symbols. It is removed with its stored history, which is read from MetaTrader 5 again and may be shorter there. {count} symbols you did not select go too. Close the bridge app."
        )
    };
    let spec = kit::Confirm {
        icon: Icon::Trash,
        title: &title,
        message: &message,
        destructive: tr!("Replace"),
    };
    match kit::confirm(ctx, Id::unique("metatrader-replace"), &spec) {
        Some(kit::ConfirmOutcome::Confirmed) => {
            open.confirming = false;
            actions.push(Action::SaveMetaTrader(Box::new(open.clone())));
        }
        Some(kit::ConfirmOutcome::Cancelled) => open.confirming = false,
        None => {}
    }
}
