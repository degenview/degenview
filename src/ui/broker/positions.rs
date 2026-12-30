//! The open positions of a live venue, in the venue's own figures, and what can be asked for each
//! where the venue takes orders.

use eframe::egui;

use degenview_brokers::PositionSide;

use crate::i18n::{tr, tr_c};
use crate::trading::model::{PositionRow, Protection, StatTone};
use crate::trading::position::{PositionAction, leverage_text};
use crate::ui::icons::Icon;
use crate::ui::kit::table::{self as grid, col};
use crate::ui::paper::tables::empty;
use crate::ui::trade::tables::{RowButton, figure};
use crate::ui::{kit, theme};

fn dashed(value: Option<&String>) -> String {
    value.cloned().unwrap_or_else(|| "—".to_owned())
}

fn side_word(long: bool) -> &'static str {
    crate::trading::position::side_word(if long {
        PositionSide::Long
    } else {
        PositionSide::Short
    })
}

/// What waits to close a position at a loss or a profit, in a word or two: its trigger price, and how
/// much of the position it closes where that is not all of it.
fn protection_text(protection: Option<&Protection>) -> String {
    let Some(protection) = protection else {
        return "—".to_owned();
    };
    let Some(first) = protection.triggers.first() else {
        return if protection.is_unclear() {
            tr_c!("stop loss or take profit", "Not known").to_owned()
        } else {
            tr_c!("stop loss or take profit", "None").to_owned()
        };
    };
    let price = match protection.triggers.len() {
        1 => first.clone(),
        count => format!("{first} +{}", count - 1),
    };
    if protection.is_partial() {
        tr!(
            "{price}, covers {percent}%",
            price = price,
            percent = protection.percent()
        )
    } else {
        price
    }
}

/// The same in full, for the pointer that rests on it.
fn protection_help(protection: &Protection, none: &str) -> Option<String> {
    let mut said = Vec::new();
    if protection.is_none() && !protection.is_unclear() {
        said.push(none.to_owned());
    }
    if protection.triggers.len() > 1 {
        said.push(tr!(
            "Triggers: {prices}.",
            prices = protection.triggers.join(" · ")
        ));
    }
    if protection.is_partial() {
        said.push(tr!(
            "Covers {covered} of {size}. The rest of the position has none.",
            covered = figure(protection.covered),
            size = figure(protection.size)
        ));
    }
    if !protection.unclear.is_empty() {
        said.push(tr!(
            "An order waits at {prices}, but the broker does not say whether it closes this position or opens another. Check it on the broker's own page.",
            prices = protection.unclear.join(" · ")
        ));
    }
    (!said.is_empty()).then(|| crate::i18n::join_sentences(&said))
}

fn protection_cell(ui: &mut egui::Ui, protection: Option<&Protection>, none: &str, is_stop: bool) {
    let is_lacking = protection.is_some_and(|p| p.is_none() || p.is_partial());
    let tint = if is_stop && is_lacking {
        kit::ORANGE
    } else if protection.is_none_or(Protection::is_none) {
        theme::text_secondary()
    } else {
        theme::text_primary()
    };
    let text = kit::text(protection_text(protection), 12.0, kit::REGULAR, tint);
    let shown = ui.add(egui::Label::new(text).truncate());
    if let Some(help) = protection.and_then(|p| protection_help(p, none)) {
        shown.on_hover_text(help);
    }
}

/// What the user asked of a position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum PositionPress {
    Order {
        product: String,
        long: bool,
        action: PositionAction,
    },
    Leverage {
        product: String,
        market: String,
    },
}

/// The buttons of one row: the leverage, the protection, the close.
fn buttons(ui: &mut egui::Ui, row: &PositionRow) -> Option<PositionPress> {
    ui.spacing_mut().item_spacing.x = 6.0;
    let order = |action| PositionPress::Order {
        product: row.product.clone(),
        long: row.long,
        action,
    };
    let mut pressed = None;
    let mut button = |icon, color, name: &str, why_not: Option<&str>, press: PositionPress| {
        let button = RowButton {
            icon,
            color,
            name,
            enabled: why_not.is_none(),
            why_not,
        };
        if button.show(ui) {
            pressed = Some(press);
        }
    };
    let quiet = theme::text_secondary();
    button(
        Icon::Gauge,
        quiet,
        tr!("Leverage and margin mode"),
        None,
        PositionPress::Leverage {
            product: row.product.clone(),
            market: row.market.clone(),
        },
    );
    button(
        Icon::Shield,
        quiet,
        tr!("Stop loss or take profit"),
        row.protect_hint.as_deref(),
        order(PositionAction::StopLoss),
    );
    button(
        Icon::Xmark,
        kit::RED,
        tr!("Close position"),
        None,
        order(PositionAction::CloseAtMarket),
    );
    pressed
}

/// The table of `rows`. `acts` says whether the venue takes orders: the buttons are only there then.
pub(super) fn table(
    ui: &mut egui::Ui,
    rows: Option<&[PositionRow]>,
    acts: bool,
) -> Option<PositionPress> {
    let Some(rows) = rows else {
        empty(
            ui,
            Icon::ChartUptrend,
            tr!("Positions not read yet"),
            tr!("They show up once the broker answers."),
        );
        return None;
    };
    if rows.is_empty() {
        empty(
            ui,
            Icon::ChartUptrend,
            tr!("No open positions"),
            tr!("Positions opened at the broker show up here."),
        );
        return None;
    }
    let side = grid::tags_width(ui, 64.0, [side_word(true), side_word(false)]);
    let widest = |of: fn(&PositionRow) -> Option<&Protection>| {
        let texts: Vec<String> = rows.iter().map(|row| protection_text(of(row))).collect();
        grid::texts_width(ui, 88.0, texts.iter().map(String::as_str))
    };
    let stop = widest(|row| row.stop_loss.as_ref());
    let profit = widest(|row| row.take_profit.as_ref());
    let mut cols = vec![
        col(tr!("Market"), 130.0, 1.2, false),
        col(tr!("Side"), side, 0.0, false),
        col(tr!("Size"), 90.0, 0.8, true),
        col(tr!("Entry"), 90.0, 1.0, true),
        col(tr!("Mark"), 90.0, 1.0, true),
        col(tr!("Liquidation"), 90.0, 1.0, true),
        col(tr!("Stop loss"), stop, 0.8, true),
        col(tr!("Take profit"), profit, 0.8, true),
        col(tr!("Leverage"), 110.0, 0.8, true),
        col(tr!("Margin"), 100.0, 1.0, true),
        col(tr!("Unrealized"), 110.0, 1.0, true),
    ];
    if acts {
        cols.push(col("", 104.0, 0.0, true));
    }
    let mut pressed = None;
    grid::show(
        ui,
        "broker-positions",
        &cols,
        rows.len(),
        |ui, index, column| {
            let row = &rows[index];
            let weak = theme::text_secondary();
            let primary = theme::text_primary();
            match column {
                0 => {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(source) = row.source {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
                        kit::chart_icon(ui, rect, &row.market, source, false);
                    }
                    ui.add(
                        egui::Label::new(kit::text(&row.market, 12.5, kit::SEMIBOLD, primary))
                            .truncate(),
                    );
                }
                1 => grid::tag(
                    ui,
                    side_word(row.long),
                    if row.long { theme::up() } else { theme::down() },
                ),
                2 => grid::figure(ui, &figure(row.size), primary),
                3 => grid::figure(ui, &row.entry, primary),
                4 => grid::figure(ui, &dashed(row.mark.as_ref()), weak),
                5 => grid::figure(
                    ui,
                    &dashed(row.liquidation.as_ref()),
                    if row.liquidation.is_some() {
                        kit::ORANGE
                    } else {
                        weak
                    },
                ),
                6 => protection_cell(
                    ui,
                    row.stop_loss.as_ref(),
                    tr!("No stop loss waits at the broker for this position."),
                    true,
                ),
                7 => protection_cell(
                    ui,
                    row.take_profit.as_ref(),
                    tr!("No take profit waits at the broker for this position."),
                    false,
                ),
                8 => grid::figure(ui, &leverage_text(row.leverage, row.isolated), weak),
                9 => grid::figure(ui, &dashed(row.margin.as_ref()), weak),
                11 => {
                    if let Some(press) = buttons(ui, row) {
                        pressed = Some(press);
                    }
                }
                _ => match &row.pnl {
                    Some((text, tone)) => grid::figure_bold(
                        ui,
                        text,
                        match tone {
                            StatTone::Profit => theme::up(),
                            StatTone::Loss => theme::down(),
                            _ => weak,
                        },
                    ),
                    None => grid::figure(ui, "—", weak),
                },
            }
        },
    );
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn protection(triggers: &[&str], covered: &str, size: &str) -> Protection {
        Protection {
            triggers: triggers.iter().map(|price| (*price).to_owned()).collect(),
            unclear: Vec::new(),
            covered: covered.parse().expect("a number"),
            size: size.parse().expect("a number"),
        }
    }

    #[test]
    fn a_position_says_what_waits_for_it_and_how_much_of_it_that_closes() {
        let text = |p: &Protection| protection_text(Some(p));
        assert_eq!(text(&protection(&[], "0", "2")), "None");
        assert_eq!(text(&protection(&["47,000"], "2", "2")), "47,000");
        assert_eq!(
            text(&protection(&["47,000", "46,000"], "2", "2")),
            "47,000 +1"
        );
        let part = protection(&["47,000"], "1.999", "2");
        assert_eq!(text(&part), "47,000, covers 99%", "not all of it");
        assert_eq!(protection_text(None), "—", "nothing was read");
        let unclear = Protection {
            unclear: vec!["49,000".to_owned()],
            ..protection(&[], "0", "2")
        };
        assert_eq!(text(&unclear), "Not known", "neither none nor protected");
        let help = protection_help(&unclear, "None waits.").expect("said why");
        assert!(help.contains("49,000") && !help.contains("None waits."));
        let help = protection_help(&part, "").expect("said in full");
        assert!(help.contains("Covers 1.999 of 2."), "{help}");
    }
}
