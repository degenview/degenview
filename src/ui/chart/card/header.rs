//! The header row drawn over the top of the plot: the market, its bar's change and its price,
//! the indicator legend and the header's buttons.

use super::*;
use crate::i18n::tr;
use crate::ui::paper::chart_trading::QUICK_TRADE_HEIGHT;

/// The height of the title row, so that its middle is the header's title line.
const TITLE_ROW: f32 = 2.0 * header_buttons::TITLE_LINE;
/// How far the star's own margins eat into the row's gaps, on each side of it.
const STAR_TUCK: f32 = 3.0;
impl ChartCard {
    /// How high the header stands: a second row only where the last one drawn needed it.
    pub fn header_height(&self) -> f32 {
        if self.header_wraps.get() {
            HEADER_TWO_ROWS
        } else {
            HEADER_HEIGHT
        }
    }

    /// Header row. Reordering has its own handle so clicking the market title
    /// never moves its icon and text into egui's drag preview layer.
    #[allow(clippy::too_many_arguments)]
    pub fn header(
        &self,
        ui: &mut egui::Ui,
        symbol: &str,
        source: DataSource,
        candles: &[Kline],
        replaying: bool,
        is_favorite: bool,
        watchlists: &[WatchlistMembership],
        action: &mut ChartCardAction,
        drag_id: u64,
    ) {
        let header_width = ui.available_width();
        let mut controls = self.header_controls.borrow_mut();
        controls.clear();
        // The body sets the card's own copy; the header is drawn from the market it is given.
        let places = source.quoted_decimals(symbol);
        // The right end holds the cross and little else. A chart alone in its tab has none, except
        // a CoinMarketCap gauge, which nothing else would remove.
        let closable = self.closable || source == DataSource::CoinMarketCap;
        let corner_end = header_buttons::corner_reach(closable);
        let paper_price = if self.paper.trading_enabled {
            candles
                .last()
                .map(|last| self.price_format().format(last.close))
        } else {
            None
        };
        let metatrader_bar = source == DataSource::MetaTrader;
        let live_pills = self.live.pills_visible() && !metatrader_bar;
        let reserved = 108.0
            + paper_price.as_deref().map_or(0.0, |price_text| {
                chart_trading::quick_trade_width(ui, price_text) + 8.0
            })
            + if live_pills {
                crate::ui::broker::chart_trading::quick_trade_width(
                    ui,
                    self.live.bid.as_deref(),
                    self.live.ask.as_deref(),
                ) + 8.0
            } else {
                0.0
            }
            // The corner and the gap after it.
            + corner_end
            // And what the pills need beyond it to stay clear of the price axis.
            + if paper_price.is_some() || live_pills {
                (self.axis_clearance() - corner_end).max(0.0)
            } else {
                0.0
            };
        let title_block_width = (header_width - reserved).max(96.0);
        // What the title is painted on.
        let ink = theme::text_on(CanvasStyle::resolve(&self.appearance.canvas).fill.head());
        let title_content_width = title_block_width - 18.0;
        let show_replay_badge = replaying && header_width >= 430.0;
        let session_badge = self
            .shown_extended_quote()
            .map(|extended| extended.session)
            .filter(|_| header_width >= 360.0);
        // The bar's change, longest first: price and percent where a price difference means
        // something, and the percent alone where it does not or the room is too tight.
        let change = self
            .bar_change
            .filter(|_| self.appearance.canvas.status_line.bar_change);
        let priced = !source.is_prediction_market() && source != DataSource::CoinMarketCap;
        let texts = |change: BarChange| {
            priced
                .then(|| {
                    let pinned = self.appearance.price_format();
                    change.text(Some(PriceFormat {
                        decimals: pinned.decimals.or(places),
                        in_units: source.quoted_in_units(symbol),
                        ..pinned
                    }))
                })
                .into_iter()
                .chain([change.text(None)])
                .collect::<Vec<_>>()
        };
        let mut inline_change = None;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), self.header_height()),
            // Top-aligned: what shares the title line is placed on it, however tall the header is.
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                if !self.preview {
                    controls.push(self.drag_handle(ui, drag_id));
                }
                ui.vertical(|ui| {
                    ui.set_width(title_content_width);
                    ui.spacing_mut().item_spacing.y = -3.0;
                    let row = Vec2::new(title_content_width, TITLE_ROW);
                    let along = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(row, along, |ui| {
                        ui.set_min_height(TITLE_ROW);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (icon_rect, icon_response) =
                            ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                        crate::ui::kit::chart_icon_with_label(
                            ui,
                            icon_rect,
                            symbol,
                            self.title.as_deref().unwrap_or(symbol),
                            source,
                            true,
                        );
                        controls.push(icon_response.rect);
                        if icon_response.settings_tip(source, self.preview).clicked() {
                            action.settings_requested = source != DataSource::CoinMarketCap;
                        }
                        // The star keeps its place however narrow the card: the words make room.
                        let star_width = if self.preview {
                            0.0
                        } else {
                            ui.spacing().item_spacing.x + header_buttons::SIZE - 2.0 * STAR_TUCK
                        };
                        let title_max_width = (title_content_width
                            - 26.0
                            - star_width
                            - if show_replay_badge { 72.0 } else { 0.0 }
                            - if session_badge.is_some() { 104.0 } else { 0.0 })
                        .max(20.0);
                        // What follows the name is dropped step by step (exchange, then
                        // timeframe) before the name itself is cut short to make room.
                        let name = self.header_name(symbol, source);
                        let measure = |ui: &egui::Ui, text: &str, size: f32| {
                            ui.painter()
                                .layout_no_wrap(
                                    text.to_owned(),
                                    egui::FontId::proportional(size),
                                    theme::text_primary(),
                                )
                                .size()
                                .x
                        };
                        let name_width = measure(ui, &name, 13.0);
                        let gap = ui.spacing().item_spacing.x;
                        // The dot is a label of its own, so each part costs a gap.
                        let dot_width = measure(ui, "·", 12.0) + gap;
                        let mut contexts = self.header_contexts(source);
                        // A context costs its dot too.
                        let context_widths: Vec<f32> = contexts
                            .iter()
                            .map(|context| gap + dot_width + measure(ui, context, 12.0))
                            .collect();
                        // A late price, or one of the user's series gone quiet, which has no
                        // letter of its own and is always said in words.
                        let delayed = self.shown_delay(symbol, source);
                        let late = delayed.is_some() || self.shown_stale();
                        let delay = late.then(|| {
                            let words = delayed.map_or_else(
                                || tr!("Stale").to_owned(),
                                crate::model::labels::data_delay,
                            );
                            let word_width = gap + measure(ui, &words, 12.0);
                            let widths = DelayWidths {
                                words: word_width,
                                badge: delayed.map_or(word_width, |_| {
                                    gap + crate::ui::kit::delay_badge_size(ui).x
                                }),
                            };
                            (delayed, words, widths)
                        });
                        let fit = fit_title(
                            title_max_width - name_width,
                            &context_widths,
                            delay.as_ref().map(|(_, _, widths)| *widths),
                        );
                        let context = fit.context.map(|index| contexts.swap_remove(index));
                        let delay_width = match (fit.delay, &delay) {
                            (Some(DelayMark::Words), Some((_, _, widths))) => widths.words,
                            (Some(DelayMark::Badge), Some((_, _, widths))) => widths.badge,
                            _ => 0.0,
                        };
                        // The bar's change follows the title where the row holds all of it, and
                        // else wraps under it, as TradingView's legend does.
                        let before_change = name_width
                            + fit.context.map_or(0.0, |index| context_widths[index])
                            + delay_width;
                        if let Some(change) = change
                            && let Some(text) = texts(change).into_iter().next()
                            && before_change + gap + measure(ui, &text, 12.0) <= title_max_width
                        {
                            inline_change = Some((text, change.color));
                        }
                        // With nothing but the badge after it, the name leaves it its room.
                        let name_max_width =
                            if context.is_some() || fit.delay == Some(DelayMark::Words) {
                                name_width + 4.0
                            } else {
                                (title_max_width - delay_width).max(20.0)
                            };
                        let name_response = ui
                            .scope(|ui| {
                                ui.set_max_width(name_max_width);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(name).size(13.0).color(ink),
                                    )
                                    .truncate()
                                    .sense(Sense::click()),
                                )
                            })
                            .inner;
                        controls.push(name_response.rect);
                        if name_response.settings_tip(source, self.preview).clicked() {
                            action.settings_requested = source != DataSource::CoinMarketCap;
                        }
                        if let Some(context) = context {
                            ui.label(
                                egui::RichText::new("·")
                                    .size(12.0)
                                    .color(theme::text_secondary()),
                            );
                            ui.label(
                                egui::RichText::new(context)
                                    .size(12.0)
                                    .color(theme::text_secondary()),
                            );
                        }
                        if !self.preview {
                            ui.add_space(-STAR_TUCK);
                            let tip = if is_favorite {
                                tr!("Remove from watchlist")
                            } else {
                                tr!("Add to watchlist")
                            };
                            let star =
                                header_buttons::star(ui, is_favorite, ink, tip, watchlists, action);
                            controls.push(star.rect);
                            ui.add_space(-STAR_TUCK);
                        }
                        match (fit.delay, delay) {
                            (Some(DelayMark::Badge), Some((Some(delayed), _, _))) => {
                                crate::ui::kit::delay_badge(ui, delayed);
                            }
                            (Some(_), Some((delayed, words, _))) => {
                                ui.label(
                                    egui::RichText::new(words)
                                        .size(12.0)
                                        .color(crate::ui::kit::Tone::Warning.text()),
                                )
                                .on_hover_text(match delayed {
                                    Some(_) => tr!("Data is delayed"),
                                    None => tr!("No new data for longer than expected"),
                                });
                            }
                            _ => {}
                        }
                        if show_replay_badge {
                            // The size and fill of an indicator pill (chart_indicator_strip).
                            let label = crate::ui::kit::galley(
                                ui,
                                tr!("Replay"),
                                10.0,
                                crate::ui::kit::MEDIUM,
                                crate::ui::kit::primary(0.7),
                                f32::INFINITY,
                            );
                            let (rect, response) = ui.allocate_exact_size(
                                Vec2::new(8.0 + 9.0 + 4.0 + label.size().x + 8.0, 20.0),
                                Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(rect, 10.0, crate::ui::kit::primary(0.06));
                            crate::ui::icons::paint(
                                ui.painter(),
                                Rect::from_center_size(
                                    Pos2::new(rect.left() + 8.0 + 4.5, rect.center().y),
                                    Vec2::splat(9.0),
                                ),
                                crate::ui::icons::Icon::ClockArrow,
                                theme::REPLAY,
                            );
                            ui.painter().galley(
                                Pos2::new(
                                    rect.left() + 21.0,
                                    rect.center().y - label.size().y / 2.0,
                                ),
                                label,
                                crate::ui::kit::primary(0.7),
                            );
                            response.on_hover_text(tr!("Historical replay"));
                        }
                        if let Some(session) = session_badge {
                            session_pill(ui, session);
                        }
                        if let Some((text, color)) = &inline_change {
                            ui.label(egui::RichText::new(text).size(12.0).color(*color));
                        }
                    });
                    // A second row only for what the first has no room for: the change, or the
                    // value of an index series, written on its 0–100 scale. A gauge card writes
                    // its reading itself.
                    let index = candles
                        .last()
                        .filter(|_| {
                            source == DataSource::CoinMarketCap
                                && !body::draws_gauge(symbol, source)
                        })
                        .map(|last| format!("{:.0} / 100", last.close));
                    let wrapped = change
                        .filter(|_| inline_change.is_none())
                        .and_then(|change| {
                            let fits = |text: &String| {
                                ui.painter()
                                    .layout_no_wrap(
                                        text.clone(),
                                        egui::FontId::proportional(11.0),
                                        change.color,
                                    )
                                    .size()
                                    .x
                                    <= title_content_width
                            };
                            texts(change)
                                .into_iter()
                                .find(fits)
                                .map(|text| (text, change.color))
                        });
                    self.header_wraps.set(index.is_some() || wrapped.is_some());
                    if self.header_wraps.get() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if let Some(index) = index {
                                ui.label(
                                    egui::RichText::new(index)
                                        .size(11.0)
                                        .color(theme::text_secondary()),
                                );
                            }
                            if let Some((text, color)) = wrapped {
                                ui.label(egui::RichText::new(text).color(color).size(11.0));
                            }
                        });
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(cross) = header_buttons::corner(ui, closable) {
                        controls.push(cross.rect);
                        action.remove_requested |= cross.clicked();
                    }
                    if paper_price.is_some() || self.live.pills_visible() {
                        // The header is drawn over the plot, so the pills would cover the price
                        // axis: move them left until they end a gap before it.
                        let used = ui.max_rect().right() - ui.cursor().max.x;
                        let missing = self.axis_clearance() - used;
                        if missing > 0.0 {
                            ui.add_space(missing);
                        }
                    }
                    if let Some(price_text) = &paper_price
                        && let Some(side) = pills_on_title_line(
                            ui,
                            chart_trading::quick_trade_width(ui, price_text),
                            &mut controls,
                            |ui| chart_trading::quick_trade_buttons(ui, price_text),
                        )
                    {
                        action.quick_trade = Some(side);
                    }
                    if !metatrader_bar
                        && let Some(entry) = self.live.order_entry
                        // Live pills: the broker's own bid and ask, never the chart's last price.
                        && let Some(side) = pills_on_title_line(
                            ui,
                            crate::ui::broker::chart_trading::quick_trade_width(
                                ui,
                                self.live.bid.as_deref(),
                                self.live.ask.as_deref(),
                            ),
                            &mut controls,
                            |ui| {
                                crate::ui::broker::chart_trading::quick_trade_buttons(
                                    ui,
                                    &self.live.broker_name,
                                    self.live.bid.as_deref(),
                                    self.live.ask.as_deref(),
                                    entry,
                                )
                            },
                        )
                    {
                        action.live_trade = Some(side);
                    }
                });
            },
        );
    }
}

pub(super) fn account_job(
    summary: &crate::ui::broker::chart_trading::MetaTraderAccountSummary,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let money = |value: Option<degenview_brokers::Decimal>, signed| {
        value
            .and_then(|value| summary.currency.money(value, signed))
            .unwrap_or_else(|| "—".to_owned())
    };
    let format = |color| egui::TextFormat {
        font_id: egui::FontId::proportional(11.5),
        color,
        ..Default::default()
    };
    let secondary = theme::text_secondary();
    job.append(tr!("Bal."), 0.0, format(secondary));
    job.append(
        &format!(" {}", money(summary.totals.balance, false)),
        0.0,
        format(if summary.fresh {
            theme::text_primary()
        } else {
            secondary
        }),
    );
    job.append(&format!("  {}", tr!("P&L")), 0.0, format(secondary));
    let floating = summary
        .totals
        .floating
        .map(|value| value.round_dp(summary.currency.digits.min(12)));
    let tint = if summary.fresh {
        match floating.map(|value| value.cmp(&degenview_brokers::Decimal::ZERO)) {
            Some(std::cmp::Ordering::Greater) => theme::up(),
            Some(std::cmp::Ordering::Less) => theme::down(),
            _ => secondary,
        }
    } else {
        secondary
    };
    job.append(&format!(" {}", money(floating, true)), 0.0, format(tint));
    if !summary.fresh {
        job.append(
            &format!("   {}", tr!("Stale")),
            0.0,
            format(theme::caution()),
        );
    }
    job
}

#[cfg(test)]
#[test]
fn metatrader_account_summary_shows_the_broker_total_in_account_currency() {
    use crate::model::metatrader::{AccountCurrency, AccountTotals};
    use crate::ui::broker::chart_trading::MetaTraderAccountSummary;
    use degenview_brokers::Decimal;

    let currency = AccountCurrency {
        code: "IDC".into(),
        digits: 2,
    };
    for (floating, fresh, value, color) in [
        (Decimal::new(423, 2), true, "+4.23 IDC", theme::up()),
        (Decimal::new(-423, 2), true, "−4.23 IDC", theme::down()),
        (Decimal::ZERO, true, "0.00 IDC", theme::text_secondary()),
        (
            Decimal::new(-423, 2),
            false,
            "−4.23 IDC",
            theme::text_secondary(),
        ),
    ] {
        let job = account_job(&MetaTraderAccountSummary {
            currency: currency.clone(),
            totals: AccountTotals {
                balance: Some(Decimal::from(1200)),
                floating: Some(floating),
                ..Default::default()
            },
            fresh,
        });
        assert!(job.text.contains("Bal. 1,200.00 IDC"));
        assert!(job.text.contains(&format!("P&L {value}")));
        assert_eq!(job.text.ends_with("Stale"), !fresh);
        let start = job.text.rfind(value).unwrap();
        let amount = job
            .sections
            .iter()
            .find(|section| section.byte_range.start.0 <= start && start < section.byte_range.end.0)
            .unwrap();
        assert_eq!(amount.format.color, color);
    }
}

#[cfg(test)]
#[test]
#[ignore = "writes pictures"]
fn gallery_of_metatrader_account_header() {
    use crate::model::metatrader::{AccountCurrency, AccountTotals};
    use crate::ui::{broker::chart_trading::MetaTraderAccountSummary, render_tests::Screen};
    use degenview_brokers::Decimal;

    let _restore = theme::RestoreDefaultTheme;
    for (width, fresh, name) in [
        (890.0, true, "metatrader-account-wide"),
        (330.0, false, "metatrader-account-narrow"),
    ] {
        let mut card = ChartCard::default();
        card.live.order_entry = Some(Ok(()));
        card.live.broker_name = "MetaTrader 5".to_owned();
        card.live.bid = Some("3565.793".into());
        card.live.ask = Some("3565.993".into());
        card.live.metatrader_account = Some(MetaTraderAccountSummary {
            currency: AccountCurrency {
                code: "IDC".into(),
                digits: 2,
            },
            totals: AccountTotals {
                balance: Some(Decimal::new(2_512_783_308, 2)),
                floating: Some(Decimal::new(-547_650, 2)),
                ..Default::default()
            },
            fresh,
        });
        let mut screen = Screen::new(egui::vec2(width, 115.0));
        let mut draw = |ui: &mut egui::Ui| {
            card.header(
                ui,
                "XAUUSD.a",
                DataSource::MetaTrader,
                &[],
                false,
                false,
                &[],
                &mut ChartCardAction::default(),
                1,
            );
        };
        screen.run(Vec::new(), &mut draw);
        let output = screen.run(Vec::new(), &mut draw);
        screen.save(name, output);
    }
}

impl ChartCard {
    /// The grip a chart is dragged by to another place in its grid.
    fn drag_handle(&self, ui: &mut egui::Ui, drag_id: u64) -> Rect {
        ui.dnd_drag_source(egui::Id::unique(("chart-drag", drag_id)), drag_id, |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, TITLE_ROW), Sense::hover());
            let color = theme::text_secondary().gamma_multiply(0.7);
            for x in [-2.0, 2.0] {
                for y in [-4.0, 0.0, 4.0] {
                    ui.painter()
                        .circle_filled(rect.center() + Vec2::new(x, y), 1.0, color);
                }
            }
        })
        .response
        .on_hover_text(tr!("Drag to reorder charts"))
        .rect
    }
}

/// The gap between the trade pills and the price axis they must stay left of.
const AXIS_GAP: f32 = 8.0;

impl ChartCard {
    /// Where the header's buttons stood last frame, for tests that hover them.
    #[cfg(test)]
    pub fn header_control_rects(&self) -> Vec<Rect> {
        self.header_controls.borrow().clone()
    }

    /// Whether the pointer is on a button over the plot, other than the legend's and the overlay
    /// card's, which answer for themselves.
    pub(super) fn control_has_pointer(&self, ctx: &egui::Context) -> bool {
        ctx.pointer_latest_pos().is_some_and(|at| {
            let header = self.header_controls.borrow();
            header
                .iter()
                .chain(&self.plot_controls)
                .any(|rect| rect.contains(at))
        })
    }

    /// How far from the header's right edge the trade pills must end: the price axis the header is
    /// drawn over, and a gap. Zero before a plot has been drawn, which leaves the pills at the corner.
    fn axis_clearance(&self) -> f32 {
        if self.axis_width > 0.0 {
            self.axis_width + AXIS_GAP
        } else {
            0.0
        }
    }
}

/// Draws a group of quick-trade pills in the header's right-to-left end, level with the header's
/// buttons on the title line. `width` is the pills' own, so the group takes exactly its
/// room and nothing after it is pushed.
fn pills_on_title_line<R>(
    ui: &mut egui::Ui,
    width: f32,
    controls: &mut Vec<Rect>,
    pills: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let drawn = ui.allocate_ui_with_layout(
        Vec2::new(width, ui.available_height()),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.add_space(header_buttons::TITLE_LINE - QUICK_TRADE_HEIGHT / 2.0);
            pills(ui)
        },
    );
    controls.push(drawn.response.rect);
    drawn.inner
}

/// What says a market is late, after its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DelayMark {
    /// `15 min delayed`.
    Words,
    /// The "D" alone, where the words have no room.
    Badge,
}

/// What each [`DelayMark`] takes of the title row, the gap before it included.
#[derive(Clone, Copy, Debug)]
pub(super) struct DelayWidths {
    pub words: f32,
    pub badge: f32,
}

/// What follows the name in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TitleFit {
    /// Which of the contexts, if any.
    pub context: Option<usize>,
    pub delay: Option<DelayMark>,
}

/// Fits what follows the name into `room`. `contexts` are widths, longest first. A late market is
/// always marked: its context gets shorter before the words become the badge, and the badge stays
/// where nothing else does (the name is then cut to keep it).
pub(super) fn fit_title(room: f32, contexts: &[f32], delay: Option<DelayWidths>) -> TitleFit {
    let fits = |extra: f32| contexts.iter().position(|width| width + extra <= room);
    let Some(delay) = delay else {
        return TitleFit {
            context: fits(0.0),
            delay: None,
        };
    };
    let with_words = fits(delay.words);
    if with_words.is_some() || (contexts.is_empty() && delay.words <= room) {
        return TitleFit {
            context: with_words,
            delay: Some(DelayMark::Words),
        };
    }
    TitleFit {
        context: contexts
            .last()
            .filter(|width| *width + delay.badge <= room)
            .map(|_| contexts.len() - 1),
        delay: Some(DelayMark::Badge),
    }
}

/// "Pre-market", "Post-market" or "Overnight" beside a stock's name while its session is shut, with the icon in
/// the session's colour; the size and fill of the replay badge.
fn session_pill(ui: &mut egui::Ui, session: ExtendedSession) {
    let words = crate::model::labels::extended_session(session);
    let icon = crate::ui::icons::Icon::of_session(session);
    let label = crate::ui::kit::galley(
        ui,
        words,
        10.0,
        crate::ui::kit::MEDIUM,
        crate::ui::kit::primary(0.7),
        f32::INFINITY,
    );
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(8.0 + 9.0 + 4.0 + label.size().x + 8.0, 20.0),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, 10.0, crate::ui::kit::primary(0.06));
    crate::ui::icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(rect.left() + 8.0 + 4.5, rect.center().y),
            Vec2::splat(9.0),
        ),
        icon,
        theme::extended_session(session),
    );
    ui.painter().galley(
        Pos2::new(rect.left() + 21.0, rect.center().y - label.size().y / 2.0),
        label,
        crate::ui::kit::primary(0.7),
    );
}

/// The hover hint of the market's icon and name: "Chart settings", or the preview's market search, except where a chart has no settings to open.
trait SettingsTip {
    fn settings_tip(self, source: DataSource, preview: bool) -> Self;
}

impl SettingsTip for egui::Response {
    fn settings_tip(self, source: DataSource, preview: bool) -> Self {
        if source == DataSource::CoinMarketCap {
            self
        } else {
            // The plot's crosshair cursor is set before the header is drawn over it.
            self.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if preview {
                    tr!("Search symbol")
                } else {
                    tr!("Chart settings")
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::editor_theme::{Rgba, contrast::contrast_ratio};
    use crate::ui::render_tests::Screen;
    use eframe::egui::{Color32, Shape, vec2};

    /// The colour the header writes `words` in.
    fn ink_of(card: &ChartCard, words: &str) -> Color32 {
        fn find(shape: &Shape, words: &str) -> Option<Color32> {
            match shape {
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, words)),
                Shape::Text(text) if text.galley.text() == words => {
                    let own = text.galley.job.sections.first().map(|s| s.format.color);
                    text.override_text_color
                        .or(own.filter(|color| *color != Color32::PLACEHOLDER))
                        .or(Some(text.fallback_color))
                }
                _ => None,
            }
        }
        let mut screen = Screen::new(vec2(800.0, 100.0));
        let mut draw = |ui: &mut egui::Ui| {
            card.header(
                ui,
                words,
                DataSource::Binance,
                &[],
                false,
                true,
                &[],
                &mut ChartCardAction::default(),
                1,
            );
        };
        screen.run(Vec::new(), &mut draw);
        let output = screen.run(Vec::new(), &mut draw);
        output
            .shapes
            .iter()
            .find_map(|clipped| find(&clipped.shape, words))
            .unwrap_or_else(|| panic!("{words} is not written"))
    }

    #[test]
    fn the_symbol_name_can_be_read_on_whatever_the_chart_is_painted() {
        for background in [[255, 255, 255, 255], [0, 0, 0, 255], [128, 128, 128, 255]] {
            let mut card = ChartCard::default();
            card.appearance_mut().canvas.background.solid = Some(background);
            let ink = ink_of(&card, "BTCUSDT");
            let rgba = |[r, g, b, a]: [u8; 4]| Rgba::new(r, g, b, a);
            let contrast = contrast_ratio(rgba(ink.to_array()), rgba(background));
            assert!(contrast >= 3.0, "{ink:?} on {background:?}: {contrast}");
        }
    }
}
