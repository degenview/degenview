//! What the Styled look adds to a chart: the title block over its top (the market's logo, its
//! name and where it trades), and the DegenView mark.
//!
//! Neither follows the app's theme: they sit on the chart's own canvas, so their colours are
//! chosen against the canvas' fill (dark text on a light chart, light on a dark one) and the
//! subline uses the canvas' axis text colour.

use super::super::capture::{ChartCapture, Logo};
use crate::model::chart::snapshot::composition::{
    HEADER_GAP_SHARE, HEADER_LOGO_SHARE, HEADER_PAD_SHARE,
};
use crate::model::labels;
use crate::ui::chart::brand_mark::{icon_texture, ink_on, paint_round_image, paint_round_texture};
use crate::ui::chart::canvas::{CanvasStyle, Fill, Restyle};
use crate::ui::kit::{self, BOLD, MEDIUM, SEMIBOLD};
use eframe::egui::{self, Color32, Painter, Rect, Stroke, TextureOptions, pos2, vec2};
use std::sync::Arc;

/// How much larger the axes' text is drawn in the Styled look.
const TEXT_SCALE: f32 = 1.35;

/// The Styled look's changes to the chart's canvas: no grid or watermark, no mark in the pane's
/// corner (the title strip has the DegenView mark), larger axis text.
pub const RESTYLE: Restyle = Restyle {
    hide_grid: true,
    hide_watermark: true,
    hide_brand_mark: true,
    text_scale: TEXT_SCALE,
};

/// The rest of the title block's proportions, as shares of its height.
const TITLE_SHARE: f32 = 0.31;
const SUBLINE_SHARE: f32 = 0.18;
const LINE_GAP_SHARE: f32 = 0.06;
/// The mark: the wordmark's size and the gap after the icon, as shares of the mark's height; its
/// opacity.
const WORDMARK_SHARE: f32 = 0.62;
const MARK_GAP_SHARE: f32 = 0.4;
const MARK_OPACITY: f32 = 0.55;

/// The colour the canvas starts out with at its top: what the title block's strip is filled with,
/// so it continues the chart under it.
pub fn top_color(fill: Fill) -> Color32 {
    match fill {
        Fill::Solid(color) | Fill::Gradient { top: color, .. } => color,
    }
}

/// What the DegenView mark shows: the icon and the name, the icon alone, or nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mark {
    Full,
    Icon,
    Omitted,
}

/// The title block, in `strip`, the chart's top: the market's logo (a monogram until it has one),
/// its name in bold and `EXCHANGE · timeframe` under it, and the DegenView mark at the strip's
/// right end when `mark` (its place, as the layout reserved it) says there is one.
///
/// The market's name always comes first: it is cut only when it alone is wider than the strip.
/// The mark takes what is left, in full if it fits beside the title block, as its icon alone if
/// only that does, and not at all otherwise.
pub fn paint_header(
    painter: &Painter,
    strip: Rect,
    mark: Option<Rect>,
    chart: &ChartCapture,
    style: &CanvasStyle,
) {
    let height = strip.height();
    let pad = height * HEADER_PAD_SHARE;
    let diameter = height * HEADER_LOGO_SHARE;
    let logo = Rect::from_min_size(
        pos2(strip.min.x + pad, strip.center().y - diameter / 2.0),
        vec2(diameter, diameter),
    );
    match chart.logo() {
        Some(Logo::Image(image)) => {
            paint_round_image(
                painter,
                logo,
                &format!("studio-logo-{}", chart.chart_id()),
                image,
                Color32::WHITE,
            );
            painter.circle_stroke(
                logo.center(),
                diameter / 2.0,
                Stroke::new(1.0, style.scale_line),
            );
        }
        Some(Logo::Emblem { emblem, flags }) => kit::emblem::paint(
            painter,
            logo,
            *emblem,
            top_color(style.fill),
            1.0,
            &|mark, _| {
                let (_, image) = flags.iter().find(|(known, _)| *known == mark)?;
                let name = format!("studio-flag-{}-{}", chart.chart_id(), mark.flag()?);
                let image = egui::ImageData::Color(Arc::clone(image));
                Some(
                    painter
                        .ctx()
                        .load_texture(name, image, TextureOptions::LINEAR)
                        .id(),
                )
            },
        ),
        None => kit::monogram_on(
            painter,
            logo,
            &kit::monogram_text(
                chart.source(),
                chart.symbol(),
                if chart.source().is_opaque(chart.symbol()) {
                    chart.title()
                } else {
                    chart.symbol()
                },
            ),
            0.4,
            Some(BOLD),
        ),
    }

    let left = logo.max.x + height * HEADER_GAP_SHARE;
    let room = (strip.max.x - pad - left).max(1.0);
    let title = kit::galley_on(
        painter,
        chart.title(),
        (height * TITLE_SHARE).max(12.0),
        BOLD,
        ink_on(top_color(style.fill)),
        room,
    );
    let subline = kit::galley_on(
        painter,
        &format!(
            "{} · {}",
            labels::chart_feed(
                chart.source(),
                chart.symbol(),
                chart.timeframe(),
                chart.session()
            )
            .to_uppercase(),
            chart.timeframe().label()
        ),
        (height * SUBLINE_SHARE).max(9.0),
        MEDIUM,
        style.text_color,
        room,
    );
    let block = title.size().y + height * LINE_GAP_SHARE + subline.size().y;
    let top = strip.center().y - block / 2.0;
    let text_end = left + title.size().x.max(subline.size().x);
    painter.galley(pos2(left, top), Arc::clone(&title), Color32::WHITE);
    painter.galley(
        pos2(left, top + title.size().y + height * LINE_GAP_SHARE),
        subline,
        Color32::WHITE,
    );
    if let Some(mark) = mark {
        paint_mark(painter, mark, text_end + height * HEADER_GAP_SHARE, style);
    }
}

/// The DegenView mark, right-aligned in `rect` (the strip's end), centred on its height: the icon
/// in a circle and the name beside it, faint. `from` is the least x it may start at (where the
/// title block ends): it is drawn in full, as its icon alone or not at all, whichever fits.
fn paint_mark(painter: &Painter, rect: Rect, from: f32, style: &CanvasStyle) {
    let diameter = rect.height();
    let name = kit::galley_on(
        painter,
        "DegenView",
        diameter * WORDMARK_SHARE,
        SEMIBOLD,
        ink_on(top_color(style.fill)).gamma_multiply(MARK_OPACITY),
        f32::INFINITY,
    );
    let gap = diameter * MARK_GAP_SHARE;
    let full = diameter + gap + name.size().x;
    let kind = if rect.max.x - full >= from {
        Mark::Full
    } else if rect.max.x - diameter >= from {
        Mark::Icon
    } else {
        Mark::Omitted
    };
    if kind == Mark::Omitted {
        return;
    }
    let left = rect.max.x - if kind == Mark::Full { full } else { diameter };
    let icon = Rect::from_min_size(pos2(left, rect.min.y), vec2(diameter, diameter));
    paint_round_texture(
        painter,
        icon,
        icon_texture(painter.ctx()),
        Color32::WHITE.gamma_multiply(MARK_OPACITY),
    );
    if kind == Mark::Full {
        painter.galley(
            pos2(icon.max.x + gap, icon.center().y - name.size().y / 2.0),
            name,
            Color32::WHITE,
        );
    }
}
