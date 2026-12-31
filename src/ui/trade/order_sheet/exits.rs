//! Take profit and stop loss on the order sheet: one level for the whole order, or several, each
//! closing a part of it. The level being edited is open, the others are a line each.

use degenview_brokers::Decimal;
use eframe::egui::{self, Rect, Sense, Vec2, pos2, vec2};

use super::size::percent_text;
use super::state::SheetState;
use crate::i18n::{tr, tr_c, tr_n};
use crate::model::broker::ticket;
use crate::trading::draft::{DraftCheck, DraftField};
use crate::trading::exits::{ExitKind, ExitMode, MAX_LEVELS};
use crate::trading::model::MarketRules;
use crate::trading::money::money;
use crate::trading::price::is_tick;
use crate::trading::sizing::Basis;
use crate::ui::icons::{self, Icon};
use crate::ui::trade::convert_field::{self, ConvertEdit, Way, Ways};
use crate::ui::trade::figures;
use crate::ui::{accessibility, kit, paper, theme};

pub(super) fn show(
    ui: &mut egui::Ui,
    state: &mut SheetState,
    basis: &Basis,
    rules: &MarketRules,
    check: &DraftCheck,
) {
    let order = state.draft.units();
    let count = state.draft.exits.levels().len();
    state.level = state.level.min(count - 1);
    header(ui, state, basis, order, count);
    let split = state.draft.exits.is_split();
    let mut remove = None;
    for index in 0..count {
        let open = index == state.level;
        if split {
            if open {
                ui.add_space(4.0);
            }
            match level_line(ui, state, index, rules, order, open) {
                LevelClick::None => {}
                LevelClick::Open => state.level = index,
                LevelClick::Remove => remove = Some(index),
            }
        }
        if !open {
            continue;
        }
        if split {
            size_field(ui, state, index, rules, check, order);
            ui.add_space(12.0);
        }
        for kind in ExitKind::BOTH {
            exit_field(ui, state, index, kind, basis, rules, check);
        }
    }
    if let Some(index) = remove {
        state.draft.exits.remove_level(index);
        if state.level > index || state.level + 1 >= count {
            state.level = state.level.saturating_sub(1);
        }
    }
    ui.add_space(4.0);
}

/// The section's title, "Add level", and what the levels come to once there is something to say.
fn header(
    ui: &mut egui::Ui,
    state: &mut SheetState,
    basis: &Basis,
    order: Option<Decimal>,
    count: usize,
) {
    let on = state.draft.exits.any_on();
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        ui.label(kit::text(
            tr!("Exits"),
            kit::size::BODY,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let add = count < MAX_LEVELS && on;
            if add && add_button(ui) {
                state.draft.exits.add_level(order);
                state.level = state.draft.exits.levels().len() - 1;
            }
        });
    });
    ui.add_space(8.0);
    if !on {
        return;
    }
    let totals = state.draft.exits.totals(basis, order);
    let protected = totals.protected.unwrap_or_default();
    egui::Frame::new()
        .fill(theme::quaternary(0.35))
        .stroke(egui::Stroke::new(
            1.0,
            theme::with_alpha(theme::separator(), 0.7),
        ))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            kit::figure_row(
                ui,
                &kit::FigureRow {
                    info: Some(tr!("The part of the order that a stop loss closes.")),
                    ..kit::FigureRow::new(tr!("Protected size"), &percent_text(protected))
                },
            );
            ui.add_space(6.0);
            let (bar, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
            ui.painter().rect_filled(bar, 1.5, kit::primary(0.12));
            let part = protected.to_string().parse::<f32>().unwrap_or(0.0) / 100.0;
            let filled = Rect::from_min_size(
                bar.min,
                vec2(bar.width() * part.clamp(0.0, 1.0), bar.height()),
            );
            ui.painter().rect_filled(filled, 1.5, theme::text_secondary());
            ui.add_space(8.0);
            let ratio = totals
                .reward_to_risk
                .map(|ratio| ticket::display(ratio.round_dp(2).normalize()));
            kit::figure_row(
                ui,
                &kit::FigureRow {
                    muted: ratio.is_none(),
                    info: Some(tr!(
                        "What is made if every take profit is hit, for each one lost if every stop loss is."
                    )),
                    ..kit::FigureRow::new(
                        tr!("Reward / risk"),
                        ratio.as_deref().unwrap_or("—"),
                    )
                },
            );
        });
    ui.add_space(12.0);
}

fn add_button(ui: &mut egui::Ui) -> bool {
    let label = tr!("Add level");
    let galley = kit::galley(
        ui,
        label,
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        theme::text_primary(),
        f32::INFINITY,
    );
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 32.0, 22.0), Sense::click());
    let response =
        accessibility::label(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let alpha = if response.hovered() { 0.12 } else { 0.06 };
    ui.painter().rect_filled(rect, 6.0, kit::primary(alpha));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), Vec2::splat(10.0)),
        Icon::Plus,
        theme::text_primary(),
    );
    ui.painter().galley(
        pos2(rect.left() + 23.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::text_primary(),
    );
    response.clicked()
}

enum LevelClick {
    None,
    Open,
    Remove,
}

/// `Level 1 • 50%` and, folded, where it closes; the trash at the end.
fn level_line(
    ui: &mut egui::Ui,
    state: &SheetState,
    index: usize,
    rules: &MarketRules,
    order: Option<Decimal>,
    open: bool,
) -> LevelClick {
    let exits = &state.draft.exits;
    let level = &exits.levels()[index];
    let title = match exits.share(index, order) {
        Some(share) => tr!(
            "Level {number} • {share}",
            number = index + 1,
            share = percent_text(share)
        ),
        None => tr!("Level {number}", number = index + 1),
    };
    let detail = (!open).then(|| {
        let price = |kind: ExitKind| {
            let entry = level.entry(kind);
            entry
                .price()
                .filter(|_| entry.on)
                .map(|price| figures::price_label(price, Some(rules.price_precision)))
        };
        let mut parts = Vec::new();
        if let Some(price) = price(ExitKind::TakeProfit) {
            parts.push(tr!("TP {price}", price = price));
        }
        if let Some(price) = price(ExitKind::StopLoss) {
            parts.push(tr!("SL {price}", price = price));
        }
        if parts.is_empty() {
            tr!("No exit").to_owned()
        } else {
            parts.join(" • ")
        }
    });
    const TRASH: f32 = 28.0;
    let height = if open { 24.0 } else { 44.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let id = egui::Id::unique(("trade-exit-level", index));
    let mut click = LevelClick::None;
    let body = Rect::from_min_max(rect.min, pos2(rect.right() - TRASH, rect.bottom()));
    if !open {
        let response = ui
            .interact(body, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = accessibility::label(response, title.as_str());
        ui.painter().rect_filled(
            rect,
            9.0,
            theme::quaternary(if response.hovered() { 0.6 } else { 0.35 }),
        );
        if response.clicked() {
            click = LevelClick::Open;
        }
    }
    let inset = if open { 0.0 } else { 12.0 };
    let room = body.width() - inset;
    let title = kit::galley(
        ui,
        &title,
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        room,
    );
    let detail = detail.map(|detail| {
        kit::galley(
            ui,
            &detail,
            kit::size::CAPTION + 1.0,
            kit::REGULAR,
            theme::text_secondary(),
            room,
        )
    });
    let block = title.size().y + detail.as_ref().map_or(0.0, |detail| detail.size().y + 2.0);
    let mut at = pos2(rect.left() + inset, rect.center().y - block / 2.0);
    let title_height = title.size().y;
    ui.painter().galley(at, title, theme::text_primary());
    at.y += title_height + 2.0;
    if let Some(detail) = detail {
        ui.painter().galley(at, detail, theme::text_secondary());
    }
    let trash = Rect::from_center_size(
        pos2(rect.right() - TRASH / 2.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let response = ui
        .interact(trash, id.with("remove"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = accessibility::label(response, tr!("Remove this level"));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(trash.center(), Vec2::splat(13.0)),
        Icon::Trash,
        if response.hovered() {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    if response.on_hover_text(tr!("Remove this level")).clicked() {
        click = LevelClick::Remove;
    }
    ui.add_space(8.0);
    click
}

/// How much of the order a level closes: a percentage of it or units.
fn size_field(
    ui: &mut egui::Ui,
    state: &mut SheetState,
    index: usize,
    rules: &MarketRules,
    check: &DraftCheck,
    order: Option<Decimal>,
) {
    let exits = &state.draft.exits;
    let units = exits.units(index, order).map(|units| {
        format!(
            "{} {}",
            ticket::display(units.normalize()),
            rules.base_asset
        )
    });
    // A size worked out from the stops cannot have stops for so many units.
    let by_risk = state.draft.size.mode.is_risk();
    let ways = [
        Way {
            label: tr!("% of order").to_owned(),
            unit: "%".to_owned(),
            value: exits.share(index, order).map(percent_text),
            enabled: true,
        },
        Way {
            label: tr_c!("order size", "Units").to_owned(),
            unit: rules.base_asset.clone(),
            value: units,
            enabled: !by_risk,
        },
    ];
    let typed = usize::from(!exits.levels()[index].size.percent);
    let ways = Ways {
        scope: ("exit-size", index),
        all: &ways,
        typed,
        shown: 1 - typed,
    };
    let picked = convert_field::way_label(ui, &ways.all[typed].label, &ways, None, 0.0);
    let error = check
        .issue_for(DraftField::ExitSize(index))
        .map(str::to_owned);
    let Some(level) = state.draft.exits.level_mut(index) else {
        return;
    };
    let edit = convert_field::convert_field(ui, &mut level.size.typed, &ways, "0", error.is_some());
    paper::form::field_footer(ui, error.as_ref(), None);
    let edit = if picked == ConvertEdit::None {
        edit
    } else {
        picked
    };
    // Only two ways: showing the typed one beside the field is typing the other.
    let percent = match edit {
        ConvertEdit::Type(way) => way == 0,
        ConvertEdit::Show(way) => way != 0,
        ConvertEdit::None | ConvertEdit::Typed => return,
    };
    if percent || !by_risk {
        state.draft.exits.set_percent(index, percent, order);
    }
}

fn kind_name(kind: ExitKind) -> &'static str {
    match kind {
        ExitKind::TakeProfit => tr!("Take profit"),
        ExitKind::StopLoss => tr!("Stop loss"),
    }
}

/// The name of a way of typing an exit, as a menu row.
fn way_name(mode: ExitMode, money: &str) -> String {
    match mode {
        ExitMode::Price => tr_c!("exit", "Price").to_owned(),
        ExitMode::Ticks => tr_c!("exit", "Ticks").to_owned(),
        ExitMode::Percent => tr!("% of price").to_owned(),
        ExitMode::Amount => tr!("Amount, {currency}", currency = money),
        ExitMode::BalancePercent => tr!("% of balance").to_owned(),
    }
}

/// One exit: its name and how it is typed, its switch, and the field while it is on.
fn exit_field(
    ui: &mut egui::Ui,
    state: &mut SheetState,
    index: usize,
    kind: ExitKind,
    basis: &Basis,
    rules: &MarketRules,
    check: &DraftCheck,
) {
    const SWITCH: f32 = 32.0;
    let currency = rules.quote_asset.as_str();
    let units = state.draft.exits.units(index, state.draft.units());
    // A size worked out from the stop leaves nothing to work an amount out from.
    let sized = state.draft.size.mode.is_risk() && kind == ExitKind::StopLoss;
    let modes: Vec<ExitMode> = ExitMode::ALL
        .into_iter()
        .filter(|mode| *mode != ExitMode::Ticks || is_tick(basis.price_increment))
        .collect();
    let Some(level) = state.draft.exits.level_mut(index) else {
        return;
    };
    let entry = level.entry_mut(kind);
    let price = entry.price().filter(|_| entry.on);
    let ways: Vec<Way> = modes
        .iter()
        .map(|mode| Way {
            label: way_name(*mode, currency),
            unit: match mode {
                ExitMode::Price => rules.price_unit.clone(),
                ExitMode::Ticks => tr_c!("exit", "ticks").to_owned(),
                ExitMode::Amount => currency.to_owned(),
                ExitMode::Percent | ExitMode::BalancePercent => "%".to_owned(),
            },
            value: price
                .and_then(|price| mode.value(price, kind, basis, units))
                .map(|value| match mode {
                    ExitMode::Price => figures::price_label(value, Some(rules.price_precision)),
                    ExitMode::Ticks => {
                        // An exit on the wrong side of the entry is a negative distance.
                        let count = u64::try_from(value.abs().round()).unwrap_or_default();
                        let sign = if value < Decimal::ZERO { "-" } else { "" };
                        format!("{sign}{}", tr_n!(count, "{count} tick", "{count} ticks"))
                    }
                    ExitMode::Amount => money(value, currency),
                    ExitMode::Percent | ExitMode::BalancePercent => percent_text(value),
                }),
            enabled: !(sized && mode.needs_size()),
        })
        .collect();
    let at = |mode| modes.iter().position(|m| *m == mode).unwrap_or(0);
    let scope = match kind {
        ExitKind::TakeProfit => "take-profit",
        ExitKind::StopLoss => "stop-loss",
    };
    let ways = Ways {
        scope: (scope, index),
        typed: at(entry.mode),
        shown: at(entry.shown),
        all: &ways,
    };
    let top = ui.cursor().min;
    let width = ui.available_width();
    let name = if entry.on {
        tr!(
            "{exit}: {way}",
            exit = kind_name(kind),
            way = ways.all[ways.typed].label.as_str()
        )
    } else {
        kind_name(kind).to_owned()
    };
    let mut edit = convert_field::way_label(ui, &name, &ways, None, SWITCH + 8.0);
    let mut on = entry.on;
    let slot = Rect::from_min_size(
        pos2(top.x + width - SWITCH, top.y + 1.0),
        vec2(SWITCH, 18.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
    if kit::switch(&mut child, &mut on, kind_name(kind)).clicked() {
        if on {
            entry.turn_on(kind, basis, units);
        } else {
            entry.on = false;
        }
    }
    if entry.on {
        let error = check
            .issue_for(DraftField::Exit(index, kind))
            .map(str::to_owned);
        let typed =
            convert_field::convert_field(ui, entry.text_mut(), &ways, "0.00", error.is_some());
        if edit == ConvertEdit::None {
            edit = typed;
        }
        let no_size = entry.mode.needs_size() && units.is_none();
        let hint = no_size.then(|| tr!("Enter the order's size first."));
        paper::form::field_footer(ui, error.as_ref(), hint);
    }
    match edit {
        ConvertEdit::Type(way) => entry.set_mode(modes[way], kind, basis, units),
        ConvertEdit::Show(way) => entry.shown = modes[way],
        ConvertEdit::None | ConvertEdit::Typed => {}
    }
    ui.add_space(12.0);
}
