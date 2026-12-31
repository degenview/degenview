//! The size of an order on a venue that says its balance: typed in units, as the margin it takes
//! or as what is risked, with what it comes to in the others beside it.

use eframe::egui;

use super::state::SheetState;
use crate::i18n::{tr, tr_c};
use crate::model::broker::ticket;
use crate::trading::draft::{DraftCheck, DraftField};
use crate::trading::model::MarketRules;
use crate::trading::sizing::{Basis, SizeMode};
use crate::ui::paper;
use crate::ui::trade::convert_field::{self, ConvertEdit, Way, Ways};

fn mode_label(mode: SizeMode, money: &str) -> String {
    match mode {
        SizeMode::Units => tr_c!("order size", "Units").to_owned(),
        SizeMode::Margin => tr!("Margin, {currency}", currency = money),
        SizeMode::BalancePercent => tr!("% of balance").to_owned(),
        SizeMode::Risk => tr!("Risk, {currency}", currency = money),
        SizeMode::RiskPercent => tr!("Risk, % of balance").to_owned(),
    }
}

/// A percentage as it is written beside a field: `9.01%`.
pub(super) fn percent_text(value: degenview_brokers::Decimal) -> String {
    format!("{}%", ticket::display(value.round_dp(2).normalize()))
}

pub(super) fn show(
    ui: &mut egui::Ui,
    state: &mut SheetState,
    basis: &Basis,
    rules: &MarketRules,
    check: &DraftCheck,
    most: Option<&str>,
) {
    let money = rules.quote_asset.as_str();
    let units = state.draft.units();
    let risk = state.draft.exits.risk_per_unit(basis, units);
    let ways: Vec<Way> = SizeMode::ALL
        .into_iter()
        .map(|mode| {
            let value = units.and_then(|units| mode.value(units, basis, risk));
            let percent = matches!(mode, SizeMode::BalancePercent | SizeMode::RiskPercent);
            Way {
                label: mode_label(mode, money),
                unit: match mode {
                    SizeMode::Units => rules.base_asset.clone(),
                    _ if percent => "%".to_owned(),
                    _ => money.to_owned(),
                },
                value: value.map(|value| match mode {
                    SizeMode::Units => {
                        format!(
                            "{} {}",
                            ticket::display(value.normalize()),
                            rules.base_asset
                        )
                    }
                    _ if percent => percent_text(value),
                    _ => crate::trading::money::money(value, money),
                }),
                enabled: true,
            }
        })
        .collect();
    let at = |mode| SizeMode::ALL.iter().position(|m| *m == mode).unwrap_or(0);
    let size = &state.draft.size;
    let ways = Ways {
        scope: ("size", 0),
        typed: at(size.mode),
        shown: at(size.shown),
        all: &ways,
    };
    let picked = convert_field::way_label(ui, &ways.all[ways.typed].label, &ways, most, 0.0);
    let text = if state.draft.size.mode == SizeMode::Units {
        &mut state.draft.size_text
    } else {
        &mut state.draft.size.typed
    };
    let needs_stop = |state: &SheetState| state.draft.needs_stop_for_size(basis);
    let error = check.issue_for(DraftField::Size).map(str::to_owned);
    let edit = convert_field::convert_field(ui, text, &ways, "0.00", error.is_some());
    let hint = needs_stop(state)
        .then(|| tr!("Set a stop loss for the whole order: the size is worked out from it."));
    paper::form::field_footer(ui, error.as_ref(), hint);
    let edit = if picked == ConvertEdit::None {
        edit
    } else {
        picked
    };
    match edit {
        ConvertEdit::None => return,
        ConvertEdit::Typed => {}
        ConvertEdit::Type(index) => state.draft.set_size_mode(SizeMode::ALL[index], basis),
        ConvertEdit::Show(index) => state.draft.size.shown = SizeMode::ALL[index],
    }
    state.notice = None;
}
