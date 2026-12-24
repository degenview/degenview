//! The picture at the head of each Settings page: a card and a few marks in the section's colour
//! that say what the page is about, with no disc behind them (the flat style, `flat` on
//! `Art`). It is the same recipe as the Pine Studio's empty tabs (`drawer_intro`), one small scene per page. Painter code only, so it follows the theme.
//!
//! The Swift app has a plain icon badge here; these pictures are an addition, not a port.

use crate::ui::icons::Icon;
use crate::ui::settings::window::SettingsSection;
use crate::ui::{kit, theme};
use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

pub use crate::ui::kit::art::SIZE;
use crate::ui::kit::art::{Art, CARD, ghost};

/// Draws `section`'s picture in `rect` (a [`SIZE`] box).
pub fn paint(ui: &Ui, rect: Rect, section: SettingsSection) {
    let art = Art {
        ui,
        painter: ui.painter(),
        tint: section.tint(),
        centre: rect.center(),
        flat: true,
    };
    match section {
        SettingsSection::Appearance => art.appearance(),
        SettingsSection::Graphics => art.graphics(),
        SettingsSection::PineStudio => art.pine_studio(),
        SettingsSection::Alpaca => art.alpaca(),
        SettingsSection::Oanda => art.oanda(),
        SettingsSection::Tiingo => art.tiingo(),
        SettingsSection::TwelveData => art.twelvedata(),
        SettingsSection::Bitpanda => art.bitpanda(),
        SettingsSection::Ibkr => art.ibkr(),
        SettingsSection::MetaTrader => art.metatrader(),
        SettingsSection::Brokers => art.brokers(),
        SettingsSection::CoinMarketCap => art.coinmarketcap(),
        SettingsSection::SecEdgar => art.sec_edgar(),
        SettingsSection::DataSources => art.data_sources(),
        SettingsSection::Ai => art.ai(),
        SettingsSection::Notifications => art.notifications(),
        SettingsSection::Webhooks => art.webhooks(),
        SettingsSection::Snapshots => art.snapshots(),
        SettingsSection::Mcp => art.mcp(),
        SettingsSection::Sync => art.sync(),
        SettingsSection::Network => art.network(),
        SettingsSection::Storage => art.storage(),
        SettingsSection::About => art.about(),
    }
}

impl Art<'_> {
    /// Frame-time bars under a budget line, with a gauge chip over the corner.
    fn graphics(&self) {
        let card = self.scene();
        let base = card.bottom() - 9.0;
        let budget = card.top() + 12.0;
        self.painter.extend(Shape::dashed_line(
            &[
                pos2(card.left() + 7.0, budget),
                pos2(card.right() - 7.0, budget),
            ],
            Stroke::new(1.0, self.tint.gamma_multiply(0.7)),
            3.0,
            2.5,
        ));
        // Frame times in px above the baseline; the one over budget is the tinted spike.
        let frames = [14.0, 17.0, 13.0, 30.0, 15.0, 18.0, 14.0];
        for (index, height) in frames.into_iter().enumerate() {
            let x = card.left() + 11.0 + index as f32 * 8.0;
            let color = if index == 3 { self.tint } else { ghost() };
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.0, base - height), pos2(x + 2.0, base)),
                1.0,
                color,
            );
        }
        let chip = Rect::from_center_size(card.right_bottom() + vec2(-3.0, -1.0), vec2(24.0, 15.0));
        self.chip(chip);
        self.glyph(Icon::GraphicsCard, chip.center(), 9.0, Color32::WHITE);
    }

    /// Light and dark halves of one card, a chart across both, and a row of colour choices.
    fn appearance(&self) {
        let centre = self.centre - vec2(0.0, 5.0);
        self.disc(centre);
        let card = Rect::from_center_size(centre, CARD);
        self.card_at(card, theme::chrome());
        let inner = card.shrink(1.5);
        let light = Color32::from_rgb(244, 244, 247);
        let dark = Color32::from_rgb(38, 38, 44);
        let (left, right) = (
            Rect::from_min_max(inner.min, pos2(inner.center().x, inner.max.y)),
            Rect::from_min_max(pos2(inner.center().x, inner.min.y), inner.max),
        );
        self.painter.rect_filled(
            left,
            CornerRadius {
                nw: 8,
                sw: 8,
                ne: 0,
                se: 0,
            },
            light,
        );
        self.painter.rect_filled(
            right,
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: 8,
                se: 8,
            },
            dark,
        );
        // Candles that run across the join, each in the half it sits on.
        for (index, (top, bottom, up)) in [
            (8.0, 17.0, false),
            (13.0, 25.0, false),
            (9.0, 20.0, true),
            (4.0, 15.0, true),
            (11.0, 17.0, false),
            (6.0, 14.0, true),
        ]
        .into_iter()
        .enumerate()
        {
            let x = inner.left() + 8.0 + index as f32 * 8.6;
            let y = inner.top() + 12.0;
            let color = if up { kit::GREEN } else { kit::RED };
            self.painter
                .vline(x, y + top - 3.0..=y + bottom + 3.0, Stroke::new(1.1, color));
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.3, y + top), pos2(x + 2.3, y + bottom)),
                1.2,
                color,
            );
        }
        self.painter.vline(
            inner.center().x,
            inner.y_range(),
            Stroke::new(1.0, Color32::from_gray(128).gamma_multiply(0.5)),
        );
        // The choices below, one of them taken.
        let y = card.bottom() + 9.0;
        let colors = [self.tint, kit::ORANGE, kit::GREEN, theme::accent()];
        for (index, color) in colors.into_iter().enumerate() {
            let x = centre.x - 16.5 + index as f32 * 11.0;
            self.painter.circle_filled(pos2(x, y), 3.4, color);
            if index == 0 {
                self.painter.circle_stroke(
                    pos2(x, y),
                    5.4,
                    Stroke::new(1.3, theme::text_secondary()),
                );
            }
        }
    }

    /// Source lines in colour with a gutter and a caret, and the angle brackets on a chip.
    fn pine_studio(&self) {
        let card = self.scene();
        let gutter = card.left() + 15.0;
        self.painter.vline(
            gutter,
            card.top() + 6.0..=card.bottom() - 6.0,
            Stroke::new(1.0, theme::ink(18)),
        );
        let rows: [(f32, [(f32, Color32); 2]); 4] = [
            (
                0.0,
                [
                    (10.0, theme::syntax::keyword()),
                    (14.0, theme::syntax::function()),
                ],
            ),
            (
                1.0,
                [
                    (8.0, theme::syntax::variable()),
                    (15.0, theme::syntax::number()),
                ],
            ),
            (
                1.0,
                [
                    (12.0, theme::syntax::function()),
                    (9.0, theme::syntax::string()),
                ],
            ),
            (0.0, [(7.0, theme::syntax::keyword()), (10.0, ghost())]),
        ];
        for (index, (indent, parts)) in rows.into_iter().enumerate() {
            let y = card.top() + 11.0 + index as f32 * 10.0;
            self.line(pos2(card.left() + 7.0, y), 4.0, ghost().gamma_multiply(0.7));
            let mut x = gutter + 5.0 + indent * 6.0;
            for (length, color) in parts {
                self.line(pos2(x, y), length, color.gamma_multiply(0.9));
                x += length + 3.0;
            }
            if index == 3 {
                self.painter.vline(
                    x,
                    y - 4.0..=y + 4.0,
                    Stroke::new(1.5, theme::text_primary()),
                );
            }
        }
        let chip = Rect::from_center_size(card.right_bottom() + vec2(-3.0, -1.0), vec2(24.0, 15.0));
        self.chip(chip);
        self.glyph(Icon::AngleBrackets, chip.center(), 9.0, Color32::WHITE);
    }

    /// A run of candles with a price ladder, and a ticker chip hanging off the corner.
    fn alpaca(&self) {
        let card = self.scene();
        let base = card.bottom() - 8.0;
        // Each candle's body as heights above the baseline, rising to the right.
        let candles = [
            (7.0, 14.0, true),
            (9.0, 15.0, false),
            (11.0, 21.0, true),
            (17.0, 27.0, true),
            (23.0, 33.0, true),
        ];
        for (index, (low, high, up)) in candles.into_iter().enumerate() {
            let x = card.left() + 10.0 + index as f32 * 8.6;
            let color = if up { kit::GREEN } else { kit::RED };
            self.painter.vline(
                x,
                base - high - 3.0..=base - low + 3.0,
                Stroke::new(1.1, color),
            );
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.4, base - high), pos2(x + 2.4, base - low)),
                1.2,
                color,
            );
        }
        // The price ladder.
        for index in 0..3 {
            let y = card.top() + 12.0 + index as f32 * 14.0;
            self.painter.hline(
                card.right() - 9.0..=card.right() - 5.0,
                y,
                Stroke::new(1.4, ghost()),
            );
        }
        let chip = Rect::from_min_size(card.left_top() + vec2(-7.0, -5.0), vec2(30.0, 12.0));
        self.chip(chip);
        self.painter
            .circle_filled(chip.left_center() + vec2(6.0, 0.0), 2.3, Color32::WHITE);
        self.painter.hline(
            chip.left() + 11.0..=chip.right() - 6.0,
            chip.center().y,
            Stroke::new(2.0, Color32::WHITE.gamma_multiply(0.85)),
        );
    }

    /// Candles rising beside a plug: the prices come through a program on this computer.
    fn ibkr(&self) {
        let card = self.scene();
        let base = card.bottom() - 8.0;
        let candles = [
            (6.0, 12.0, true),
            (8.0, 16.0, true),
            (6.0, 14.0, false),
            (12.0, 22.0, true),
            (16.0, 26.0, true),
        ];
        for (index, (low, high, up)) in candles.into_iter().enumerate() {
            let x = card.left() + 10.0 + index as f32 * 8.6;
            let color = if up { kit::GREEN } else { kit::RED };
            self.painter.vline(
                x,
                base - high - 3.0..=base - low + 3.0,
                Stroke::new(1.1, color),
            );
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.4, base - high), pos2(x + 2.4, base - low)),
                1.2,
                color,
            );
        }
        let plug =
            Rect::from_min_size(pos2(card.right() - 17.0, card.top() + 9.0), vec2(10.0, 8.0));
        self.painter.rect_filled(plug, 2.0, self.tint);
        for dx in [2.5, 7.5] {
            self.painter.vline(
                plug.left() + dx,
                plug.top() - 4.0..=plug.top(),
                Stroke::new(1.4, self.tint),
            );
        }
        self.painter.vline(
            plug.center().x,
            plug.bottom()..=plug.bottom() + 6.0,
            Stroke::new(1.4, self.tint),
        );
    }

    /// Half-hour candles over the layers of a disk, the history kept on this computer, and a chip
    /// with the currency swap.
    fn tiingo(&self) {
        let card = self.scene();
        for index in 0..2 {
            let layer = Rect::from_min_size(
                pos2(
                    card.left() + 10.0,
                    card.bottom() - 16.0 + index as f32 * 6.5,
                ),
                vec2(card.width() - 20.0, 4.5),
            );
            self.painter
                .rect_filled(layer, 2.25, self.tint.gamma_multiply([0.9, 0.55][index]));
        }
        let base = card.bottom() - 21.0;
        let candles = [
            (2.0, 8.0, true),
            (5.0, 10.0, false),
            (4.0, 13.0, true),
            (9.0, 18.0, true),
            (8.0, 14.0, false),
            (12.0, 22.0, true),
        ];
        for (index, (low, high, up)) in candles.into_iter().enumerate() {
            let x = card.left() + 12.0 + index as f32 * 7.4;
            let color = if up { kit::GREEN } else { kit::RED };
            self.painter.vline(
                x,
                base - high - 2.5..=base - low + 2.5,
                Stroke::new(1.0, color),
            );
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.0, base - high), pos2(x + 2.0, base - low)),
                1.0,
                color,
            );
        }
        let chip = Rect::from_min_size(card.left_top() + vec2(-7.0, -5.0), vec2(30.0, 12.0));
        self.chip(chip);
        self.glyph(Icon::Exchange, chip.center(), 9.0, Color32::WHITE);
    }

    /// A terminal's window, with candles in it.
    fn metatrader(&self) {
        let card = self.scene();
        let title = card.top() + 9.0;
        for index in 0..3 {
            let x = card.left() + 7.0 + index as f32 * 5.0;
            self.painter
                .circle_filled(pos2(x, title - 2.0), 1.4, ghost());
        }
        self.painter.hline(
            card.left() + 3.0..=card.right() - 3.0,
            title + 3.0,
            Stroke::new(1.0, ghost()),
        );
        let base = card.bottom() - 7.0;
        let candles = [
            (5.0, 12.0),
            (8.0, 19.0),
            (13.0, 17.0),
            (11.0, 25.0),
            (20.0, 29.0),
        ];
        for (index, (low, high)) in candles.into_iter().enumerate() {
            let x = card.left() + 12.0 + index as f32 * 10.0;
            self.painter.vline(
                x,
                base - high - 3.0..=base - low + 2.0,
                Stroke::new(1.1, self.tint),
            );
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.6, base - high), pos2(x + 2.6, base - low)),
                1.2,
                self.tint,
            );
        }
    }

    /// Two order lines across a chart, a buy under the price and a sell above it, and a chip with
    /// the swap arrows.
    fn brokers(&self) {
        let card = self.scene();
        let sell = card.top() + 14.0;
        let buy = card.top() + 31.0;
        for (y, color) in [(sell, kit::RED), (buy, kit::GREEN)] {
            self.painter.hline(
                card.left() + 9.0..=card.right() - 22.0,
                y,
                Stroke::new(1.3, color),
            );
            let pill = Rect::from_center_size(pos2(card.right() - 14.0, y), vec2(14.0, 7.0));
            self.painter.rect_filled(pill, 3.0, color);
        }
        // The price between them.
        let mid = (sell + buy) / 2.0;
        self.painter.hline(
            card.left() + 9.0..=card.right() - 22.0,
            mid,
            Stroke::new(1.6, ghost()),
        );
        let chip = Rect::from_min_size(card.left_top() + vec2(-7.0, -5.0), vec2(30.0, 12.0));
        self.chip(chip);
        self.glyph(Icon::ArrowLeftRight, chip.center(), 9.0, Color32::WHITE);
    }

    /// A gauge from red to green with its needle, and a coin.
    fn coinmarketcap(&self) {
        let card = self.scene();
        let pivot = pos2(card.center().x, card.bottom() - 14.0);
        let pi = std::f32::consts::PI;
        for (index, color) in [kit::RED, kit::ORANGE, theme::YELLOW, kit::GREEN]
            .into_iter()
            .enumerate()
        {
            let from = pi + pi * index as f32 / 4.0 + 0.04;
            let to = pi + pi * (index + 1) as f32 / 4.0 - 0.04;
            self.arc(
                pivot,
                20.0,
                from,
                to,
                Stroke::new(5.0, color.gamma_multiply(0.9)),
            );
        }
        let angle = pi + pi * 0.72;
        let tip = pivot + vec2(angle.cos(), angle.sin()) * 15.0;
        self.painter
            .line_segment([pivot, tip], Stroke::new(2.0, theme::text_primary()));
        self.painter
            .circle_filled(pivot, 3.4, theme::text_primary());
        self.painter.circle_filled(pivot, 1.3, theme::chrome());
        // A coin on the corner.
        let coin = card.right_top() + vec2(-2.0, 2.0);
        self.painter.circle_filled(coin, 8.5, self.tint);
        self.painter.circle_stroke(
            coin,
            5.6,
            Stroke::new(1.2, Color32::WHITE.gamma_multiply(0.7)),
        );
        self.painter.vline(
            coin.x,
            coin.y - 2.8..=coin.y + 2.8,
            Stroke::new(1.5, Color32::WHITE),
        );
    }

    /// Candles over a rising line and a chip with the mark: one key for shares, pairs and coins.
    fn twelvedata(&self) {
        let card = self.scene();
        let base = card.bottom() - 10.0;
        let candles = [
            (4.0, 12.0, true),
            (7.0, 14.0, true),
            (6.0, 16.0, false),
            (10.0, 20.0, true),
            (12.0, 24.0, true),
            (11.0, 18.0, false),
        ];
        for (index, (low, high, up)) in candles.into_iter().enumerate() {
            let x = card.left() + 12.0 + index as f32 * 8.0;
            let color = if up { kit::GREEN } else { kit::RED };
            self.painter.vline(
                x,
                base - high - 2.5..=base - low + 2.5,
                Stroke::new(1.0, color),
            );
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.0, base - high), pos2(x + 2.0, base - low)),
                1.0,
                color,
            );
        }
        let chip = Rect::from_center_size(card.right_bottom() + vec2(-3.0, -1.0), vec2(24.0, 15.0));
        self.chip(chip);
        self.glyph(Icon::TwelveDataMark, chip.center(), 9.0, Color32::WHITE);
    }

    /// Rising candles and a chip with the market's mark.
    fn bitpanda(&self) {
        let card = self.scene();
        let base = card.bottom() - 10.0;
        let candles = [
            (2.0, 9.0, true),
            (6.0, 12.0, false),
            (5.0, 15.0, true),
            (11.0, 21.0, true),
            (10.0, 17.0, false),
            (14.0, 27.0, true),
        ];
        for (index, (low, high, up)) in candles.into_iter().enumerate() {
            let x = card.left() + 12.0 + index as f32 * 8.0;
            let color = if up { kit::GREEN } else { kit::RED };
            self.painter.vline(
                x,
                base - high - 2.5..=base - low + 2.5,
                Stroke::new(1.0, color),
            );
            self.painter.rect_filled(
                Rect::from_min_max(pos2(x - 2.0, base - high), pos2(x + 2.0, base - low)),
                1.0,
                color,
            );
        }
        let chip = Rect::from_center_size(card.right_bottom() + vec2(-3.0, -1.0), vec2(24.0, 15.0));
        self.chip(chip);
        self.glyph(Icon::BitpandaMark, chip.center(), 9.0, Color32::WHITE);
    }

    /// A ring with a gap at the top and a dot in the gap, like the Oanda mark.
    fn oanda(&self) {
        let card = self.scene();
        let centre = pos2(card.center().x, card.bottom() - 16.0);
        let pi = std::f32::consts::PI;
        let gap = 0.9;
        self.arc(
            centre,
            15.0,
            -pi / 2.0 + gap / 2.0,
            -pi / 2.0 + 2.0 * pi - gap / 2.0,
            Stroke::new(5.0, self.tint),
        );
        let dot = centre + vec2(0.0, -15.0);
        self.painter.circle_filled(dot, 3.2, self.tint);
    }

    /// A chat: what was asked, on the right, and Doji's answer on the left under its mark, with
    /// sparkles.
    fn ai(&self) {
        let card = self.scene();
        let ask = Rect::from_min_size(
            pos2(card.right() - 7.0 - 36.0, card.top() + 7.0),
            vec2(36.0, 12.0),
        );
        self.painter.rect_filled(
            ask,
            CornerRadius {
                nw: 6,
                ne: 6,
                sw: 6,
                se: 2,
            },
            theme::well_fill(),
        );
        self.line(ask.left_center() + vec2(6.0, 0.0), 22.0, ghost());
        let mark = Rect::from_min_size(card.left_top() + vec2(6.0, 25.0), Vec2::splat(15.0));
        crate::ui::icons::paint(self.painter, mark, Icon::Doji, self.tint);
        let reply = Rect::from_min_max(
            pos2(mark.right() + 3.0, card.top() + 24.0),
            pos2(card.right() - 7.0, card.top() + 44.0),
        );
        self.painter.rect_filled(
            reply,
            CornerRadius {
                nw: 6,
                ne: 6,
                sw: 2,
                se: 6,
            },
            self.tint.gamma_multiply(0.22),
        );
        self.line(
            reply.left_top() + vec2(6.0, 6.5),
            reply.width() - 12.0,
            self.tint.gamma_multiply(0.85),
        );
        self.line(
            reply.left_top() + vec2(6.0, 13.0),
            (reply.width() - 12.0) * 0.6,
            self.tint.gamma_multiply(0.55),
        );
        self.star(card.right_top() + vec2(0.0, 0.0), 8.5, self.tint);
        self.star(
            card.left_bottom() + vec2(-3.0, -2.0),
            4.8,
            self.tint.gamma_multiply(0.8),
        );
    }

    /// A banner with its badge, and the sound it makes.
    fn notifications(&self) {
        let card = self.scene();
        for index in 0..3 {
            self.line(
                card.left_top() + vec2(8.0, 40.0 + index as f32 * 4.0 - 2.0),
                [40.0, 28.0, 34.0][index],
                theme::ink(12),
            );
        }
        let banner = Rect::from_min_size(
            card.left_top() + vec2(5.0, 9.0),
            vec2(card.width() - 10.0, 22.0),
        );
        self.card_at(banner, theme::chrome());
        self.painter
            .rect_filled(banner.shrink(1.0), 8.0, theme::ink(5));
        self.painter
            .circle_filled(banner.left_center() + vec2(9.0, 0.0), 5.0, self.tint);
        self.glyph(
            Icon::Bell,
            banner.left_center() + vec2(9.0, 0.0),
            6.4,
            Color32::WHITE,
        );
        self.line(
            banner.left_center() + vec2(18.0, -3.5),
            19.0,
            theme::text_secondary().gamma_multiply(0.8),
        );
        self.line(banner.left_center() + vec2(18.0, 3.5), 12.0, ghost());
        let badge = banner.right_top() + vec2(-1.0, 1.0);
        self.painter.circle_filled(badge, 5.6, kit::GREEN);
        self.painter
            .circle_stroke(badge, 5.6, Stroke::new(1.5, theme::chrome()));
        self.painter.circle_filled(badge, 1.6, Color32::WHITE);
        // The sound.
        let origin = card.left_center() + vec2(-5.0, 4.0);
        let pi = std::f32::consts::PI;
        for (radius, alpha) in [(6.0, 0.95), (11.0, 0.55)] {
            self.arc(
                origin,
                radius,
                pi - 0.75,
                pi + 0.75,
                Stroke::new(2.0, self.tint.gamma_multiply(alpha)),
            );
        }
    }

    /// A message leaving a source for an endpoint, as a payload on a dashed path.
    fn webhooks(&self) {
        let card = self.scene();
        let y = card.center().y;
        let source = pos2(card.left() + 13.0, y);
        let endpoint = Rect::from_center_size(pos2(card.right() - 14.0, y), vec2(16.0, 20.0));
        self.painter.circle_filled(source, 6.5, self.tint);
        self.painter.circle_filled(source, 2.4, Color32::WHITE);
        self.painter.rect_filled(endpoint, 4.0, theme::well_fill());
        self.painter.rect_stroke(
            endpoint,
            4.0,
            Stroke::new(1.3, theme::text_secondary()),
            StrokeKind::Inside,
        );
        for offset in [-5.0, 0.0, 5.0] {
            self.painter.hline(
                endpoint.left() + 4.0..=endpoint.right() - 4.0,
                endpoint.center().y + offset,
                Stroke::new(1.3, ghost()),
            );
        }
        let from = source + vec2(9.0, 0.0);
        let to = pos2(endpoint.left() - 5.0, y);
        self.painter.extend(Shape::dashed_line(
            &[from, to],
            Stroke::new(1.6, self.tint.gamma_multiply(0.85)),
            3.0,
            2.5,
        ));
        self.arrow_head(to + vec2(1.5, 0.0), vec2(1.0, 0.0), 6.0, self.tint);
        let payload =
            Rect::from_center_size(pos2((from.x + to.x) / 2.0, y - 11.0), vec2(20.0, 12.0));
        self.chip(payload);
        self.glyph(Icon::AngleBrackets, payload.center(), 8.0, Color32::WHITE);
    }

    /// A card in a viewfinder with its copy behind it, and the shutter.
    fn snapshots(&self) {
        let centre = self.centre - vec2(3.0, 1.0);
        self.disc(centre);
        let card = Rect::from_center_size(centre, CARD - vec2(6.0, 4.0));
        self.card_at(card.translate(vec2(7.0, 5.0)), theme::well_fill());
        self.card_at(card, theme::chrome());
        let points = [0.62, 0.5, 0.58, 0.38, 0.46, 0.22, 0.3];
        let area = card.shrink2(vec2(11.0, 10.0));
        let curve: Vec<Pos2> = points
            .iter()
            .enumerate()
            .map(|(index, level)| {
                pos2(
                    area.left() + area.width() * index as f32 / (points.len() - 1) as f32,
                    area.top() + area.height() * level,
                )
            })
            .collect();
        let mut fill = curve.clone();
        fill.push(pos2(area.right(), area.bottom()));
        fill.push(pos2(area.left(), area.bottom()));
        self.painter.add(Shape::convex_polygon(
            fill,
            self.tint.gamma_multiply(0.16),
            Stroke::NONE,
        ));
        self.painter
            .add(Shape::line(curve, Stroke::new(2.0, self.tint)));
        // The viewfinder.
        let frame = card.shrink(5.0);
        let reach = 6.0;
        let stroke = Stroke::new(1.8, theme::text_secondary());
        for (corner, dx, dy) in [
            (frame.left_top(), 1.0, 1.0),
            (frame.right_top(), -1.0, 1.0),
            (frame.left_bottom(), 1.0, -1.0),
            (frame.right_bottom(), -1.0, -1.0),
        ] {
            self.painter
                .line_segment([corner, corner + vec2(reach * dx, 0.0)], stroke);
            self.painter
                .line_segment([corner, corner + vec2(0.0, reach * dy)], stroke);
        }
        let shutter = card.right_bottom() + vec2(8.0, 4.0);
        self.painter.circle_filled(shutter, 8.0, self.tint);
        self.painter
            .circle_stroke(shutter, 5.2, Stroke::new(1.4, Color32::WHITE));
        self.painter.circle_filled(shutter, 2.4, Color32::WHITE);
    }

    /// A hub holding the server, with the tools it reaches.
    fn mcp(&self) {
        let card = self.scene();
        let hub = card.center() - vec2(0.0, 2.0);
        let nodes = [
            (-150.0_f32, Icon::GaugeHigh),
            (-30.0, Icon::AngleBrackets),
            (90.0, Icon::BellBadge),
        ];
        for (degrees, icon) in nodes {
            let angle = degrees.to_radians();
            let at = hub + vec2(angle.cos(), angle.sin()) * 19.5;
            self.painter
                .line_segment([hub, at], Stroke::new(1.8, self.tint.gamma_multiply(0.7)));
            self.painter.circle_filled(at, 6.6, theme::chrome());
            self.painter
                .circle_stroke(at, 6.6, Stroke::new(1.4, theme::text_secondary()));
            self.glyph(icon, at, 8.0, theme::text_primary());
        }
        self.painter.circle_filled(hub, 8.5, self.tint);
        self.glyph(Icon::LockFill, hub, 9.0, Color32::WHITE);
    }

    /// Two ends of a sync around a cloud, and the arrows that go between them.
    fn sync(&self) {
        let card = self.scene();
        let middle = card.center();
        let cloud = self.tint;
        for (dx, dy, radius) in [(-7.5, 2.0, 5.6), (-0.5, -2.5, 7.4), (7.0, 1.5, 6.0)] {
            self.painter
                .circle_filled(middle + vec2(dx, dy), radius, cloud);
        }
        self.painter.rect_filled(
            Rect::from_min_max(middle + vec2(-7.5, 1.0), middle + vec2(7.0, 7.5)),
            CornerRadius::same(3),
            cloud,
        );
        let pi = std::f32::consts::PI;
        let stroke = Stroke::new(2.0, theme::text_secondary());
        for turn in [0.0, pi] {
            let from = turn + pi * 1.12;
            let to = turn + pi * 1.8;
            let points = self.arc(middle, 20.5, from, to, stroke);
            if let [.., before, last] = points.as_slice() {
                self.arrow_head(*last, *last - *before, 7.0, theme::text_secondary());
            }
        }
    }

    /// This Mac sending to the internet on a dashed path, with the proxy riding it.
    fn network(&self) {
        let card = self.scene();
        let y = card.center().y;
        let source = pos2(card.left() + 13.0, y);
        let globe = pos2(card.right() - 15.0, y);
        self.painter.circle_filled(source, 6.5, self.tint);
        self.painter.circle_filled(source, 2.4, Color32::WHITE);
        let from = source + vec2(9.0, 0.0);
        let to = pos2(globe.x - 12.0, y);
        self.painter.extend(Shape::dashed_line(
            &[from, to],
            Stroke::new(1.6, self.tint.gamma_multiply(0.85)),
            3.0,
            2.5,
        ));
        self.arrow_head(to + vec2(1.5, 0.0), vec2(1.0, 0.0), 6.0, self.tint);
        self.glyph(Icon::Globe, globe, 18.0, theme::text_secondary());
        let proxy = Rect::from_center_size(pos2((from.x + to.x) / 2.0, y - 11.0), vec2(20.0, 12.0));
        self.chip(proxy);
        self.glyph(Icon::Shield, proxy.center(), 8.0, Color32::WHITE);
    }

    /// Stacked drives, and how full they are.
    /// A table of rows, and the line they chart as.
    fn data_sources(&self) {
        let card = self.scene();
        for index in 0..4 {
            let y = card.top() + 9.0 + index as f32 * 8.5;
            for (x, width) in [(9.0, 13.0), (26.0, 9.0)] {
                let cell = Rect::from_min_size(pos2(card.left() + x, y), vec2(width, 4.0));
                self.painter.rect_filled(cell, 2.0, ghost());
            }
        }
        let left = card.left() + 40.0;
        let span = card.right() - 8.0 - left;
        let heights = [28.0, 22.0, 25.0, 14.0, 17.0, 8.0];
        let points: Vec<Pos2> = heights
            .into_iter()
            .enumerate()
            .map(|(index, height)| {
                pos2(left + span * index as f32 / 5.0, card.top() + height + 5.0)
            })
            .collect();
        self.painter
            .add(Shape::line(points.clone(), Stroke::new(1.8, self.tint)));
        if let Some(last) = points.last() {
            self.painter.circle_filled(*last, 2.6, self.tint);
        }
    }

    fn storage(&self) {
        let card = self.scene();
        for index in 0..3 {
            let drive = Rect::from_min_size(
                card.left_top() + vec2(10.0, 7.0 + index as f32 * 11.0),
                vec2(card.width() - 20.0, 8.0),
            );
            self.painter.rect_filled(
                drive,
                4.0,
                self.tint.gamma_multiply([0.95, 0.7, 0.45][index]),
            );
            self.painter.circle_filled(
                drive.right_center() - vec2(5.0, 0.0),
                1.5,
                Color32::WHITE.gamma_multiply(0.9),
            );
            self.painter.hline(
                drive.left() + 5.0..=drive.left() + 17.0,
                drive.center().y,
                Stroke::new(1.6, Color32::WHITE.gamma_multiply(0.55)),
            );
        }
        let track = Rect::from_min_size(
            pos2(card.left() + 10.0, card.bottom() - 11.0),
            vec2(card.width() - 20.0, 4.5),
        );
        self.painter.rect_filled(track, 2.25, theme::well_fill());
        let used = Rect::from_min_size(track.min, vec2(track.width() * 0.62, track.height()));
        self.painter.rect_filled(used, 2.25, kit::GREEN);
        self.painter.rect_filled(
            Rect::from_min_max(pos2(used.right() - 8.0, used.top()), used.max),
            2.25,
            kit::ORANGE,
        );
    }

    /// A filed report, its lines of figures, and a date chip over its corner.
    fn sec_edgar(&self) {
        let card = self.scene();
        for (index, length) in [34.0, 42.0, 28.0, 38.0].into_iter().enumerate() {
            let from = card.left_top() + vec2(10.0, 11.0 + index as f32 * 8.5);
            let color = if index == 0 { self.tint } else { ghost() };
            self.line(from, length, color);
        }
        let chip = Rect::from_center_size(card.right_bottom() - vec2(6.0, 4.0), vec2(26.0, 14.0));
        self.chip(chip);
        self.line(
            chip.left_center() + vec2(6.0, 0.0),
            14.0,
            Color32::WHITE.gamma_multiply(0.85),
        );
    }

    /// The app icon.
    fn about(&self) {
        self.disc(self.centre);
        let icon = Rect::from_center_size(self.centre - vec2(0.0, 3.0), Vec2::splat(46.0));
        self.painter.add(
            egui::Shadow {
                offset: [0, 3],
                blur: 8,
                spread: 0,
                color: Color32::from_black_alpha(60),
            }
            .as_shape(icon, 11.0),
        );
        egui::Image::new(egui::include_image!("../../../assets/brand/app_icon.png"))
            .fit_to_exact_size(icon.size())
            .corner_radius(11.0)
            .paint_at(self.ui, icon);
        let chip = Rect::from_center_size(icon.center_bottom() + vec2(0.0, 2.0), vec2(30.0, 11.0));
        self.chip(chip);
        self.line(
            chip.left_center() + vec2(6.0, 0.0),
            18.0,
            Color32::WHITE.gamma_multiply(0.85),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::AppTheme;

    fn drawn(section: SettingsSection, app_theme: AppTheme) -> (Rect, Vec<Rect>) {
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        crate::ui::theme::apply(&ctx, app_theme);
        let rect = Rect::from_min_size(pos2(40.0, 40.0), SIZE);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 160.0))),
                ..Default::default()
            },
            |ui| paint(ui, rect, section),
        );
        output.textures_delta.clear();
        let bounds = output
            .shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect())
            .filter(|bounds| bounds.is_finite() && bounds.width() > 0.0)
            .collect();
        (rect, bounds)
    }

    #[test]
    fn every_section_draws_a_picture_inside_its_box() {
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for section in SettingsSection::ALL {
            for app_theme in [AppTheme::Dark, AppTheme::Light] {
                let (rect, bounds) = drawn(section, app_theme);
                assert!(
                    bounds.len() >= 5,
                    "{section:?} drew {} shapes",
                    bounds.len()
                );
                for shape in bounds {
                    assert!(
                        rect.expand(9.0).contains_rect(shape),
                        "{section:?} {app_theme:?}: {shape:?} is outside {rect:?}"
                    );
                }
            }
        }
    }

    /// Pictures for a person to look at. Run by hand:
    /// `DEGENVIEW_GALLERY_DIR=… cargo test --lib settings_art -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_settings_pictures() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let columns = 4.0;
            let cell = vec2(130.0, 112.0);
            let rows = (SettingsSection::ALL.len() as f32 / columns).ceil();
            let mut screen = Screen::new(vec2(cell.x * columns, cell.y * rows));
            egui_extras::install_image_loaders(&screen.ctx);
            crate::ui::theme::apply(&screen.ctx, app_theme);
            let mut last = None;
            for _ in 0..12 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                last = Some(screen.run(Vec::new(), |ui| {
                    let full = ui.max_rect();
                    ui.painter()
                        .rect_filled(full, 0.0, crate::ui::kit::window());
                    for (index, section) in SettingsSection::ALL.into_iter().enumerate() {
                        let column = (index % 4) as f32;
                        let row = (index / 4) as f32;
                        let rect = Rect::from_center_size(
                            full.min + vec2(cell.x * (column + 0.5), cell.y * (row + 0.5)),
                            SIZE,
                        );
                        paint(ui, rect, section);
                    }
                }));
            }
            screen.save(&format!("settings-art-{name}"), last.expect("a frame"));
        }
    }
}
