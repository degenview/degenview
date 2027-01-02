//! Draggable MetaTrader account and market-order controls over the chart.

use crate::i18n::tr;
use crate::model::metatrader::parse_positive_decimal;
use crate::ui::broker::chart_trading::{
    BrokerCardState, BrokerOverlayAction, MetaTraderAccountSummary, market_trade_buttons,
    quick_trade_width,
};
use crate::ui::chart::card::header::account_job;
use crate::ui::{kit, theme};
use degenview_brokers::Decimal;
#[cfg(test)]
use degenview_brokers::Side;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Vec2};

const MARGIN: f32 = 8.0;
const GRIP_WIDTH: f32 = 16.0;
const GAP: f32 = 4.0;
const LOT_PRESETS: [Decimal; 6] = [
    Decimal::from_parts(1, 0, 0, false, 2),
    Decimal::from_parts(5, 0, 0, false, 2),
    Decimal::from_parts(1, 0, 0, false, 1),
    Decimal::from_parts(25, 0, 0, false, 2),
    Decimal::from_parts(5, 0, 0, false, 1),
    Decimal::ONE,
];

pub(super) fn show(
    host: &mut egui::Ui,
    chart_id: u64,
    plot: Rect,
    summary: &MetaTraderAccountSummary,
    lot_scope: Id,
    live: &BrokerCardState,
    entry: Result<(), crate::model::broker::chart::Unavailable>,
) -> (egui::Response, Option<BrokerOverlayAction>) {
    let (bid, ask) = (live.bid.as_deref(), live.ask.as_deref());
    let lot_id = lot_scope.with("market-lots");
    let lots = host
        .ctx()
        .data(|data| data.get_temp::<Decimal>(lot_id).unwrap_or(LOT_PRESETS[0]));
    let account = account_job(summary);
    let account_width = host.painter().layout_job(account.clone()).size().x;
    let lot_label = lots.to_string();
    let lot_width = kit::fitted_picker_width(host, 0.0, std::slice::from_ref(&lot_label));
    let trade_width = quick_trade_width(host, bid, ask) + lot_width + GAP;
    let content_width = GRIP_WIDTH
        + 6.0
        + account_width
        + host.spacing().button_padding.x * 2.0
        + GAP * 2.0
        + trade_width
        + 1.0;
    let width = (content_width + MARGIN * 2.0).min((plot.width() - 8.0).max(0.0));
    let stacked = content_width + MARGIN * 2.0 > plot.width() - 8.0;
    let area_id = Id::unique(("metatrader-trade-strip-v2", chart_id));
    let position_id = area_id.with("position");
    let bounds = plot.shrink(4.0);
    let default = Pos2::new(bounds.right() - 8.0, bounds.top() + 8.0);
    let ctx = host.ctx();
    let position = ctx
        .data(|data| data.get_temp::<Pos2>(position_id))
        .unwrap_or(default);
    let area = egui::Area::new(area_id)
        .order(egui::Order::Middle)
        .pivot(Align2::RIGHT_TOP)
        .current_pos(position)
        .constrain_to(bounds)
        .default_width(width)
        .movable(false)
        .interactable(true)
        .sense(Sense::hover())
        .show(ctx, |ui| {
            ui.set_max_width(width);
            egui::Frame::new()
                .fill(theme::floating())
                .stroke(Stroke::new(1.0, theme::card_border(false)))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .shadow(egui::Shadow {
                    offset: [0, 3],
                    blur: 10,
                    spread: 0,
                    color: Color32::from_black_alpha(48),
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let account_row = |ui: &mut egui::Ui| {
                        let delta = grip(ui).drag_delta();
                        ui.add_space(6.0);
                        let response = ui.add(
                            egui::Button::new(account.clone())
                                .fill(theme::well_fill())
                                .min_size(egui::vec2(0.0, kit::outline::HEIGHT))
                                .truncate(),
                        );
                        let opened = response.clicked();
                        response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tr!("MetaTrader 5 account report"));
                        (opened, delta)
                    };
                    let controls = |ui: &mut egui::Ui| {
                        let lots = lot_picker(ui, lot_id, lots, &lot_label, lot_width);
                        ui.add_space(GAP);
                        market_trade_buttons(ui, &live.broker_name, bid, ask, entry)
                            .map(|side| (side, lots))
                    };
                    let (order, (report, delta)) = if stacked {
                        let account = ui.horizontal(account_row).inner;
                        let order = if trade_width + MARGIN * 2.0 <= width {
                            ui.horizontal(controls).inner
                        } else {
                            let lots = lot_picker(ui, lot_id, lots, &lot_label, lot_width);
                            market_trade_buttons(ui, &live.broker_name, bid, ask, entry)
                                .map(|side| (side, lots))
                        };
                        (order, account)
                    } else {
                        ui.horizontal(|ui| {
                            let account = account_row(ui);
                            ui.add_space(GAP);
                            ui.separator();
                            ui.add_space(GAP);
                            (controls(ui), account)
                        })
                        .inner
                    };
                    let action = if report {
                        Some(BrokerOverlayAction::MetaTraderAccountReport)
                    } else {
                        order.map(|(side, lots)| BrokerOverlayAction::MetaTraderMarket {
                            side,
                            lots,
                        })
                    };
                    (action, delta)
                })
                .inner
        });
    let (order, delta) = area.inner;
    if delta != Vec2::ZERO {
        let size = area.response.rect.size();
        let position = Pos2::new(
            (position.x + delta.x)
                .clamp((bounds.left() + size.x).min(bounds.right()), bounds.right()),
            (position.y + delta.y)
                .clamp(bounds.top(), (bounds.bottom() - size.y).max(bounds.top())),
        );
        ctx.data_mut(|data| data.insert_temp(position_id, position));
    }
    (area.response, order)
}

fn lot_picker(ui: &mut egui::Ui, id: Id, lots: Decimal, current: &str, width: f32) -> Decimal {
    let label = tr!("Volume in lots");
    let response = ui
        .push_id(id, |ui| {
            kit::picker_trigger(ui, width, kit::outline::HEIGHT, Some(current), label, true)
        })
        .inner
        .on_hover_text(label);
    let popup = kit::menu_popup(&response)
        .frame(kit::menu_frame().inner_margin(egui::Margin::symmetric(4, 3)))
        .align(egui::RectAlign::BOTTOM_START)
        .gap(4.0);
    let selected = kit::show_popup(&response, popup, |ui| {
        let presets = LOT_PRESETS.map(|value| value.to_string());
        let apply = tr!("Apply");
        let labels = presets.each_ref().map(String::as_str);
        let apply_width = kit::push_button_width(ui, None, apply);
        let text_width = |text, size| {
            kit::galley(
                ui,
                text,
                size,
                kit::REGULAR,
                Color32::PLACEHOLDER,
                f32::INFINITY,
            )
            .size()
            .x
            .ceil()
        };
        let caption_width = text_width(label, kit::size::CAPTION);
        let field_min = text_width("0.0000", kit::size::BODY) + 16.0;
        kit::menu_scope(ui, 0.0);
        kit::menu_fit(ui, &labels);
        ui.set_width(
            ui.available_width()
                .max(caption_width)
                .max(field_min + GAP + apply_width),
        );
        for (preset, text) in LOT_PRESETS.into_iter().zip(&presets) {
            let row = kit::MenuRow {
                checked: lots == preset,
                ..kit::MenuRow::new(text)
            };
            if kit::compact_menu_row(ui, row).clicked() {
                ui.close();
                return Some(preset);
            }
        }
        ui.add_space(GAP);
        kit::divider(ui);
        ui.add_space(GAP);
        let caption = ui.label(kit::text(
            label,
            kit::size::CAPTION,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.add_space(3.0);
        let draft_id = id.with("draft");
        let mut draft = if response.clicked() {
            String::new()
        } else {
            ui.ctx()
                .data(|data| data.get_temp(draft_id))
                .unwrap_or_default()
        };
        let (field, applied, value) = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                let focused = ui.memory(|memory| memory.has_focus(draft_id));
                let field = ui
                    .add(
                        kit::TextEdit::singleline(&mut draft)
                            .id(draft_id)
                            .hint_text(current.to_owned())
                            .align(Align2::LEFT_CENTER)
                            .frame(
                                kit::input_frame(focused)
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin::symmetric(7, 0)),
                            )
                            .min_size(Vec2::new(0.0, kit::outline::HEIGHT))
                            .desired_width(ui.available_width() - apply_width - GAP),
                    )
                    .labelled_by(caption.id);
                let value = parse_positive_decimal(&draft);
                let applied = kit::push_button(ui, None, apply, value.is_some()).clicked();
                (field, applied, value)
            })
            .inner;
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if (applied || enter) && value.is_some() {
            ui.close();
            return value;
        }
        if field.changed() || response.clicked() {
            ui.ctx().data_mut(|data| data.insert_temp(draft_id, draft));
        }
        None
    })
    .and_then(|shown| shown.inner);
    if let Some(selected) = selected {
        ui.ctx().data_mut(|data| data.insert_temp(id, selected));
        selected
    } else {
        lots
    }
}

fn grip(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(GRIP_WIDTH, 26.0), Sense::click_and_drag());
    let color = if response.hovered() || response.dragged() {
        theme::text_primary()
    } else {
        theme::text_secondary().gamma_multiply(0.72)
    };
    for x in [-2.5, 2.5] {
        for y in [-5.0, 0.0, 5.0] {
            ui.painter()
                .circle_filled(rect.center() + Vec2::new(x, y), 1.25, color);
        }
    }
    let cursor = if response.dragged() {
        egui::CursorIcon::Grabbing
    } else {
        egui::CursorIcon::Grab
    };
    response.on_hover_cursor(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::metatrader::{AccountCurrency, AccountTotals};
    use crate::ui::render_tests::Clicker;
    use std::cell::Cell;

    fn strip(action: &Cell<Option<BrokerOverlayAction>>) -> impl FnMut(&mut egui::Ui) + '_ {
        let live = BrokerCardState {
            broker_name: "MetaTrader 5".into(),
            bid: Some("48893.73".into()),
            ask: Some("48898.21".into()),
            ..Default::default()
        };
        let summary = MetaTraderAccountSummary {
            currency: AccountCurrency {
                code: "IDR".into(),
                digits: 2,
            },
            totals: AccountTotals {
                balance: Some(Decimal::new(281_579_442, 2)),
                floating: Some(Decimal::new(2_576_857, 2)),
                ..Default::default()
            },
            fresh: true,
        };
        move |ui| {
            let (_, trade) = show(
                ui,
                1,
                ui.max_rect(),
                &summary,
                Id::unique("lots"),
                &live,
                Ok(()),
            );
            if trade.is_some() {
                action.set(trade);
            }
        }
    }

    #[test]
    fn metatrader_lot_picker_sets_the_next_order_volume() {
        for width in [650.0, 330.0] {
            choose_lot_and_check_order(width);
        }
    }

    fn choose_lot_and_check_order(width: f32) {
        let order = Cell::new(None);
        let mut draw = strip(&order);
        let mut screen = Clicker::new(egui::vec2(width, 400.0));
        for _ in 0..4 {
            screen.frame(Vec::new(), &mut draw);
        }
        let balance = screen
            .words()
            .into_iter()
            .find(|text| text.starts_with("Bal."))
            .unwrap();
        screen.click_text(&balance, &mut draw);
        assert_eq!(
            order.take(),
            Some(BrokerOverlayAction::MetaTraderAccountReport)
        );
        screen.click_text("0.01", &mut draw);
        screen.click_text("0.05", &mut draw);
        assert!(!screen.popup_open());
        assert_eq!(order.take(), None);
        screen.click_text("BUY  48898.21", &mut draw);
        assert_eq!(
            order.take(),
            Some(BrokerOverlayAction::MetaTraderMarket {
                side: Side::Buy,
                lots: Decimal::new(5, 2),
            })
        );

        screen.click_text("0.05", &mut draw);
        let draft_id = Id::unique("lots").with("market-lots").with("draft");
        let field = screen.context().read_response(draft_id).unwrap();
        screen.click_at(field.rect.center(), &mut draw);
        assert!(screen.popup_open());
        screen.frame(vec![egui::Event::Text("0.075".into())], &mut draw);
        screen.click_text("Apply", &mut draw);
        assert_eq!(order.take(), None);
        screen.click_text("SELL  48893.73", &mut draw);
        assert_eq!(
            order.take(),
            Some(BrokerOverlayAction::MetaTraderMarket {
                side: Side::Sell,
                lots: Decimal::new(75, 3),
            })
        );
    }

    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_metatrader_lot_menu() {
        use crate::model::app_theme::AppTheme;

        let _restore = theme::RestoreDefaultTheme;
        for (width, app_theme, name) in [
            (650.0, AppTheme::Dark, "metatrader-lot-menu-dark"),
            (330.0, AppTheme::Light, "metatrader-lot-menu-light-narrow"),
        ] {
            let order = Cell::new(None);
            let mut draw = strip(&order);
            let mut screen = Clicker::new(egui::vec2(width, 340.0));
            theme::install(&screen.context(), app_theme);
            for _ in 0..4 {
                screen.frame(Vec::new(), &mut draw);
            }
            screen.save(&name.replace("lot-menu", "trade-strip"), &mut draw);
            screen.click_text("0.01", &mut draw);
            assert!(screen.popup_open());
            screen.save(name, &mut draw);
        }
    }
}
