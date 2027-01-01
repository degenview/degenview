//! The toolbar's style controls: the looks any drawing may have, on one or on a selection, and the
//! settings a tool keeps at hand.

use crate::i18n::{tr, tr_c};
use crate::model::chart::kind::{LineDash, PriceSource};
use crate::model::drawings::style::DrawingStyle;
use crate::model::forecast::style::ProfileVolume;
use crate::model::pattern::bars::{BarsMode, BarsPattern};
use crate::model::pattern::elliott::Degree;
use crate::model::{Caps, Drawing, Geometry, labels};
use crate::ui::kit;
use eframe::egui::{Color32, Ui, color_picker::Alpha, vec2};

/// Font sizes the size menu offers for a text box.
const FONT_SIZES: [f32; 10] = [10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 32.0, 48.0];
/// Stroke widths the width menu offers.
const WIDTHS: [f32; 9] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 20.0, 40.0];

/// The index of the offer nearest `value`.
pub(super) fn nearest(offers: &[f32], value: f32) -> usize {
    offers
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - value).abs().total_cmp(&(b.1 - value).abs()))
        .map_or(0, |(index, _)| index)
}

/// Whether `style_controls` draws anything for `drawing`, so the divider after them has something
/// to divide. A picture or a post has caps (a Content page) but no colours or lines.
pub(super) fn has_style_controls(drawing: &Drawing) -> bool {
    let Some(tool) = drawing.tool() else {
        return false;
    };
    let caps = tool.caps();
    [
        Caps::COLOR,
        Caps::FILL,
        Caps::BOX,
        Caps::AUTO_TEXT,
        Caps::WIDTH,
        Caps::DASH,
        Caps::VWAP,
        Caps::PROFILE,
        Caps::BARS,
    ]
    .into_iter()
    .any(|cap| caps.has(cap))
        || (drawing.edits_text_in_place() && !drawing.text().is_empty())
}

/// One of the looks every kind of drawing may have, as the toolbar sets it: on one drawing or on
/// every drawing of a selection that has it.
#[derive(Clone, Copy, Debug)]
enum Look {
    Line([u8; 4]),
    Fill([u8; 4]),
    Border([u8; 4]),
    Text([u8; 4]),
    Width(f32),
    Dash(LineDash),
}

/// Which [`Look`] a control is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LookKind {
    Line,
    Fill,
    Border,
    Text,
    Width,
    Dash,
}

impl LookKind {
    const ALL: [Self; 6] = [
        Self::Line,
        Self::Fill,
        Self::Border,
        Self::Text,
        Self::Width,
        Self::Dash,
    ];

    fn applies(self, drawing: &Drawing) -> bool {
        let Some(tool) = drawing.tool().filter(|_| drawing.style().is_some()) else {
            return false;
        };
        let caps = tool.caps();
        match self {
            Self::Line => caps.has(Caps::COLOR),
            Self::Fill => caps.has(Caps::FILL),
            Self::Border => caps.has(Caps::BOX),
            // A drawing with text has its colour at hand; the rest of the text's look is in
            // Settings.
            Self::Text => has_text(drawing),
            Self::Width => caps.has(Caps::WIDTH),
            Self::Dash => caps.has(Caps::DASH),
        }
    }
}

impl Look {
    fn apply(self, drawing: &Drawing, style: &mut DrawingStyle) {
        match self {
            Self::Line(color) => {
                if let Some(tool) = drawing.tool() {
                    style.recolor(color, tool.caps());
                }
            }
            Self::Fill(color) => {
                style.fill.color = color;
                style.fill.enabled = true;
            }
            Self::Border(color) => {
                style.border.color = color;
                style.border.enabled = true;
            }
            Self::Text(color) => style.recolor_text(color),
            Self::Width(width) => style.stroke.width = width,
            Self::Dash(dash) => style.stroke.dash = dash,
        }
    }
}

fn has_text(drawing: &Drawing) -> bool {
    drawing
        .tool()
        .is_some_and(|tool| tool.caps().has(Caps::AUTO_TEXT))
        || (drawing.edits_text_in_place() && !drawing.text().is_empty())
}

pub(super) fn has_look_controls(drawing: &Drawing) -> bool {
    LookKind::ALL.into_iter().any(|kind| kind.applies(drawing))
}

/// The control of one look, shown when any of `drawings` has it. Where they differ it says so (a
/// swatch of two of their colours, "Mixed" in a list) until something is picked.
fn look_control(ui: &mut Ui, drawings: &[&Drawing], kind: LookKind) -> Option<Look> {
    let styles: Vec<DrawingStyle> = drawings
        .iter()
        .filter(|drawing| kind.applies(drawing))
        .filter_map(|drawing| drawing.style().copied())
        .collect();
    let first = *styles.first()?;
    match kind {
        LookKind::Line => {
            color_look(ui, tr!("Line color"), &styles, |s| s.stroke.color).map(Look::Line)
        }
        LookKind::Fill => {
            color_look(ui, tr!("Fill color"), &styles, |s| s.fill.color).map(Look::Fill)
        }
        LookKind::Border => {
            color_look(ui, tr!("Border color"), &styles, |s| s.border.color).map(Look::Border)
        }
        LookKind::Text => {
            color_look(ui, tr!("Text color"), &styles, |s| s.text.color).map(Look::Text)
        }
        LookKind::Width => {
            let names: Vec<String> = WIDTHS
                .iter()
                .map(|width| format!("{width:.0} px"))
                .collect();
            let selected = if styles.iter().all(|s| s.stroke.width == first.stroke.width) {
                nearest(&WIDTHS, first.stroke.width)
            } else {
                names.len()
            };
            list_look(ui, 70.0, &names, selected).map(|index| Look::Width(WIDTHS[index]))
        }
        LookKind::Dash => {
            let names: Vec<String> = LineDash::ALL
                .iter()
                .map(|dash| labels::line_dash(*dash).to_owned())
                .collect();
            let selected = if styles.iter().all(|s| s.stroke.dash == first.stroke.dash) {
                LineDash::ALL
                    .iter()
                    .position(|dash| *dash == first.stroke.dash)
                    .unwrap_or(0)
            } else {
                names.len()
            };
            list_look(ui, 78.0, &names, selected).map(|index| Look::Dash(LineDash::ALL[index]))
        }
    }
}

fn color_look(
    ui: &mut Ui,
    name: &str,
    styles: &[DrawingStyle],
    color: impl Fn(&DrawingStyle) -> [u8; 4],
) -> Option<[u8; 4]> {
    let first = color(styles.first()?);
    let size = vec2(24.0, 20.0);
    match styles.iter().map(&color).find(|other| *other != first) {
        Some(other) => {
            let two =
                [first, other].map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a));
            kit::color_well_split(ui, size, name, two, Alpha::OnlyBlend)
        }
        None => kit::color_well(ui, size, name, first, Alpha::OnlyBlend),
    }
}

/// A pull-down of looks; `selected` past the last row reads "Mixed".
fn list_look(ui: &mut Ui, min_width: f32, labels: &[String], selected: usize) -> Option<usize> {
    if selected < labels.len() {
        return kit::menu_picker_fitted(ui, min_width, labels, selected, true);
    }
    let mixed = tr!("Mixed");
    let mut measured = labels.to_vec();
    measured.push(mixed.to_owned());
    let width = kit::fitted_picker_width(ui, min_width, &measured);
    kit::menu_picker_hinted(ui, width, labels, selected, true, mixed)
}

/// The toolbar's controls for several drawings: the looks any of them has. Returns those it
/// restyled.
pub(super) fn group_style_controls(ui: &mut Ui, drawings: &[&Drawing]) -> Vec<Drawing> {
    let mut picked = None;
    for kind in LookKind::ALL {
        if let Some(look) = look_control(ui, drawings, kind) {
            picked = Some((kind, look));
        }
    }
    let Some((kind, look)) = picked else {
        return Vec::new();
    };
    // Every drawing the control speaks for, changed or not: a colour being dragged restyles the
    // same ones each frame, which keeps it one undo step.
    drawings
        .iter()
        .filter(|drawing| kind.applies(drawing))
        .filter_map(|drawing| {
            let mut style = *drawing.style()?;
            look.apply(drawing, &mut style);
            let mut changed = (*drawing).clone();
            changed.set_style(style);
            Some(changed)
        })
        .collect()
}

/// A pull-down of every one of `all`, for `current`.
fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    min_width: f32,
    all: &[T],
    current: &mut T,
    name: impl Fn(T) -> String,
) {
    let names: Vec<String> = all.iter().map(|one| name(*one)).collect();
    let selected = all.iter().position(|one| one == current).unwrap_or(0);
    if let Some(index) = kit::menu_picker_fitted(ui, min_width, &names, selected, true) {
        *current = all[index];
    }
}

fn toggle(ui: &mut Ui, label: &str, on: &mut bool) {
    if kit::value_chip(ui, label, *on).clicked() {
        *on = !*on;
    }
}

/// The toolbar's style controls for one drawing: colours, thickness and pattern, only those its
/// tool has. Returns the drawing restyled when the user changed something.
pub(super) fn style_controls(ui: &mut Ui, drawing: &Drawing) -> Option<Drawing> {
    let caps = drawing.tool()?.caps();
    let style = *drawing.style()?;
    let mut next: DrawingStyle = style;
    let look = |ui: &mut Ui, next: &mut DrawingStyle, kind: LookKind| {
        if let Some(look) = look_control(ui, &[drawing], kind) {
            look.apply(drawing, next);
        }
    };
    for kind in [
        LookKind::Line,
        LookKind::Fill,
        LookKind::Border,
        LookKind::Text,
    ] {
        look(ui, &mut next, kind);
    }
    if caps.has(Caps::BOX) && has_text(drawing) {
        let names: Vec<String> = FONT_SIZES.iter().map(|size| format!("{size:.0}")).collect();
        let selected = nearest(&FONT_SIZES, style.text.size);
        if let Some(index) = kit::menu_picker_fitted(ui, 56.0, &names, selected, true) {
            next.text.size = FONT_SIZES[index];
        }
        toggle(ui, tr_c!("bold button", "B"), &mut next.text.bold);
        toggle(ui, tr_c!("italic button", "I"), &mut next.text.italic);
    }
    for kind in [LookKind::Width, LookKind::Dash] {
        look(ui, &mut next, kind);
    }
    tool_controls(ui, caps, &mut next);
    let pattern = match drawing.geometry() {
        Some(Geometry::Bars(pattern)) if caps.has(Caps::BARS) => bars_controls(ui, pattern),
        _ => None,
    };
    (next != style || pattern.is_some()).then(|| {
        let mut changed = drawing.clone();
        changed.set_style(next);
        if let Some(pattern) = pattern
            && let Some(geometry) = changed.geometry_mut()
        {
            *geometry = Geometry::Bars(pattern);
        }
        changed
    })
}

/// The settings of its own that a tool keeps at hand.
fn tool_controls(ui: &mut Ui, caps: Caps, style: &mut DrawingStyle) {
    if caps.has(Caps::WAVE) {
        choice(
            ui,
            176.0,
            &Degree::ALL,
            &mut style.pattern.degree,
            |degree| format!("{}  {}", degree.label(), degree.sample()),
        );
        toggle(ui, tr!("Labels"), &mut style.pattern.labels);
    }
    if caps.has(Caps::PATTERN) {
        toggle(ui, tr!("Names"), &mut style.pattern.labels);
        toggle(ui, tr!("Ratios"), &mut style.pattern.ratios);
    }
    if caps.has(Caps::POSITION) {
        toggle(ui, tr!("Compact"), &mut style.position.compact);
        toggle(ui, tr!("Always stats"), &mut style.position.always_stats);
    }
    if caps.has(Caps::VWAP) {
        let source = &mut style.vwap.source;
        choice(ui, 84.0, &PriceSource::ALL, source, |source| {
            labels::price_source(source).to_owned()
        });
    }
    if caps.has(Caps::PROFILE) {
        let volume = &mut style.profile.volume;
        choice(ui, 92.0, &ProfileVolume::ALL, volume, |volume| {
            volume.label().to_owned()
        });
    }
}

/// A bars pattern's mode and reflections, which are its geometry's and not its style's. Returns
/// the pattern when the user changed it.
fn bars_controls(ui: &mut Ui, pattern: &BarsPattern) -> Option<BarsPattern> {
    let mut edited = pattern.clone();
    choice(ui, 112.0, &BarsMode::ALL, &mut edited.mode, |mode| {
        mode.label().to_owned()
    });
    toggle(ui, tr!("Mirrored"), &mut edited.mirrored);
    toggle(ui, tr!("Flipped"), &mut edited.flipped);
    (edited != *pattern).then_some(edited)
}
