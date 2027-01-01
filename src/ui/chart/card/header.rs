//! The header row drawn over the top of the plot: the market, its bar's change and its price,
//! the indicator legend and the header's buttons.

use super::*;
use crate::i18n::tr;
use crate::ui::paper::chart_trading::QUICK_TRADE_HEIGHT;

/// The height of the title row, so that its middle is the header's title line.
const TITLE_ROW: f32 = 2.0 * header_buttons::TITLE_LINE;
/// How far the star's own margins eat into the row's gaps, on each side of it.
const STAR_TUCK: f32 = 3.0;

/// How the header was last drawn. Cells: the header only reads the card.
#[derive(Default)]
pub(super) struct HeaderState {
    /// Whether it needed a second row.
    pub(super) wraps: std::cell::Cell<bool>,
    /// Where its buttons stood; it is drawn over the plot.
    pub(super) controls: std::cell::RefCell<Vec<Rect>>,
}

/// What the title block is drawn from.
struct Title<'a> {
    symbol: &'a str,
    source: DataSource,
    /// The room its rows have.
    width: f32,
    ink: Color32,
    /// The ink of its pills' words.
    notice_ink: Color32,
    /// Says that the chart is replaying.
    replaying: bool,
    /// The extended session to name.
    session: Option<ExtendedSession>,
    /// The bar's change, longest text first, and its colour.
    change: Option<(Vec<String>, Color32)>,
}

/// The words of the title row that fit it.
struct TitleText {
    name: String,
    /// The most the name may take; a longer one is cut short.
    name_room: f32,
    context: Option<String>,
    delay: Option<(DelayMark, Delay)>,
    change: Option<(String, Color32)>,
}

/// What the title says of a market that is late.
struct Delay {
    /// By how much; nothing for a series that has gone quiet.
    by: Option<std::time::Duration>,
    words: String,
    widths: DelayWidths,
}

impl ChartCard {
    /// How high the header stands: a second row only where the last one drawn needed it.
    pub fn header_height(&self) -> f32 {
        if self.header.wraps.get() {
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
        let mut controls = self.header.controls.borrow_mut();
        controls.clear();
        // The right end holds the cross and little else. A chart alone in its tab has none, except
        // a CoinMarketCap gauge, which nothing else would remove.
        let closable = self.closable || source == DataSource::CoinMarketCap;
        let paper_price = if self.paper.trading_enabled {
            candles
                .last()
                .map(|last| self.price_format().format(last.close))
        } else {
            None
        };
        let reserved = self.right_end_width(ui, closable, paper_price.as_deref());
        let title_block_width = (header_width - reserved).max(96.0);
        // What the title is painted on.
        let fill = CanvasStyle::resolve(&self.appearance.canvas).fill.head();
        let ink = theme::text_on(fill);
        let title = Title {
            symbol,
            source,
            width: title_block_width - 18.0,
            ink,
            notice_ink: theme::dimmed_on(ink, fill, 0.7),
            replaying: replaying && header_width >= 430.0,
            session: self
                .shown_extended_quote()
                .map(|extended| extended.session)
                .filter(|_| header_width >= 360.0),
            change: self.change_texts(symbol, source),
        };
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), self.header_height()),
            // Top-aligned: what shares the title line is placed on it, however tall the header is.
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                if !self.preview {
                    controls.push(self.drag_handle(ui, drag_id));
                }
                ui.vertical(|ui| {
                    ui.set_width(title.width);
                    ui.spacing_mut().item_spacing.y = -3.0;
                    let row = Vec2::new(title.width, TITLE_ROW);
                    let along = egui::Layout::left_to_right(egui::Align::Center);
                    let change_fits = ui
                        .allocate_ui_with_layout(row, along, |ui| {
                            let watchlists = (is_favorite, watchlists);
                            self.title_row(ui, &title, watchlists, action, &mut controls)
                        })
                        .inner;
                    self.second_row(ui, &title, candles, change_fits);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.right_end(ui, closable, paper_price.as_deref(), action, &mut controls);
                });
            },
        );
    }

    /// What the cross and the trade pills take of the header's right end, with the gaps around
    /// them.
    fn right_end_width(&self, ui: &egui::Ui, closable: bool, paper_price: Option<&str>) -> f32 {
        let corner_end = header_buttons::corner_reach(closable);
        let live_pills = self.live.pills_visible();
        108.0
            + paper_price.map_or(0.0, |price_text| {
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
            }
    }

    /// The bar's change as the header may write it, longest first, and its colour: price and
    /// percent where a price difference means something, and the percent alone where it does not
    /// or the room is too tight.
    fn change_texts(&self, symbol: &str, source: DataSource) -> Option<(Vec<String>, Color32)> {
        let change = self
            .last
            .bar_change
            .filter(|_| self.appearance.canvas.status_line.bar_change)?;
        let mut texts = Vec::new();
        if !source.is_prediction_market() && source != DataSource::CoinMarketCap {
            let pinned = self.appearance.price_format();
            texts.push(change.text(Some(PriceFormat {
                // The body sets the card's own copy; the header is drawn from the market it is
                // given.
                decimals: pinned.decimals.or(source.quoted_decimals(symbol)),
                in_units: source.quoted_in_units(symbol),
                ..pinned
            })));
        }
        texts.push(change.text(None));
        Some((texts, change.color))
    }

    /// The market's icon and name, and on their line whatever of the rest there is room for.
    /// Returns whether the bar's change is there too.
    fn title_row(
        &self,
        ui: &mut egui::Ui,
        title: &Title,
        (is_favorite, watchlists): (bool, &[WatchlistMembership]),
        action: &mut ChartCardAction,
        controls: &mut Vec<Rect>,
    ) -> bool {
        let (symbol, source) = (title.symbol, title.source);
        ui.set_min_height(TITLE_ROW);
        ui.spacing_mut().item_spacing.x = 6.0;
        let (icon_rect, icon_response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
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
        let text = self.title_text(ui, title);
        let name_response = ui
            .scope(|ui| {
                ui.set_max_width(text.name_room);
                ui.add(
                    egui::Label::new(egui::RichText::new(&text.name).size(13.0).color(title.ink))
                        .truncate()
                        .sense(Sense::click()),
                )
            })
            .inner;
        controls.push(name_response.rect);
        if name_response.settings_tip(source, self.preview).clicked() {
            action.settings_requested = source != DataSource::CoinMarketCap;
        }
        if let Some(context) = &text.context {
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
            let star = header_buttons::star(ui, is_favorite, title.ink, tip, watchlists, action);
            controls.push(star.rect);
            ui.add_space(-STAR_TUCK);
        }
        match &text.delay {
            Some((DelayMark::Badge, Delay { by: Some(by), .. })) => {
                crate::ui::kit::delay_badge(ui, *by);
            }
            Some((_, delay)) => {
                crate::ui::kit::title_pill(
                    ui,
                    crate::ui::icons::Icon::Clock,
                    crate::ui::kit::Tone::Warning.dot(),
                    &delay.words,
                    title.notice_ink,
                )
                .on_hover_text(match delay.by {
                    Some(_) => tr!("Data is delayed"),
                    None => tr!("No new data for longer than expected"),
                });
            }
            None => {}
        }
        if title.replaying {
            crate::ui::kit::title_pill(
                ui,
                crate::ui::icons::Icon::ClockArrow,
                theme::REPLAY,
                tr!("Replay"),
                title.notice_ink,
            )
            .on_hover_text(tr!("Historical replay"));
        }
        if let Some(session) = title.session {
            session_pill(ui, session, title.notice_ink);
        }
        if let Some((change, color)) = &text.change {
            ui.label(egui::RichText::new(change).size(12.0).color(*color));
        }
        text.change.is_some()
    }

    /// Fits the words of the title row into the room it has.
    fn title_text(&self, ui: &egui::Ui, title: &Title) -> TitleText {
        let (symbol, source) = (title.symbol, title.source);
        // The star keeps its place however narrow the card: the words make room.
        let star_width = if self.preview {
            0.0
        } else {
            ui.spacing().item_spacing.x + header_buttons::SIZE - 2.0 * STAR_TUCK
        };
        let title_max_width = (title.width
            - 26.0
            - star_width
            - if title.replaying { 72.0 } else { 0.0 }
            - if title.session.is_some() { 104.0 } else { 0.0 })
        .max(20.0);
        // What follows the name is dropped step by step (exchange, then
        // timeframe) before the name itself is cut short to make room.
        let name = self.header_name(symbol, source);
        let measure = |text: &str, size: f32| {
            ui.painter()
                .layout_no_wrap(
                    text.to_owned(),
                    egui::FontId::proportional(size),
                    theme::text_primary(),
                )
                .size()
                .x
        };
        let name_width = measure(&name, 13.0);
        let gap = ui.spacing().item_spacing.x;
        // The dot is a label of its own, so each part costs a gap.
        let dot_width = measure("·", 12.0) + gap;
        let mut contexts = self.header_contexts(source);
        // A context costs its dot too.
        let context_widths: Vec<f32> = contexts
            .iter()
            .map(|context| gap + dot_width + measure(context, 12.0))
            .collect();
        let delay = self.delay(ui, symbol, source);
        let fit = fit_title(
            title_max_width - name_width,
            &context_widths,
            delay.as_ref().map(|delay| delay.widths),
        );
        let context = fit.context.map(|index| contexts.swap_remove(index));
        let delay = fit.delay.zip(delay);
        let delay_width = match &delay {
            Some((DelayMark::Words, delay)) => delay.widths.words,
            Some((DelayMark::Badge, delay)) => delay.widths.badge,
            None => 0.0,
        };
        // The bar's change follows the title where the row holds all of it, and else wraps under
        // it, as TradingView's legend does.
        let before_change =
            name_width + fit.context.map_or(0.0, |index| context_widths[index]) + delay_width;
        let change = title
            .change
            .as_ref()
            .and_then(|(texts, color)| Some((texts.first()?.clone(), *color)))
            .filter(|(text, _)| before_change + gap + measure(text, 12.0) <= title_max_width);
        // With nothing but the badge after it, the name leaves it its room.
        let name_room = if context.is_some() || fit.delay == Some(DelayMark::Words) {
            name_width + 4.0
        } else {
            (title_max_width - delay_width).max(20.0)
        };
        TitleText {
            name,
            name_room,
            context,
            delay,
            change,
        }
    }

    /// A late price, or one of the user's series gone quiet, which has no letter of its own and
    /// is always said in words.
    fn delay(&self, ui: &egui::Ui, symbol: &str, source: DataSource) -> Option<Delay> {
        let by = self.shown_delay(symbol, source);
        if by.is_none() && !self.shown_stale() {
            return None;
        }
        let words = by.map_or_else(|| tr!("Stale").to_owned(), crate::model::labels::data_delay);
        let gap = ui.spacing().item_spacing.x;
        let word_width = gap + crate::ui::kit::title_pill_size(ui, &words).x;
        let badge = by.map_or(word_width, |_| gap + crate::ui::kit::delay_badge_size(ui).x);
        Some(Delay {
            by,
            words,
            widths: DelayWidths {
                words: word_width,
                badge,
            },
        })
    }

    /// A second row only for what the first has no room for: the change, or the value of an index
    /// series, written on its 0–100 scale. A gauge card writes its reading itself.
    fn second_row(&self, ui: &mut egui::Ui, title: &Title, candles: &[Kline], change_shown: bool) {
        let index = candles
            .last()
            .filter(|_| {
                title.source == DataSource::CoinMarketCap
                    && !body::draws_gauge(title.symbol, title.source)
            })
            .map(|last| format!("{:.0} / 100", last.close));
        let wrapped = title
            .change
            .as_ref()
            .filter(|_| !change_shown)
            .and_then(|(texts, color)| {
                let fits = |text: &&String| {
                    ui.painter()
                        .layout_no_wrap((*text).clone(), egui::FontId::proportional(11.0), *color)
                        .size()
                        .x
                        <= title.width
                };
                texts.iter().find(fits).map(|text| (text, *color))
            });
        self.header.wraps.set(index.is_some() || wrapped.is_some());
        if !self.header.wraps.get() {
            return;
        }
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

    /// The header's right end, from the corner inwards: the cross, then the trade pills.
    fn right_end(
        &self,
        ui: &mut egui::Ui,
        closable: bool,
        paper_price: Option<&str>,
        action: &mut ChartCardAction,
        controls: &mut Vec<Rect>,
    ) {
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
        if let Some(price_text) = paper_price
            && let Some(side) = pills_on_title_line(
                ui,
                chart_trading::quick_trade_width(ui, price_text),
                controls,
                |ui| chart_trading::quick_trade_buttons(ui, price_text),
            )
        {
            action.quick_trade = Some(side);
        }
        if let Some(entry) = self.live.order_entry
            // Live pills: the broker's own bid and ask, never the chart's last price.
            && let Some(side) = pills_on_title_line(
                ui,
                crate::ui::broker::chart_trading::quick_trade_width(
                    ui,
                    self.live.bid.as_deref(),
                    self.live.ask.as_deref(),
                ),
                controls,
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
        self.header.controls.borrow().clone()
    }

    /// Whether the pointer is on a button over the plot, other than the legend's and the overlay
    /// card's, which answer for themselves.
    pub(super) fn control_has_pointer(&self, ctx: &egui::Context) -> bool {
        ctx.pointer_latest_pos().is_some_and(|at| {
            let header = self.header.controls.borrow();
            header
                .iter()
                .chain(&self.last.plot_controls)
                .any(|rect| rect.contains(at))
        })
    }

    /// How far from the header's right edge the trade pills must end: the price axis the header is
    /// drawn over, and a gap. Zero before a plot has been drawn, which leaves the pills at the corner.
    fn axis_clearance(&self) -> f32 {
        if self.last.axis_width > 0.0 {
            self.last.axis_width + AXIS_GAP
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
    /// The `15 min delayed` pill.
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

/// "Pre-market", "Post-market" or "Overnight" beside a stock's name while its session is shut.
fn session_pill(ui: &mut egui::Ui, session: ExtendedSession, ink: egui::Color32) {
    crate::ui::kit::title_pill(
        ui,
        crate::ui::icons::Icon::of_session(session),
        theme::extended_session(session),
        crate::model::labels::extended_session(session),
        ink,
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
    fn ink_of(card: &ChartCard, symbol: &str, source: DataSource, words: &str) -> Color32 {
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
                symbol,
                source,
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
    fn the_header_can_be_read_on_whatever_the_chart_is_painted() {
        // An option is published late, so its header says so in a pill.
        let late = "AAPL270115C00200000";
        for background in [[255, 255, 255, 255], [0, 0, 0, 255], [128, 128, 128, 255]] {
            let mut card = ChartCard::default();
            card.appearance_mut().canvas.background.solid = Some(background);
            let rgba = |color: Color32| {
                let [r, g, b, a] = color.to_srgba_unmultiplied();
                Rgba::new(r, g, b, a)
            };
            let [r, g, b, a] = background;
            let fill = Rgba::new(r, g, b, a);
            for (symbol, source, words) in [
                ("BTCUSDT", DataSource::Binance, "BTCUSDT"),
                (late, DataSource::Yahoo, "15 min delayed"),
            ] {
                let ink = ink_of(&card, symbol, source, words);
                let contrast = contrast_ratio(rgba(ink), fill);
                assert!(contrast >= 3.0, "{ink:?} on {background:?}: {contrast}");
            }
        }
    }
}
