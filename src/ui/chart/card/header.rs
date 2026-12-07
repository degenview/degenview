//! The header row drawn over the top of the plot: the market, its bar's change and its price,
//! the indicator legend and the header's buttons.

use super::*;
use crate::i18n::tr;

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
        multi: bool,
    ) {
        let header_width = ui.available_width();
        // The body sets the card's own copy; the header is drawn from the market it is given.
        let places = source.quoted_decimals(symbol);
        // A multi-chart card closes itself; CoinMarketCap's single chart has nothing else to close.
        let show_close = multi || source == DataSource::CoinMarketCap;
        let buttons_width = if show_close {
            BTN_SIZE * 2.0 + BTN_GAP
        } else {
            BTN_SIZE
        };
        let buttons_reserved = buttons_width + BUTTONS_GAP_AFTER + BUTTONS_RIGHT_PAD;
        // The right end holds the star, the close cross and little else.
        let paper_price = if self.paper.trading_enabled {
            candles
                .last()
                .map(|last| self.price_format().format(last.close))
        } else {
            None
        };
        let live_pills = self.live.pills_visible();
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
            // The star and close buttons and the gap after them.
            + buttons_reserved
            // And what the pills need beyond the buttons to stay clear of the price axis.
            + if paper_price.is_some() || live_pills {
                (self.axis_clearance() - buttons_reserved).max(0.0)
            } else {
                0.0
            };
        let title_block_width = (header_width - reserved).max(96.0);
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
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.dnd_drag_source(egui::Id::unique(("chart-drag", drag_id)), drag_id, |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 20.0), Sense::hover());
                    let color = theme::text_secondary().gamma_multiply(0.7);
                    for x in [-2.0, 2.0] {
                        for y in [-4.0, 0.0, 4.0] {
                            ui.painter()
                                .circle_filled(rect.center() + Vec2::new(x, y), 1.0, color);
                        }
                    }
                })
                .response
                .on_hover_text(tr!("Drag to reorder charts"));
                ui.vertical(|ui| {
                    ui.set_width(title_content_width);
                    ui.spacing_mut().item_spacing.y = -3.0;
                    ui.horizontal(|ui| {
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
                        if icon_response.settings_tip(source).clicked() {
                            action.settings_requested = source != DataSource::CoinMarketCap;
                        }
                        let title_max_width = (title_content_width
                            - 26.0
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
                        let delay = self.shown_delay(symbol, source).map(|delay| {
                            let words = crate::model::labels::data_delay(delay);
                            let widths = DelayWidths {
                                words: gap + measure(ui, &words, 12.0),
                                badge: gap + crate::ui::kit::delay_badge_size(ui).x,
                            };
                            (delay, words, widths)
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
                        if ui
                            .scope(|ui| {
                                ui.set_max_width(name_max_width);
                                ui.add(
                                    egui::Label::new(egui::RichText::new(name).size(13.0).strong())
                                        .truncate()
                                        .sense(Sense::click()),
                                )
                            })
                            .inner
                            .settings_tip(source)
                            .clicked()
                        {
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
                        match (fit.delay, delay) {
                            (Some(DelayMark::Words), Some((_, words, _))) => {
                                ui.label(
                                    egui::RichText::new(words)
                                        .size(12.0)
                                        .color(crate::ui::kit::Tone::Warning.text()),
                                )
                                .on_hover_text(tr!("Data is delayed"));
                            }
                            (Some(DelayMark::Badge), Some((delay, _, _))) => {
                                crate::ui::kit::delay_badge(ui, delay);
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
                    ui.spacing_mut().item_spacing.x = BUTTONS_GAP_AFTER;
                    ui.add_space(BUTTONS_RIGHT_PAD);
                    let favorite_icon = if is_favorite {
                        Icon::StarFill
                    } else {
                        Icon::Star
                    };
                    let favorite_color = if is_favorite {
                        theme::text_primary()
                    } else {
                        theme::text_secondary()
                    };
                    let favorite_tip = if is_favorite {
                        tr!("Remove from watchlist")
                    } else {
                        tr!("Add to watchlist")
                    };
                    // The star and the close cross share one compact row at the header's top.
                    let favorite = ui
                        .allocate_ui_with_layout(
                            Vec2::new(buttons_width, ui.available_height()),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.add_space(-1.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = BTN_GAP;
                                    let favorite = icons::button(
                                        ui,
                                        favorite_icon,
                                        BTN_SIZE,
                                        favorite_color,
                                        favorite_tip,
                                    );
                                    if show_close
                                        && icons::button(
                                            ui,
                                            Icon::Xmark,
                                            BTN_SIZE,
                                            theme::text_secondary(),
                                            tr!("Remove Chart"),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        action.remove_requested = true;
                                    }
                                    favorite
                                })
                                .inner
                            },
                        )
                        .inner;
                    favorite.context_menu(|ui| {
                        ui.label(egui::RichText::new(tr!("Add to Watchlist")).small().weak());
                        for list in watchlists {
                            let mut included = list.contains_market;
                            if ui.checkbox(&mut included, &list.name).changed() {
                                action.watchlist_change = Some((list.id, included));
                                ui.close();
                            }
                        }
                    });
                    // The header is drawn over the plot, whose crosshair cursor would show here.
                    favorite
                        .clone()
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if favorite.clicked() {
                        action.toggle_favorite = true;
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
                        && let Some(side) = pills_beside_star(
                            ui,
                            chart_trading::quick_trade_width(ui, price_text),
                            |ui| chart_trading::quick_trade_buttons(ui, price_text),
                        )
                    {
                        action.quick_trade = Some(side);
                    }
                    if let Some(entry) = self.live.order_entry
                        // Live pills: the broker's own bid and ask, never the chart's last price.
                        && let Some(side) = pills_beside_star(
                            ui,
                            crate::ui::broker::chart_trading::quick_trade_width(
                                ui,
                                self.live.bid.as_deref(),
                                self.live.ask.as_deref(),
                            ),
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

/// Compact size for the header buttons (favorite star and close cross).
const BTN_SIZE: f32 = 18.0;
/// Spacing between the star and the close cross.
const BTN_GAP: f32 = 2.0;
/// Gap after the button group before adjacent elements like trade pills.
const BUTTONS_GAP_AFTER: f32 = 4.0;
/// Extra breathing room to the right of the rightmost header button.
const BUTTONS_RIGHT_PAD: f32 = 3.0;

/// The gap between the trade pills and the price axis they must stay left of.
const AXIS_GAP: f32 = 8.0;

impl ChartCard {
    /// How far from the header's right edge the trade pills must end: the price axis the header is
    /// drawn over, and a gap. Zero before a plot has been drawn, which leaves the pills at the star.
    fn axis_clearance(&self) -> f32 {
        if self.axis_width > 0.0 {
            self.axis_width + AXIS_GAP
        } else {
            0.0
        }
    }
}

/// Draws a group of quick-trade pills in the header's right-to-left end, level with the favourite
/// star: the star is pinned to the header's top, so the pills sit at the top too, lifted until
/// their centre meets the star's (star 27 tall at -3.5, pill 24 tall at -2.0: both centre at 10).
/// `width` is the pills' own, so the group takes exactly its room and nothing after it is pushed.
fn pills_beside_star<R>(
    ui: &mut egui::Ui,
    width: f32,
    pills: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.allocate_ui_with_layout(
        Vec2::new(width, ui.available_height()),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.add_space(-2.0);
            pills(ui)
        },
    )
    .inner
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

/// "Pre-market" or "Post-market" beside a stock's name while its session is shut, with the icon in
/// the session's colour; the size and fill of the replay badge.
fn session_pill(ui: &mut egui::Ui, session: ExtendedSession) {
    let (words, icon) = match session {
        ExtendedSession::Pre => (tr!("Pre-market"), crate::ui::icons::Icon::SunMaxFill),
        ExtendedSession::Post => (tr!("Post-market"), crate::ui::icons::Icon::MoonFill),
    };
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

/// The "Chart settings" hover hint, except where a chart has no settings to open.
trait SettingsTip {
    fn settings_tip(self, source: DataSource) -> Self;
}

impl SettingsTip for egui::Response {
    fn settings_tip(self, source: DataSource) -> Self {
        if source == DataSource::CoinMarketCap {
            self
        } else {
            // The plot's crosshair cursor is set before the header is drawn over it.
            self.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tr!("Chart settings"))
        }
    }
}
