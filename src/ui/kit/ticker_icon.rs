//! Market artwork: coin, company and chart logos from the shared icon cache, clipped to a circle,
//! the monogram that stands in for one, and the data source's corner badge.

use super::{BOLD, emblem, galley_on, source_logo, window};
use crate::service::image::icon;
use degenview_market_core::DataSource;
use degenview_market_core::market::emblem as marks;
use degenview_market_core::market::grammar::biquote::Class;
use degenview_market_core::market::metatrader::Kind;
use eframe::egui::{self, Color32, CornerRadius, FontId, Painter, Rect, Ui, Vec2};

/// A coin, company or market logo in a circle; a hue-seeded monogram until (or unless) the
/// shared icon cache resolves one. Crypto shares one lookup per base asset.
///
/// `market` is the provider's id, which says what the market is; `label` is what it is written
/// as, whose base asset names the coin or company (a CoinGecko id or a DEX pair names neither).
pub fn ticker_icon(ui: &Ui, rect: Rect, market: &str, label: &str, source: DataSource) {
    if source == DataSource::CoinMarketCap {
        // Its charts are indices, not assets: the CoinMarketCap mark stands in for a coin logo.
        source_logo::paint(ui, source, rect);
        return;
    }
    if let Some(marks) = marks::of(source, market) {
        emblem::show(ui, rect, marks, Color32::WHITE);
        return;
    }
    let base = source.base_asset(label);
    let lookup = match source {
        // Not looked up under the coin of the same ticker; the cache finds nothing for it.
        DataSource::Hyperliquid if source.is_builder_market(market) => {
            Some((source, market.to_owned()))
        }
        // It may be a stock under a coin's ticker: the cache asks its listing.
        _ if source.may_be_traditional(market) => Some((source, market.to_owned())),
        DataSource::Binance
        | DataSource::Coinbase
        | DataSource::Okx
        | DataSource::Kraken
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Gate
        | DataSource::Mexc
        | DataSource::Pionex
        | DataSource::Bitvavo
        | DataSource::Bitstamp
        | DataSource::Bitpanda
        | DataSource::Robinhood
        | DataSource::Hyperliquid
        | DataSource::CoinGecko => {
            let coin = source.multiple_of(market).unwrap_or_else(|| base.clone());
            Some((DataSource::Binance, format!("{coin}USDT")))
        }
        DataSource::Alpaca | DataSource::Yahoo | DataSource::Ibkr => Some((source, base.clone())),
        DataSource::MetaTrader => match source.terminal_kind(market) {
            Some(Kind::Crypto) => Some((DataSource::Binance, format!("{base}USDT"))),
            // A broker's share by its ticker, as its listing has it.
            Some(Kind::Stock | Kind::Fund) => Some((DataSource::Yahoo, base.clone())),
            _ => None,
        },
        DataSource::Biquote | DataSource::TwelveData | DataSource::DxFeed => {
            match source.market_class(market) {
                Some(Class::Crypto) => Some((DataSource::Binance, format!("{base}USDT"))),
                Some(Class::Stock) => Some((source, base.clone())),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some((source, found)) = &lookup
        && cached_logo(ui, rect, *source, found, None, Color32::WHITE)
    {
        return;
    }
    monogram(ui, rect, &monogram_text(source, market, label));
}

/// What a stand-in monogram spells: the asset `label` names, or the venue where all there is is an
/// id that says nothing.
pub fn monogram_text(source: DataSource, market: &str, label: &str) -> String {
    if label == market && source.is_opaque(market) {
        source.display_name().to_owned()
    } else {
        source.base_asset(label)
    }
}

/// `ChartIconView`: the artwork for a chart's own market, resolved per (source, symbol) as the
/// chart does, clipped to a circle, with a monogram while it loads or when none exists and, when
/// `shows_source`, the data source's logo on the bottom-right corner. CoinMarketCap's charts are
/// indices, not assets: its mark stands in for the artwork and needs no second badge.
pub fn chart_icon(ui: &Ui, rect: Rect, symbol: &str, source: DataSource, shows_source: bool) {
    chart_icon_with_label(ui, rect, symbol, symbol, source, shows_source);
}

/// [`chart_icon`] with a separate human-readable fallback label. This keeps provider ids such as
/// DEX pair addresses as the lookup key while the unresolved monogram still uses the ticker.
pub fn chart_icon_with_label(
    ui: &Ui,
    rect: Rect,
    symbol: &str,
    label: &str,
    source: DataSource,
    shows_source: bool,
) {
    if source == DataSource::CoinMarketCap {
        source_logo::paint(ui, source, rect);
        return;
    }
    let base = source.base_asset(label);
    if !cached_logo(ui, rect, source, symbol, Some(&base), Color32::WHITE) {
        monogram(ui, rect, &monogram_text(source, symbol, label));
    }
    if shows_source {
        source_badge(ui, rect, source);
    }
}

/// The shared icon cache's logo for `market` on `source`, clipped to a circle in `rect` and
/// multiplied by `tint` (white leaves it as it is); for a currency pair, a metal or an index, its
/// emblem. Returns whether it was drawn: while the cache
/// has none it asks for one and returns false, so the caller draws its stand-in, as it does for
/// artwork a circle cannot hold ([`fits_a_circle`]). `base` is the
/// asset the artwork is shared by when the caller knows it (a portfolio asset's ticker, while
/// `market` is a CoinGecko id or a DEX pair); without it the cache reads it off `market`.
pub fn cached_logo(
    ui: &Ui,
    rect: Rect,
    source: DataSource,
    market: &str,
    base: Option<&str>,
    tint: Color32,
) -> bool {
    if let Some(marks) = marks::of(source, market) {
        emblem::show(ui, rect, marks, tint);
        return true;
    }
    if let Some(url) = icon::get_url(source, market) {
        // Not drawn: the caller's stand-in says more than a squashed wordmark.
        if !holds(ui.ctx(), url.clone().into(), rect.size()) {
            return false;
        }
        round_image(ui, rect, url, tint);
        return true;
    }
    match base {
        Some(base) => icon::request_with_base(source, market, base),
        None => icon::request(source, market),
    }
    false
}

/// Whether artwork of `size` can stand in a market's circle. A company's wordmark, many times
/// wider than it is high (`BBD-B.TO`'s is 128 by 17), is squashed into stripes there.
pub fn fits_a_circle(size: Vec2) -> bool {
    size.x <= size.y * 3.0
}

/// [`fits_a_circle`] of the picture at `source`; true while it has not loaded.
fn holds(ctx: &egui::Context, source: egui::ImageSource<'_>, shown: Vec2) -> bool {
    egui::Image::new(source)
        .load_for_size(ctx, shown)
        .ok()
        .and_then(|texture| texture.size())
        .is_none_or(fits_a_circle)
}

/// An image clipped to the circle `rect` is the bounds of, multiplied by `tint`.
pub fn round_image<'a>(
    ui: &Ui,
    rect: Rect,
    source: impl Into<egui::ImageSource<'a>>,
    tint: Color32,
) {
    egui::Image::new(source)
        .fit_to_exact_size(rect.size())
        .corner_radius(CornerRadius::same((rect.width() / 2.0) as u8))
        .tint(tint)
        .paint_at(ui, rect);
}

/// `TickerIconView`'s fallback: two letters on a hue derived from the symbol.
pub fn monogram(ui: &Ui, rect: Rect, symbol: &str) {
    monogram_with(ui, rect, symbol, 0.4, Some(BOLD));
}

/// [`monogram`] with its initials at `scale` of the circle's width and at `weight`; `None` sets
/// them in the face's own weight.
pub fn monogram_with(ui: &Ui, rect: Rect, symbol: &str, scale: f32, weight: Option<f32>) {
    monogram_on(ui.painter(), rect, symbol, scale, weight);
}

/// [`monogram_with`] on a bare [`Painter`], for a picture of a chart that has no `Ui`.
pub fn monogram_on(painter: &Painter, rect: Rect, symbol: &str, scale: f32, weight: Option<f32>) {
    let seed = symbol
        .to_uppercase()
        .chars()
        .fold(0u32, |sum, c| sum.wrapping_add((c as u32).wrapping_mul(31)));
    let fill: Color32 = egui::ecolor::Hsva::new((seed % 360) as f32 / 360.0, 0.55, 0.7, 1.0).into();
    painter.circle_filled(rect.center(), rect.width() / 2.0, fill);
    let initials: String = symbol
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let size = rect.width() * scale;
    let label = match weight {
        Some(weight) => galley_on(
            painter,
            &initials,
            size,
            weight,
            Color32::WHITE,
            f32::INFINITY,
        ),
        None => painter.layout_no_wrap(initials, FontId::proportional(size), Color32::WHITE),
    };
    painter.galley(rect.center() - label.size() / 2.0, label, Color32::WHITE);
}

/// The source's logo badged half outside an icon's bottom-right corner, ringed in the window
/// colour so it reads against any artwork.
pub fn source_badge(ui: &Ui, icon: Rect, source: DataSource) {
    let side = (icon.width() * 0.55).round();
    let center = icon.right_bottom() - Vec2::splat(side * 0.5) + Vec2::splat(side * 0.3);
    let rect = Rect::from_center_size(center, Vec2::splat(side));
    ui.painter().add(source_logo::ring(source, rect, window()));
    source_logo::paint(ui, source, rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wordmark_is_left_to_the_stand_in() {
        let ctx = egui::Context::default();
        // The sizes of real artwork: a coin or a square mark, a banner twice as wide as high,
        // and the wordmarks of Bombardier and RioCan.
        for (size, drawn) in [
            ([100, 100], true),
            ([200, 100], true),
            ([128, 17], false),
            ([128, 12], false),
        ] {
            let texture = ctx.load_texture(
                format!("logo-{size:?}"),
                egui::ColorImage::filled(size, Color32::BLACK),
                egui::TextureOptions::default(),
            );
            let source = egui::ImageSource::Texture((&texture).into());
            assert_eq!(holds(&ctx, source, Vec2::splat(24.0)), drawn, "{size:?}");
        }
    }
}
