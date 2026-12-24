//! Painting the strip: a tab's text for the room it has, the separators between tabs, the tab
//! itself with its price, and the fades at the strip's edges.

use super::geometry::{close_rect, slot_of};
use super::{
    FOOT, ICON_SIZE, LOGO_SIZE, Look, SEPARATOR_HEIGHT, TAB_GAP, TEXT_SIZE, TabBar, TabView,
    UNDERLINE,
};
use crate::model::tab;
use crate::model::tab::title::{Detail, Segments, TabChart};
use crate::model::tab::windows::TabId;
use crate::model::watchlist::quote::Direction;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use degenview_market_core::InstrumentId;
use eframe::egui::{
    self, Color32, CornerRadius, Painter, Rect, Shadow, Stroke, StrokeKind, Ui, Vec2, pos2,
};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

impl TabBar<'_> {
    /// The tab's text for the room it has, cached until the quote, the layout, the style or the
    /// width class changes so an idle frame builds no strings.
    fn segments(
        &self,
        ctx: &egui::Context,
        tab: &TabView,
        chart: &TabChart,
        detail: Detail,
    ) -> Arc<Segments> {
        let key = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            chart.source.hash(&mut hasher);
            chart.symbol.hash(&mut hasher);
            chart.title.hash(&mut hasher);
            chart.layout.hash(&mut hasher);
            chart.custom_title.hash(&mut hasher);
            (self.style as u8, detail as u8, self.quotes.revision()).hash(&mut hasher);
            // A chart's price lapses with the clock, with no revision to say so.
            (crate::clock::now_ms() / 1_000).hash(&mut hasher);
            hasher.finish()
        };
        let id = self.id("segments").with(tab.id);
        if let Some((cached, segments)) = ctx.data(|data| data.get_temp::<(u64, Arc<Segments>)>(id))
            && cached == key
        {
            return segments;
        }
        let quote = chart
            .wants_quote()
            .then(|| {
                self.quotes.get_at_chart(
                    &InstrumentId::new(chart.source, &chart.symbol),
                    crate::clock::now_ms(),
                )
            })
            .flatten();
        let segments = Arc::new(tab::title::compose(
            self.style,
            chart,
            quote.as_ref(),
            detail,
        ));
        ctx.data_mut(|data| data.insert_temp(id, (key, Arc::clone(&segments))));
        segments
    }

    /// A hairline in the gap between two neighbouring tabs that are both at rest: neither is the
    /// showing tab, being dragged or under the pointer (those have a fill of their own), and
    /// nothing is on its way in between them. It follows the animated rects, so it slides with
    /// the tabs.
    pub(super) fn paint_separators(&self, ui: &Ui, rects: &[Rect], gap: Option<usize>) {
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let dragged = self.drag.dragging.map(|(tab, _)| tab);
        let at_rest = |index: usize| {
            let tab = &self.tabs[index];
            tab.id != self.active
                && Some(tab.id) != dragged
                && !pointer.is_some_and(|pointer| rects[index].contains(pointer))
        };
        let painter = ui.painter();
        for (index, pair) in rects.windows(2).enumerate() {
            if slot_of(index + 1, gap) != slot_of(index, gap) + 1
                || !at_rest(index)
                || !at_rest(index + 1)
            {
                continue;
            }
            let rect = pair[0];
            let x = (rect.right() + TAB_GAP / 2.0).round() + 0.5;
            let cy = rect.center().y - 1.0;
            painter.vline(
                x,
                (cy - SEPARATOR_HEIGHT / 2.0)..=(cy + SEPARATOR_HEIGHT / 2.0),
                Stroke::new(1.0, theme::border()),
            );
        }
    }

    pub(super) fn paint_tab(
        &self,
        ui: &Ui,
        painter: &Painter,
        rect: Rect,
        tab: &TabView,
        look: Look,
    ) {
        let fade = |color: Color32| color.gamma_multiply(look.opacity);
        let raised = look.active || look.lifted;
        let corners = CornerRadius {
            nw: TAB_RADIUS,
            ne: TAB_RADIUS,
            sw: 0,
            se: 0,
        };
        if look.lifted {
            painter.add(
                Shadow {
                    offset: [0, 2],
                    blur: 8,
                    spread: 0,
                    color: Color32::from_black_alpha(70),
                }
                .as_shape(rect, corners),
            );
        }
        let fill = if raised {
            theme::chrome()
        } else if look.hovered {
            theme::ink(14)
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(rect, corners, fade(fill));
        if look.lifted {
            painter.rect_stroke(
                rect,
                corners,
                Stroke::new(1.0, fade(theme::separator())),
                StrokeKind::Inside,
            );
        }
        if let Some(link) = tab.link {
            // The only coloured thing in the strip: the Tab Linking colour the tab is tagged
            // with. A tab with no colour has no line, showing or not.
            let line = Rect::from_min_max(
                pos2(rect.left() + 10.0, rect.bottom() - UNDERLINE),
                pos2(rect.right() - 10.0, rect.bottom()),
            );
            painter.rect_filled(
                line,
                UNDERLINE / 2.0,
                fade(crate::ui::window::tab_link_menu::swatch(link)),
            );
        }

        // An idle tab recedes: its title, logo and price are dimmed, and come back to full
        // strength as the pointer reaches it or it becomes the showing tab.
        let emphasis = ui.ctx().animate_bool_with_time(
            self.id("emphasis").with(tab.id),
            raised || look.hovered || look.close_hovered,
            EMPHASIS_SECONDS,
        );
        let idle = theme::tab_idle_text();
        let primary = fade(idle.lerp_to_gamma(theme::text_primary(), emphasis));
        let secondary = fade(idle.lerp_to_gamma(theme::text_secondary(), emphasis));
        let tone_strength = look.opacity * egui::lerp(IDLE_TONE..=1.0, emphasis);
        let weight = if raised { kit::SEMIBOLD } else { kit::MEDIUM };
        let close_rect = close_rect(rect);
        let right = close_rect.left() - 6.0;
        let cy = rect.center().y - 1.0;
        let narrow = rect.width() < Detail::SYMBOL_WIDTH;
        let mut x = rect.left() + if narrow { 9.0 } else { 12.0 };

        match &tab.chart {
            Some(chart) => {
                let detail = Detail::for_width(rect.width());
                let segments = self.segments(ui.ctx(), tab, chart, detail);
                let logo =
                    Rect::from_center_size(pos2(x + LOGO_SIZE / 2.0, cy), Vec2::splat(LOGO_SIZE));
                kit::chart_icon(ui, logo, &chart.symbol, chart.source, false);
                let veil = (1.0 - emphasis) * IDLE_LOGO_VEIL;
                if veil > 0.0 {
                    painter.circle_filled(
                        logo.center(),
                        LOGO_SIZE / 2.0 + 0.75,
                        fade(theme::with_alpha(theme::tab_strip(), veil)),
                    );
                }
                x = logo.right() + 8.0;
                if detail > Detail::Logo {
                    let text = kit::galley(
                        ui,
                        &segments.text,
                        TEXT_SIZE,
                        weight,
                        primary,
                        (right - x).max(0.0),
                    );
                    painter.galley(pos2(x, cy - text.size().y / 2.0), text.clone(), primary);
                    x += text.size().x;

                    if let Some(block) = &segments.price {
                        x += 9.0;
                        x = self.paint_price(
                            ui,
                            painter,
                            (x, cy, right),
                            (tab.id, chart, detail),
                            block,
                            (primary, weight, tone_strength),
                        );
                    }
                    if let Some(layout) = &segments.layout
                        && right - x > 48.0
                    {
                        x += 9.0;
                        let slash = kit::galley(
                            ui,
                            "/",
                            TEXT_SIZE,
                            kit::REGULAR,
                            secondary.gamma_multiply(0.7),
                            12.0,
                        );
                        painter.galley(
                            pos2(x, cy - slash.size().y / 2.0),
                            slash.clone(),
                            secondary,
                        );
                        x += slash.size().x + 9.0;
                        // Not cut with an ellipsis: the name runs on to the close button's edge
                        // and fades into the tab's own fill, like the strip's ends.
                        let name = kit::galley(
                            ui,
                            layout,
                            TEXT_SIZE,
                            kit::REGULAR,
                            secondary,
                            f32::INFINITY,
                        );
                        let room = (right - x).max(0.0);
                        let overflows = name.size().x > room;
                        let clipped = painter.with_clip_rect(painter.clip_rect().intersect(
                            Rect::from_min_max(pos2(x, rect.top()), pos2(right, rect.bottom())),
                        ));
                        clipped.galley(pos2(x, cy - name.size().y / 2.0), name, secondary);
                        if overflows {
                            let mut base = if raised {
                                theme::chrome()
                            } else {
                                theme::tab_strip()
                            };
                            if look.hovered && !raised {
                                base = base.blend(theme::ink(14));
                            }
                            let width = NAME_FADE.min(room);
                            fade_strip(
                                painter,
                                (right - width, right),
                                (cy - 10.0, cy + 10.0),
                                fade(base),
                            );
                        }
                    }
                }
            }
            None => {
                let icon_rect =
                    Rect::from_center_size(pos2(x + ICON_SIZE / 2.0, cy), Vec2::splat(ICON_SIZE));
                icons::paint(painter, icon_rect, tab.icon, primary);
                x = icon_rect.right() + 7.0;
                if narrow {
                    // Just the glyph: the tooltip names the tab.
                } else {
                    let text = kit::galley(
                        ui,
                        &tab.title,
                        TEXT_SIZE,
                        weight,
                        primary,
                        (right - x).max(0.0),
                    );
                    painter.galley(pos2(x, cy - text.size().y / 2.0), text, primary);
                }
            }
        }

        if look.hovered || look.close_hovered || look.active {
            if look.close_hovered {
                painter.rect_filled(close_rect, 5.0, theme::ink(26));
            }
            icons::paint(
                painter,
                Rect::from_center_size(close_rect.center(), Vec2::splat(9.0)),
                Icon::Xmark,
                primary,
            );
        }
    }

    /// `▲ 142.92 +0.96%` from `x`; returns where the next part starts. The block keeps the
    /// widest it has been for this market and width class, so the layout name after it does
    /// not shuffle as the digits change.
    fn paint_price(
        &self,
        ui: &Ui,
        painter: &Painter,
        (x, cy, right): (f32, f32, f32),
        (tab, chart, detail): (TabId, &TabChart, Detail),
        block: &tab::title::PriceBlock,
        (ink, weight, opacity): (Color32, f32, f32),
    ) -> f32 {
        let dim = if block.stale { 0.55 } else { 1.0 };
        let tone = match block.direction {
            Direction::Up => theme::up(),
            Direction::Down => theme::down(),
            Direction::Flat => theme::text_secondary(),
        }
        .gamma_multiply(opacity * dim);
        let ink = ink.gamma_multiply(dim);
        let clip = painter.with_clip_rect(Rect::from_min_max(
            pos2(x, cy - 12.0),
            pos2(right, cy + 12.0),
        ));
        let mut at = x;
        // The arrow's room is kept when the price is unchanged, so a tick across zero is not a jump.
        const ARROW: f32 = 7.0;
        let mid = pos2(at + ARROW / 2.0, cy);
        match block.direction {
            Direction::Up => {
                clip.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(mid.x, mid.y - 3.0),
                        pos2(mid.x + 3.5, mid.y + 3.0),
                        pos2(mid.x - 3.5, mid.y + 3.0),
                    ],
                    tone,
                    Stroke::NONE,
                ));
            }
            Direction::Down => {
                clip.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(mid.x, mid.y + 3.0),
                        pos2(mid.x + 3.5, mid.y - 3.0),
                        pos2(mid.x - 3.5, mid.y - 3.0),
                    ],
                    tone,
                    Stroke::NONE,
                ));
            }
            Direction::Flat => {}
        }
        at += ARROW + 4.0;
        let price = kit::digits(
            ui,
            &block.price,
            TEXT_SIZE,
            weight.min(kit::MEDIUM),
            ink,
            f32::INFINITY,
        );
        clip.galley(pos2(at, cy - price.size().y / 2.0), price.clone(), ink);
        at += price.size().x;
        if let Some(change) = &block.change {
            at += 6.0;
            let change = kit::digits(ui, change, TEXT_SIZE, kit::MEDIUM, tone, f32::INFINITY);
            clip.galley(pos2(at, cy - change.size().y / 2.0), change.clone(), tone);
            at += change.size().x;
        }
        let key = self
            .id("price-width")
            .with((tab, chart.source, &chart.symbol, detail as u8));
        let widest = ui.ctx().data_mut(|data| {
            let widest = data.get_temp_mut_or_insert_with(key, || 0.0f32);
            *widest = widest.max(at - x);
            *widest
        });
        x + widest
    }
}

/// Segments in each of the showing tab's curves.
const CURVE_STEPS: usize = 8;
/// The radius of a tab's top corners.
const TAB_RADIUS: u8 = 8;
/// How long a tab takes to come forward as the pointer reaches it, or to recede as it leaves.
const EMPHASIS_SECONDS: f32 = 0.12;
/// How much of the strip's colour is laid over an idle tab's logo.
const IDLE_LOGO_VEIL: f32 = 0.5;
/// How strongly an idle tab's up and down colours show. Those are data and stay readable; the
/// least a red can be dimmed on the strip and keep 4.5:1 is about this.
const IDLE_TONE: f32 = 0.9;

/// The concave curves either side of the showing tab's bottom, which run its fill out into the
/// bar below.
pub(super) fn paint_feet(painter: &Painter, tab: Rect) {
    let fill = theme::chrome();
    for (edge, outward) in [(tab.left(), -1.0), (tab.right(), 1.0)] {
        let corner = pos2(edge, tab.bottom());
        let centre = pos2(edge + outward * FOOT, tab.bottom() - FOOT);
        // From up the tab's side round to out along the bar.
        let curve: Vec<_> = (0..=CURVE_STEPS)
            .map(|step| {
                let angle = step as f32 / CURVE_STEPS as f32 * std::f32::consts::FRAC_PI_2;
                centre + Vec2::new(-outward * FOOT * angle.cos(), FOOT * angle.sin())
            })
            .collect();
        // The shape is concave, so it is a fan from its square corner, not a polygon. The
        // outline runs along the curve and smooths the edge the mesh leaves hard.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, fill);
        for point in &curve {
            mesh.colored_vertex(*point, fill);
        }
        for step in 1..=CURVE_STEPS as u32 {
            mesh.add_triangle(0, step, step + 1);
        }
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// The thin line under the strip, which goes round the showing tab instead of under it, so the
/// tab and the bar below are one shape. `tab` is clipped to `clip`, where the tabs show; the
/// line runs the whole width of `strip` whatever is scrolled out.
pub(super) fn paint_outline(painter: &Painter, strip: Rect, clip: Rect, tab: Option<Rect>) {
    let stroke = Stroke::new(1.0, theme::border());
    let y = strip.bottom() - 0.5;
    let Some(tab) = tab else {
        painter.hline(strip.x_range(), y, stroke);
        return;
    };
    // Not `clamp`: a strip too narrow for any tab has a clip turned inside out. A tab scrolled
    // out of sight leaves no gap.
    let shown = |x: f32| x.max(clip.left()).min(clip.right());
    let (from, to) = (shown(tab.left() - FOOT), shown(tab.right() + FOOT));
    painter.hline(strip.left()..=from, y, stroke);
    painter.hline(to..=strip.right(), y, stroke);

    let (left, right, top) = (tab.left() + 0.5, tab.right() - 0.5, tab.top() + 0.5);
    let radius = f32::from(TAB_RADIUS);
    let foot = Vec2::new(FOOT + 0.5, y - (tab.bottom() - FOOT));
    // A quarter of an ellipse from `from` quarter turns, clockwise from east.
    let arc = |centre: egui::Pos2, radii: Vec2, from: f32, backwards: bool| {
        (0..=CURVE_STEPS).map(move |step| {
            let along = step as f32 / CURVE_STEPS as f32;
            let along = if backwards { 1.0 - along } else { along };
            let angle = (from + along) * std::f32::consts::FRAC_PI_2;
            centre + Vec2::new(radii.x * angle.cos(), radii.y * angle.sin())
        })
    };
    let foot_y = tab.bottom() - FOOT;
    let mut path = Vec::new();
    path.extend(arc(pos2(left - foot.x, foot_y), foot, 0.0, true));
    path.extend(arc(
        pos2(left + radius, top + radius),
        Vec2::splat(radius),
        2.0,
        false,
    ));
    path.extend(arc(
        pos2(right - radius, top + radius),
        Vec2::splat(radius),
        3.0,
        false,
    ));
    path.extend(arc(pos2(right + foot.x, foot_y), foot, 1.0, true));
    painter
        .with_clip_rect(painter.clip_rect().intersect(clip))
        .add(egui::Shape::line(path, stroke));
}

/// A soft edge on a strip whose tabs run on past it: the strip's colour fading in over them.
pub(super) fn fade_edge(painter: &Painter, clip: Rect, left: bool) {
    const WIDTH: f32 = 18.0;
    let solid = theme::tab_strip();
    let (from, to) = if left {
        (clip.left() + WIDTH, clip.left())
    } else {
        (clip.right() - WIDTH, clip.right())
    };
    fade_strip(painter, (from, to), (clip.top(), clip.bottom()), solid);
}

/// How far a tab's layout name fades out before the close button's edge.
const NAME_FADE: f32 = 28.0;

/// A horizontal gradient from clear at `x.0` to `solid` at `x.1` (either may be the larger),
/// between `y.0` and `y.1`.
fn fade_strip(painter: &Painter, x: (f32, f32), y: (f32, f32), solid: Color32) {
    let clear = solid.gamma_multiply(0.0);
    let mut mesh = egui::Mesh::default();
    let uv = egui::epaint::WHITE_UV;
    mesh.vertices.extend([
        egui::epaint::Vertex {
            pos: pos2(x.0, y.0),
            uv,
            color: clear,
        },
        egui::epaint::Vertex {
            pos: pos2(x.1, y.0),
            uv,
            color: solid,
        },
        egui::epaint::Vertex {
            pos: pos2(x.1, y.1),
            uv,
            color: solid,
        },
        egui::epaint::Vertex {
            pos: pos2(x.0, y.1),
            uv,
            color: clear,
        },
    ]);
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}
