mod baseline;
mod cjk;
#[cfg(test)]
mod coverage;
#[cfg(test)]
mod fonts_tests;
mod han_fallback;
#[cfg(test)]
mod scroll_tests;
mod system_fallback;
mod text_fields;
#[cfg(test)]
pub(crate) use coverage::covers;

use crate::model::ChartAppearance;
use crate::model::app_theme::{AppBuiltIn, AppColor, AppPalette};
use crate::model::chart::look::Palette;
use crate::model::editor_theme::{Rgba, contrast::contrast_ratio};
use degenview_market_core::market::quote::ExtendedSession;
use eframe::egui::{self, Color32};

pub use crate::model::app_theme::{AppTheme, THEME_KEY};

/// The colours worn in one appearance, resolved for egui.
pub type Colors = [Color32; AppColor::COUNT];

fn resolve(palette: &AppPalette) -> Colors {
    AppColor::ALL.map(|key| {
        let color = palette.get(key);
        Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a)
    })
}

/// The colours before anything else is worn: the built-in Dark and Light, indexed by
/// [`is_light`].
fn defaults() -> [Colors; 2] {
    [AppBuiltIn::Dark, AppBuiltIn::Light].map(|theme| resolve(&theme.palette()))
}

/// What says which theme is showing: whether the light palette is active (set from the context's
/// resolved theme every frame, so System follows the Mac as it switches), the theme picked in
/// Settings as an index into [`AppTheme::ALL`] (starting at the default, Dark), and the colours
/// worn in each appearance.
///
/// In the app they are process-wide. Under `cfg(test)` every test thread has its own, so a test
/// that switches the theme can never be seen by another that renders, compares pixels or checks
/// the choice while it runs; they all start from Dark.
#[cfg(not(test))]
mod state {
    use super::{AppColor, Color32};
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    static LIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);
    /// Every colour is one word, so reading one while drawing takes no lock.
    static COLORS: LazyLock<[[AtomicU32; AppColor::COUNT]; 2]> = LazyLock::new(|| {
        super::defaults().map(|colors| colors.map(|color| AtomicU32::new(pack(color))))
    });

    fn pack(color: Color32) -> u32 {
        u32::from_le_bytes(color.to_array())
    }

    pub fn color(light: bool, key: AppColor) -> Color32 {
        let [r, g, b, a] = COLORS[usize::from(light)][key.index()]
            .load(Ordering::Relaxed)
            .to_le_bytes();
        Color32::from_rgba_premultiplied(r, g, b, a)
    }

    pub fn set_colors(light: bool, colors: super::Colors) {
        for (slot, color) in COLORS[usize::from(light)].iter().zip(colors) {
            slot.store(pack(color), Ordering::Relaxed);
        }
    }

    pub fn light() -> bool {
        LIGHT_ACTIVE.load(Ordering::Relaxed)
    }
    pub fn set_light(light: bool) {
        LIGHT_ACTIVE.store(light, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod state {
    use super::{AppColor, Color32, Colors};
    use std::cell::{Cell, RefCell};

    thread_local! {
        static LIGHT_ACTIVE: Cell<bool> = const { Cell::new(false) };
        static COLORS: RefCell<[Colors; 2]> = RefCell::new(super::defaults());
    }

    pub fn color(light: bool, key: AppColor) -> Color32 {
        COLORS.with_borrow(|colors| colors[usize::from(light)][key.index()])
    }

    pub fn set_colors(light: bool, colors: Colors) {
        COLORS.with_borrow_mut(|worn| worn[usize::from(light)] = colors);
    }

    pub fn light() -> bool {
        LIGHT_ACTIVE.with(Cell::get)
    }
    pub fn set_light(light: bool) {
        LIGHT_ACTIVE.with(|cell| cell.set(light));
    }
}

/// Puts the theme back to the default when dropped, for a test that switches it: libtest may run
/// several tests on one thread (`--test-threads=1`), and the next must not inherit Light.
#[cfg(test)]
pub(crate) struct RestoreDefaultTheme;

#[cfg(test)]
impl Drop for RestoreDefaultTheme {
    fn drop(&mut self) {
        state::set_light(false);
        let [dark, light] = defaults();
        state::set_colors(false, dark);
        state::set_colors(true, light);
    }
}

/// Every colour worn now, to tell whether a picture drawn earlier still wears them.
pub fn worn() -> Colors {
    AppColor::ALL.map(color)
}

/// The colour worn now.
pub fn color(key: AppColor) -> Color32 {
    state::color(is_light(), key)
}

pub fn is_light() -> bool {
    state::light()
}

/// Picks `dark` or `light` for the active theme.
pub fn pick(dark: Color32, light: Color32) -> Color32 {
    if is_light() { light } else { dark }
}

/// Picks `dark` or `light` for the active theme, for a plain number.
pub fn pick_value(dark: f32, light: f32) -> f32 {
    if is_light() { light } else { dark }
}

pub fn background() -> Color32 {
    color(AppColor::Background)
}
/// The window's chrome, the bars and panels around a chart: the same colour as [`background`],
/// so the page, its toolbars and the showing tab are one surface and only a hairline tells them
/// apart. Named apart so a bar says what it is.
pub fn chrome() -> Color32 {
    background()
}
/// The fill of a sheet, a dialog or a picker over a dimmed window.
pub fn floating() -> Color32 {
    color(AppColor::Floating)
}
pub fn tab_strip() -> Color32 {
    color(AppColor::TabStrip)
}
/// An idle tab's title and price.
pub fn tab_idle_text() -> Color32 {
    color(AppColor::TabIdleText)
}
pub fn surface() -> Color32 {
    color(AppColor::Surface)
}
/// A chart's background when its canvas sets none. The rest of the app keeps [`surface`].
pub fn chart_surface() -> Color32 {
    color(AppColor::ChartBackground)
}
pub fn surface_selected() -> Color32 {
    color(AppColor::SurfaceSelected)
}
pub fn border() -> Color32 {
    color(AppColor::Border)
}
pub fn grid() -> Color32 {
    color(AppColor::Grid)
}
/// `labelColor`.
pub fn text_primary() -> Color32 {
    color(AppColor::TextPrimary)
}
/// `Color.secondary` / `secondaryLabelColor`.
pub fn text_secondary() -> Color32 {
    color(AppColor::TextSecondary)
}
/// `tertiaryLabelColor`.
pub fn text_tertiary() -> Color32 {
    color(AppColor::TextTertiary)
}
/// `NSColor.separatorColor`.
pub fn separator() -> Color32 {
    color(AppColor::Separator)
}
/// `NSColor.textBackgroundColor`: the editor surface.
pub fn editor_background() -> Color32 {
    color(AppColor::Field)
}
/// A pull-down or context menu's fill.
pub fn menu() -> Color32 {
    color(AppColor::Menu)
}
/// A banner or a flyout floating beside a control.
pub fn popover() -> Color32 {
    color(AppColor::Popover)
}
/// The raised plate under a selected segment: a lifted grey on dark, white on light.
pub fn selected_plate() -> Color32 {
    color(AppColor::SelectedPlate)
}
/// The chosen part of a segmented control.
pub fn segment_plate() -> Color32 {
    color(AppColor::Segment)
}
/// Whether `fill` is light enough to want dark text on it.
fn is_light_fill(fill: Color32) -> bool {
    let [r, g, b, _] = fill.to_array();
    u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 > 150_000
}
/// Text and glyphs on [`selected_plate`].
pub fn on_selected_plate() -> Color32 {
    if is_light_fill(selected_plate()) {
        Color32::from_rgb(29, 29, 31)
    } else {
        Color32::WHITE
    }
}
/// The contrast of `ink` over `fill`.
fn contrast_on(ink: Color32, fill: Color32) -> f32 {
    let rgba = |color: Color32| {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        Rgba::new(r, g, b, a)
    };
    contrast_ratio(rgba(ink), rgba(fill))
}
/// Whether `ink` can be read on `fill`.
fn reads_on(ink: Color32, fill: Color32) -> bool {
    contrast_on(ink, fill) >= 3.0
}
/// Strong text and glyphs painted straight on `fill`, a chart's own background or a heatmap's
/// tile, which need not be as light or as dark as the window: [`text_primary`] where it reads
/// there, else whichever of white and near-black stands out more.
pub fn text_on(fill: Color32) -> Color32 {
    let dark = Color32::from_gray(22);
    if reads_on(text_primary(), fill) {
        text_primary()
    } else if contrast_on(dark, fill) > contrast_on(Color32::WHITE, fill) {
        dark
    } else {
        Color32::WHITE
    }
}

/// [`text_on`]'s `ink` at `opacity`, for the quieter words on `fill`, and `ink` itself where
/// dimming it would leave them hard to read.
pub fn dimmed_on(ink: Color32, fill: Color32, opacity: f32) -> Color32 {
    let dimmed = with_alpha(ink, opacity);
    if reads_on(dimmed, fill) { dimmed } else { ink }
}
/// [`text_primary`], [`text_secondary`] and [`text_tertiary`] for what is painted straight on
/// `fill`, a chart's own background: the theme's where its text reads there, else shades of the
/// ink that does. The first two always read. So does the third, unless it is the theme's own,
/// which is as faint there as the theme makes it.
pub fn inks_on(fill: Color32) -> [Color32; 3] {
    let strong = text_on(fill);
    // On a mid grey the theme's text can read where its quieter ones do not.
    if strong == text_primary() && reads_on(text_secondary(), fill) {
        [strong, text_secondary(), text_tertiary()]
    } else {
        [
            strong,
            dimmed_on(strong, fill, 0.7),
            dimmed_on(strong, fill, 0.5),
        ]
    }
}
/// What a control with no plate of its own is drawn in: the window's inks, or those that read on the
/// chart it is painted over, which need not be as light or as dark as the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlInk {
    /// At rest.
    pub quiet: Color32,
    /// Set apart from the resting ones.
    pub strong: Color32,
}

impl ControlInk {
    /// On the window's own surfaces.
    pub fn window() -> Self {
        Self {
            quiet: text_secondary(),
            strong: text_primary(),
        }
    }

    /// On `fill`, a chart's own background.
    pub fn on(fill: Color32) -> Self {
        let [strong, quiet, _] = inks_on(fill);
        Self { quiet, strong }
    }

    /// [`Self::on`] `fill`, at rest in the colour of the `label`s beside it where that reads. It may
    /// not: their colour is the user's to set, and by default the theme's on any background.
    pub fn beside(label: Color32, fill: Color32) -> Self {
        let own = Self::on(fill);
        Self {
            quiet: if reads_on(label, fill) {
                label
            } else {
                own.quiet
            },
            ..own
        }
    }

    /// The strong ink at `alpha` (0 to 255): [`ink`] wherever the theme's own text reads.
    pub fn wash(self, alpha: u8) -> Color32 {
        if self.strong == text_primary() {
            ink(alpha)
        } else {
            with_alpha_byte(self.strong, alpha)
        }
    }

    /// The fill behind a control: none at rest, more while it is pressed or its menu is `open`
    /// than under the pointer.
    pub fn fill(self, response: &egui::Response, open: bool) -> Color32 {
        if open || response.is_pointer_button_down_on() {
            self.wash(26)
        } else if response.hovered() {
            self.wash(14)
        } else {
            Color32::TRANSPARENT
        }
    }
}

/// Text and glyphs on a fill of [`text_primary`].
pub fn on_primary() -> Color32 {
    if is_light_fill(text_primary()) {
        Color32::from_gray(22)
    } else {
        Color32::WHITE
    }
}
/// The grey that marks a selected or switched-on surface (a chip, tile, row or toggle) where the
/// system blue used to. Glyphs and text on it use [`text_primary`].
pub fn selected_tint(hovered: bool) -> Color32 {
    ink(if hovered { 38 } else { 28 })
}
/// The hairline around a [`selected_tint`] surface.
pub fn selected_stroke() -> egui::Stroke {
    egui::Stroke::new(1.0, ink(if is_light() { 56 } else { 70 }))
}
/// A bordered push button or stepper's bezel (`controlColor`).
pub fn control_fill() -> Color32 {
    color(AppColor::Control)
}
/// `NSColor.windowBackgroundColor`: the gutter.
pub fn gutter_background() -> Color32 {
    background()
}
/// Rises and buys.
pub fn up() -> Color32 {
    color(AppColor::Up)
}
/// Falls and sells.
pub fn down() -> Color32 {
    color(AppColor::Down)
}
pub fn accent() -> Color32 {
    color(AppColor::Accent)
}
/// [`candle_colors`] as the bar renderer takes them.
pub fn candle_palette(appearance: &ChartAppearance) -> Palette {
    let (up, down) = candle_colors(appearance);
    Palette::new(up, down)
}
/// The up and down colours `appearance` draws with: the ones picked for the chart, else the
/// theme's candle colours.
pub fn candle_colors(appearance: &ChartAppearance) -> ([u8; 3], [u8; 3]) {
    let of = |picked: Option<[u8; 3]>, key| {
        picked.unwrap_or_else(|| {
            let [r, g, b, _] = color(key).to_array();
            [r, g, b]
        })
    };
    (
        of(appearance.bullish, AppColor::CandleUp),
        of(appearance.bearish, AppColor::CandleDown),
    )
}

/// The editor's unsaved-change marks: a bar for added lines, a wedge for deleted ones, a blue bar
/// for modified ones. Muted so they sit beside the code rather than over it, and each pair keeps
/// its contrast on the gutter in both appearances.
pub fn editor_diff_added() -> Color32 {
    pick(
        Color32::from_rgb(63, 185, 96),
        Color32::from_rgb(30, 140, 62),
    )
}
pub fn editor_diff_deleted() -> Color32 {
    pick(
        Color32::from_rgb(236, 90, 82),
        Color32::from_rgb(207, 34, 46),
    )
}
pub fn editor_diff_modified() -> Color32 {
    pick(
        Color32::from_rgb(76, 156, 255),
        Color32::from_rgb(0, 102, 214),
    )
}
/// Row tints in the diff preview: green for current lines, red for saved ones (the modified
/// colour marks the gutter only; a modified hunk's two sides are still saved/current).
pub fn editor_diff_added_background() -> Color32 {
    with_alpha(editor_diff_added(), pick_alpha(0.16, 0.14))
}
pub fn editor_diff_deleted_background() -> Color32 {
    with_alpha(editor_diff_deleted(), pick_alpha(0.16, 0.12))
}
/// The debugger's marks in the editor. A breakpoint is red, as everywhere; one that is switched off
/// or cannot resolve is muted. The line the script is stopped on is amber, a caller's line (picked in
/// the call stack) the same at a lower strength, and a failure red.
pub fn editor_breakpoint() -> Color32 {
    pick(
        Color32::from_rgb(236, 90, 82),
        Color32::from_rgb(207, 34, 46),
    )
}
pub fn editor_breakpoint_muted() -> Color32 {
    pick(
        Color32::from_rgb(132, 134, 142),
        Color32::from_rgb(150, 152, 160),
    )
}
pub fn editor_debug_line() -> Color32 {
    pick(
        Color32::from_rgb(255, 196, 41),
        Color32::from_rgb(184, 124, 0),
    )
}
pub fn editor_debug_line_background() -> Color32 {
    with_alpha(editor_debug_line(), pick_alpha(0.17, 0.2))
}
pub fn editor_debug_caller_background() -> Color32 {
    with_alpha(editor_debug_line(), pick_alpha(0.08, 0.1))
}
pub fn editor_debug_error_background() -> Color32 {
    with_alpha(editor_breakpoint(), pick_alpha(0.2, 0.14))
}
/// The profiler's marks in the editor. A bar runs from a cool slate, for a line that does little
/// itself, to a warm orange, for one where the script's time goes; the hovered code block is a faint
/// wash of the warm end, and a flame marks the hottest lines.
pub fn profiler_heat(heat: f32) -> Color32 {
    let cool = pick(
        Color32::from_rgb(112, 124, 146),
        Color32::from_rgb(138, 150, 170),
    );
    let warm = pick(
        Color32::from_rgb(255, 138, 48),
        Color32::from_rgb(222, 96, 12),
    );
    cool.lerp_to_gamma(warm, heat.clamp(0.0, 1.0))
}
/// A caution in the profiler's words (a stale or partial profile): amber on dark, a darker amber on
/// light, where yellow text cannot be read.
pub fn profiler_caution() -> Color32 {
    pick(YELLOW, Color32::from_rgb(166, 104, 0))
}
pub fn profiler_track() -> Color32 {
    ink(pick_alpha_byte(14, 16))
}
pub fn profiler_block() -> Color32 {
    with_alpha(profiler_heat(1.0), pick_alpha(0.10, 0.09))
}
pub fn profiler_flame() -> Color32 {
    profiler_heat(1.0)
}
fn pick_alpha_byte(dark: u8, light: u8) -> u8 {
    if is_light() { light } else { dark }
}
fn pick_alpha(dark: f32, light: f32) -> f32 {
    if is_light() { light } else { dark }
}

/// Corporate events on a chart, in TradingView's colours: results (grey, as TradingView draws a
/// release with no surprise to colour it), a dividend and a split. Data colours, not accents.
pub fn event_earnings() -> Color32 {
    pick(
        Color32::from_rgb(165, 170, 180),
        Color32::from_rgb(98, 104, 114),
    )
}
pub fn event_dividend() -> Color32 {
    pick(
        Color32::from_rgb(74, 144, 255),
        Color32::from_rgb(33, 98, 214),
    )
}
pub fn event_split() -> Color32 {
    pick(
        Color32::from_rgb(179, 157, 219),
        Color32::from_rgb(116, 82, 178),
    )
}

/// The bolt of the newest story, in TradingView's purple.
pub fn event_news() -> Color32 {
    pick(
        Color32::from_rgb(171, 99, 214),
        Color32::from_rgb(126, 34, 206),
    )
}

/// The ring of an economic release marked as important, in TradingView's red.
pub fn event_release() -> Color32 {
    pick(
        Color32::from_rgb(242, 54, 69),
        Color32::from_rgb(214, 40, 57),
    )
}

/// The ring of a release of medium importance, and its bars: amber.
pub fn event_release_medium() -> Color32 {
    pick(
        Color32::from_rgb(255, 167, 38),
        Color32::from_rgb(199, 119, 0),
    )
}

/// The line down the plot at a release, unless a colour is picked.
pub fn event_break() -> Color32 {
    pick(
        Color32::from_rgb(90, 93, 102),
        Color32::from_rgb(120, 123, 134),
    )
}

pub const EMA: Color32 = Color32::from_rgb(255, 165, 0);
pub const BOLLINGER: Color32 = Color32::from_rgb(0, 200, 255);
/// Marks a time-travelled chart: replay bar, plot border and badge.
pub const REPLAY: Color32 = Color32::from_rgb(255, 149, 0);

pub fn install(ctx: &egui::Context, theme: AppTheme) {
    install_styles(ctx);
    apply(ctx, theme);
}

/// Fonts, spacing and colours for a context that only draws, a snapshot's. It follows the theme
/// the app shows now and, unlike [`install`], never changes the app's own palette.
pub fn install_offscreen(ctx: &egui::Context) {
    install_styles(ctx);
    ctx.set_theme(if is_light() {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
}

/// Takes the colours worn in a dark and in a light appearance, and gives them to `ctx`. Asking
/// the windows for a frame is the caller's ([`crate::host::wake_all`]).
pub fn wear(ctx: Option<&egui::Context>, dark: &AppPalette, light: &AppPalette) {
    state::set_colors(false, resolve(dark));
    state::set_colors(true, resolve(light));
    if let Some(ctx) = ctx {
        set_visuals(ctx);
    }
}

fn install_styles(ctx: &egui::Context) {
    install_fonts(ctx);
    text_fields::install(ctx);
    set_visuals(ctx);
}

/// egui's colours and shapes for both appearances, from the colours worn.
fn set_visuals(ctx: &egui::Context) {
    for egui_theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.set_visuals_of(egui_theme, visuals(egui_theme));
        ctx.style_mut_of(egui_theme, |style| {
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(9.0, 5.0);
            style.spacing.interact_size.y = 26.0;
            style.visuals.widgets.inactive.corner_radius = 6.0.into();
            style.visuals.widgets.hovered.corner_radius = 6.0.into();
            style.visuals.widgets.active.corner_radius = 6.0.into();
            // egui 0.37 raised these two defaults (from 2); frames and open menus keep their shape.
            style.visuals.widgets.noninteractive.corner_radius = 2.0.into();
            style.visuals.widgets.open.corner_radius = 2.0.into();
            // New in egui 0.37 and on by default: with it a scroll position set from code past the
            // end is shown there and springs back, so a jump to the last row bounces.
            style.spacing.scroll.kinetic.rubber_band = false;
        });
    }
}

/// Switches to `theme`; System follows the Mac's appearance.
pub fn apply(ctx: &egui::Context, theme: AppTheme) {
    ctx.set_theme(match theme {
        AppTheme::System => egui::ThemePreference::System,
        AppTheme::Light => egui::ThemePreference::Light,
        AppTheme::Dark => egui::ThemePreference::Dark,
    });
    sync(ctx);
}

/// Points the palette at the context's resolved theme. Called at the top of every frame.
pub fn sync(ctx: &egui::Context) {
    state::set_light(ctx.theme() == egui::Theme::Light);
}

/// egui's own colours for one appearance, from the theme worn in it.
fn visuals(theme: egui::Theme) -> egui::Visuals {
    let light = theme == egui::Theme::Light;
    let mut visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    let of = |key| state::color(light, key);
    let text = of(AppColor::TextPrimary);
    let border = egui::Stroke::new(1.0, of(AppColor::Border));
    let accent = of(AppColor::Accent);
    visuals.override_text_color = Some(text);
    visuals.panel_fill = of(AppColor::Background);
    visuals.window_fill = of(AppColor::Floating);
    visuals.window_stroke = border;
    visuals.extreme_bg_color = of(AppColor::Field);
    visuals.faint_bg_color = of(AppColor::Surface);
    visuals.selection.bg_fill = if light {
        accent.gamma_multiply(0.35)
    } else {
        accent
    };
    visuals.selection.stroke.color = if light { accent } else { Color32::WHITE };
    visuals.hyperlink_color = SYSTEM_ACCENT;
    visuals.widgets.noninteractive.bg_fill = of(AppColor::Surface);
    visuals.widgets.noninteractive.bg_stroke = border;
    visuals.widgets.noninteractive.fg_stroke.color = text;
    visuals.widgets.inactive.bg_fill = of(AppColor::Widget);
    visuals.widgets.inactive.weak_bg_fill = of(AppColor::Widget);
    visuals.widgets.inactive.bg_stroke = border;
    visuals.widgets.inactive.fg_stroke.color = text;
    visuals.widgets.hovered.bg_fill = of(AppColor::WidgetHovered);
    visuals.widgets.hovered.weak_bg_fill = of(AppColor::WidgetHovered);
    visuals.widgets.hovered.fg_stroke.color = text;
    visuals.widgets.active.bg_fill = of(AppColor::WidgetActive);
    visuals.widgets.active.weak_bg_fill = of(AppColor::WidgetActive);
    visuals.widgets.active.fg_stroke.color = text;
    visuals.window_corner_radius = 8.0.into();
    visuals
}

// MARK: Pine Studio tokens (Swift dark appearance: macOS system colours, quaternary fills)

pub const YELLOW: Color32 = Color32::from_rgb(255, 214, 10);
pub const ORANGE: Color32 = Color32::from_rgb(255, 159, 10);
/// The pre market (TradingView's orange) and the post market (TradingView's blue: data colour,
/// the one place blue is used).
pub const PRE_MARKET: Color32 = ORANGE;
pub const POST_MARKET: Color32 = Color32::from_rgb(41, 98, 255);
/// The night session (TradingView's purple).
pub const OVERNIGHT: Color32 = Color32::from_rgb(142, 36, 170);

/// The colour of a price traded outside the regular session.
pub fn extended_session(session: ExtendedSession) -> Color32 {
    match session {
        ExtendedSession::Pre => PRE_MARKET,
        ExtendedSession::Post => POST_MARKET,
        ExtendedSession::Overnight => OVERNIGHT,
    }
}
pub const WIN: Color32 = Color32::from_rgb(0x26, 0xA6, 0x9A);
pub const LOSS: Color32 = Color32::from_rgb(0xEF, 0x53, 0x50);

/// The label colour at `alpha` (0–255): white on dark, black on light. The `.quaternary`
/// family of fills and hover washes.
pub fn ink(alpha: u8) -> Color32 {
    let ink = color(AppColor::Ink);
    Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), alpha)
}

/// `Color.quaternary` ≈ 0.18, `.quaternary.opacity(0.45)` ≈ 0.08 of the label colour (light
/// windows need a touch less to read the same).
pub fn quaternary(opacity: f32) -> Color32 {
    let full = if is_light() { 30.0 } else { 46.0 };
    ink((full * opacity.clamp(0.0, 1.0)).round() as u8)
}

/// The fill of a settings card: a few alpha steps of the ink, so it sits on `chrome` and on
/// `background` alike. Edges and a top highlight define it more than the fill does.
pub fn card_fill(hovered: bool) -> Color32 {
    let alpha = match (is_light(), hovered) {
        (false, false) => 11,
        (false, true) => 15,
        (true, false) => 7,
        (true, true) => 11,
    };
    ink(alpha)
}

/// The hairline around a settings card; it lifts a little under the pointer.
pub fn card_border(hovered: bool) -> Color32 {
    ink(if hovered { 40 } else { 30 })
}

/// An inset well, darker than the card it sits on: the off track of a switch.
pub fn well_fill() -> Color32 {
    pick(Color32::from_black_alpha(70), ink(26))
}

pub fn with_alpha(color: Color32, opacity: f32) -> Color32 {
    with_alpha_byte(color, (255.0 * opacity.clamp(0.0, 1.0)).round() as u8)
}

/// [`with_alpha`] with the alpha as a byte (0 to 255), as the chart and drawing layers write it.
pub fn with_alpha_byte(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// The macOS system colours the app uses for code-like values outside the editor: sample code in
/// empty states, the debugger's value types, status text. The editor's own colours are its theme's
/// (`ui::editor_appearance`).
pub mod syntax {
    use super::{Color32, pick};

    macro_rules! system {
        ($($(#[$doc:meta])* $name:ident: $dark:expr, $light:expr;)*) => {$(
            $(#[$doc])*
            pub fn $name() -> Color32 {
                let (dark, light): ((u8, u8, u8), (u8, u8, u8)) = ($dark, $light);
                pick(
                    Color32::from_rgb(dark.0, dark.1, dark.2),
                    Color32::from_rgb(light.0, light.1, light.2),
                )
            }
        )*};
    }

    system! {
        /// `systemPurple`.
        keyword: (0xBF, 0x5A, 0xF2), (0xAF, 0x52, 0xDE);
        /// `systemBlue`.
        function: (0x0A, 0x84, 0xFF), (0x00, 0x7A, 0xFF);
        /// `systemGreen`.
        variable: (0x30, 0xD1, 0x58), (0x28, 0xA7, 0x45);
        /// `systemOrange`.
        number: (0xFF, 0x9F, 0x0A), (0xE8, 0x80, 0x00);
        /// `systemRed`.
        string: (0xFF, 0x45, 0x3A), (0xFF, 0x3B, 0x30);
    }
}

/// macOS's default system accent (`Color.accentColor`), which the Swift Pine Studio uses for
/// selection, tabs and links. The rest of the Rust app keeps its own `ACCENT`.
pub const SYSTEM_ACCENT: Color32 = Color32::from_rgb(10, 132, 255);

/// Puts Inter (bundled, the same on every platform) first in the proportional family and the macOS
/// system monospace font (SF Mono) first in the monospace one. The fonts egui ships stay as glyph
/// fallbacks, and a machine without SF Mono simply keeps them. STIX Two Math and Apple Symbols go last
/// in both families so characters the others lack — "𝓑𝓾𝔂" and other math alphanumerics, arrows,
/// geometric shapes — draw instead of showing tofu squares. A language written in Han characters adds
/// the system's font for them, and the languages' own names have a bundled one (`cjk`). Devanagari
/// (Hindi) has a bundled font, whatever the language, so a name typed in it draws too.
fn base_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("inter".to_owned(), bundled_ui_font());
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".to_owned());
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNSMono.ttf") {
        fonts.font_data.insert(
            "sf-mono".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "sf-mono".to_owned());
    }
    for (name, path) in [
        (
            "stix-math",
            "/System/Library/Fonts/Supplemental/STIXTwoMath.otf",
        ),
        ("apple-symbols", "/System/Library/Fonts/Apple Symbols.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                name.to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push(name.to_owned());
            }
        }
    }
    if let Some(data) = cjk::system_font(crate::i18n::current(), INTER) {
        fonts
            .font_data
            .insert("han".to_owned(), std::sync::Arc::new(data));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("han".to_owned());
        }
    }
    add_language_names_fallback(&mut fonts);
    add_devanagari_fallback(&mut fonts);
    add_symbol_fallback(&mut fonts);
    add_semibold_family(&mut fonts);
    fonts
}

const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");

/// Inter Regular (`assets/fonts`, SIL OFL 1.1; the licence and where the file comes from are in
/// `assets/fonts/README.md`): the font of the app's text on every platform.
///
/// Drawn unhinted: on a 1x screen egui's grid-fitting rounds Inter's x-height and cap height up to
/// whole pixels (a 13 px line gains a pixel of height and some weight), so text looks stretched
/// compared with a 2x screen. Unhinted keeps the font's own proportions at any scale.
pub fn bundled_ui_font() -> std::sync::Arc<egui::FontData> {
    static FONT: std::sync::OnceLock<std::sync::Arc<egui::FontData>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        std::sync::Arc::new(egui::FontData::from_static(INTER).tweak(egui::FontTweak {
            hinting: Some(false),
            ..Default::default()
        }))
    })
    .clone()
}

const SEMIBOLD_FAMILY: &str = "ui-semibold";

/// The family of the chart axes' bold labels: Inter SemiBold (`assets/fonts`, the same release as the
/// Regular and unhinted like it), then the proportional family for the characters it lacks. Called
/// once every fallback is in that family.
fn add_semibold_family(fonts: &mut egui::FontDefinitions) {
    const SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
    const FONT: &str = "inter-semibold";
    let data = egui::FontData::from_static(SEMIBOLD).tweak(egui::FontTweak {
        hinting: Some(false),
        ..Default::default()
    });
    fonts
        .font_data
        .insert(FONT.to_owned(), std::sync::Arc::new(data));
    let mut chain = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    chain.insert(0, FONT.to_owned());
    fonts
        .families
        .insert(egui::FontFamily::Name(SEMIBOLD_FAMILY.into()), chain);
}

/// The app's font in semibold at `size`, as `ctx` can draw it: the proportional font where the app's
/// fonts were never installed (a test), since egui panics on a family it does not know.
pub fn semibold(ctx: &egui::Context, size: f32) -> egui::FontId {
    let named = egui::FontFamily::Name(SEMIBOLD_FAMILY.into());
    let family = if ctx.fonts(|fonts| fonts.families().contains(&named)) {
        named
    } else {
        egui::FontFamily::Proportional
    };
    egui::FontId::new(size, family)
}

/// The app's fonts without the editor's choice, read from the system once.
fn system_fonts() -> &'static egui::FontDefinitions {
    static FONTS: std::sync::OnceLock<egui::FontDefinitions> = std::sync::OnceLock::new();
    FONTS.get_or_init(base_fonts)
}

/// What the editor's code family starts with.
#[derive(Clone)]
pub enum EditorFontSource {
    /// The system's monospace font alone.
    System,
    /// The font that ships with the app: JetBrains Mono, the default.
    Bundled,
    /// A font a person picked, read from its file.
    File(std::sync::Arc<egui::FontData>),
}

/// JetBrains Mono NL Regular (`assets/fonts`, SIL OFL 1.1; the licence and where the file comes from
/// are in `assets/fonts/README.md`): the font of the editor's code unless a person picks another. The
/// NL build has no ligatures, which the editor could not switch on or off.
pub fn bundled_editor_font() -> std::sync::Arc<egui::FontData> {
    static FONT: std::sync::OnceLock<std::sync::Arc<egui::FontData>> = std::sync::OnceLock::new();
    const JETBRAINS_MONO: &[u8] =
        include_bytes!("../../../assets/fonts/JetBrainsMonoNL-Regular.ttf");
    FONT.get_or_init(|| std::sync::Arc::new(egui::FontData::from_static(JETBRAINS_MONO)))
        .clone()
}

/// The app's fonts plus the family the editor's code is set in: the editor's font first, then the
/// monospace font and its fallbacks, so a character the editor's font lacks (an arrow, a symbol) still
/// draws. The family is always defined, so naming it can never fail.
fn font_definitions(editor: &EditorFontSource) -> egui::FontDefinitions {
    let mut fonts = system_fonts().clone();
    let mut chain = fonts
        .families
        .get(&egui::FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let data = match editor {
        EditorFontSource::System => None,
        EditorFontSource::Bundled => Some(bundled_editor_font()),
        EditorFontSource::File(data) => Some(data.clone()),
    };
    if let Some(data) = data {
        // A font a person picked comes first and the built-in one next, so a character it lacks
        // draws in the font the editor is meant to look like before the system's fallbacks.
        if matches!(editor, EditorFontSource::File(_)) {
            fonts
                .font_data
                .insert(EDITOR_FALLBACK.to_owned(), bundled_editor_font());
            chain.insert(0, EDITOR_FALLBACK.to_owned());
        }
        fonts.font_data.insert(EDITOR_FONT.to_owned(), data);
        chain.insert(0, EDITOR_FONT.to_owned());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name(EDITOR_FAMILY.into()), chain);
    fonts
}

const EDITOR_FONT: &str = "editor-code-font";
const EDITOR_FALLBACK: &str = "editor-code-fallback";
use crate::ui::editor_appearance::EDITOR_FAMILY;

/// The app's fonts with the bundled editor font, which is what the editor is in until the host says
/// otherwise: so a context that never hears from the host (a snapshot, a test) draws the default.
fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions(&EditorFontSource::Bundled));
    install_font_fallbacks(ctx);
}

/// The system's fonts for the characters no installed font has, found when one is first drawn:
/// Han, kana and Hangul in the regional form the system writes (`han_fallback`), then every other
/// writing system, such as Arabic, Hebrew or Thai (`system_fallback`). Replaces the context's
/// providers, so installing again changes nothing; fonts the editor's choice changes keep it, which
/// only `set_fonts` does.
fn install_font_fallbacks(ctx: &egui::Context) {
    ctx.set_font_providers(vec![han_fallback::provider(), system_fallback::provider()]);
}

/// Sets the font the editor's code is drawn in. egui compares the new fonts to the old byte for byte, so
/// this is called when the choice changes, not every frame.
pub fn install_editor_font(ctx: &egui::Context, font: &EditorFontSource) {
    ctx.set_fonts(font_definitions(font));
}

/// The characters of the languages' own names that no other font is sure to have, in both families:
/// the language picker lists them whatever language is in use.
fn add_language_names_fallback(fonts: &mut egui::FontDefinitions) {
    fonts.font_data.insert(
        "language-names".to_owned(),
        std::sync::Arc::new(cjk::language_names_font(INTER)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("language-names".to_owned());
    }
}

/// Noto Sans Devanagari (`assets/fonts`, SIL OFL 1.1) in both families. It is whole and bundled: it
/// is small, the same on every platform, and its conjunct and vowel-sign rules are what egui's shaper
/// needs. Unhinted like Inter, and moved onto Inter's baseline.
fn add_devanagari_fallback(fonts: &mut egui::FontDefinitions) {
    const DEVANAGARI: &[u8] =
        include_bytes!("../../../assets/fonts/NotoSansDevanagari-Regular.ttf");
    let y_offset_factor = baseline::baseline_offset(DEVANAGARI, 0, INTER).unwrap_or_default();
    let data = egui::FontData::from_static(DEVANAGARI).tweak(egui::FontTweak {
        hinting: Some(false),
        y_offset_factor,
        ..Default::default()
    });
    fonts
        .font_data
        .insert("devanagari".to_owned(), std::sync::Arc::new(data));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("devanagari".to_owned());
    }
}

/// A subset of Noto Sans Symbols 2 (`assets/fonts`), the last fallback in both families. Neither
/// egui's bundled fonts nor a Linux or Windows install can be counted on to have "▲", "✔" or "★",
/// which a Pine `plotchar`, a label or a text drawing may use.
fn add_symbol_fallback(fonts: &mut egui::FontDefinitions) {
    const SYMBOLS: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSymbols2-subset.ttf");
    fonts.font_data.insert(
        "noto-symbols".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(SYMBOLS)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("noto-symbols".to_owned());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_on_a_fill_of_any_colour_can_be_read() {
        let _theme = RestoreDefaultTheme;
        let steps = [0, 51, 102, 128, 153, 204, 255];
        for theme in AppBuiltIn::ALL {
            wear(None, &theme.palette(), &theme.palette());
            for r in steps {
                for g in steps {
                    for b in steps {
                        let fill = Color32::from_rgb(r, g, b);
                        let [strong, quiet, _] = inks_on(fill);
                        // Labels in the theme's colour, and ones hidden in the background's.
                        let beside = [text_secondary(), fill]
                            .map(|label| ControlInk::beside(label, fill).quiet);
                        for ink in [text_on(fill), strong, quiet].into_iter().chain(beside) {
                            let ratio = contrast_on(ink, fill);
                            assert!(ratio >= 3.0, "{theme:?}, {ink:?} on {fill:?}: {ratio}");
                        }
                    }
                }
            }
        }
    }

    use super::*;

    /// On egui's own fonts alone, with nothing from the system, as on a bare Linux install.
    #[test]
    fn the_bundled_symbols_draw_without_any_system_font() {
        let draws = |with_fallback: bool| {
            let mut fonts = egui::FontDefinitions::default();
            if with_fallback {
                add_symbol_fallback(&mut fonts);
            }
            let ctx = egui::Context::default();
            ctx.set_fonts(fonts);
            let mut output = ctx.run_ui(Default::default(), |_| {});
            output.textures_delta.clear();
            let mut missing = Vec::new();
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                let font = egui::FontId::new(14.0, family);
                let tofu = ctx.fonts_mut(|fonts| fonts.glyph_width(&font, '\u{10FFFF}'));
                for symbol in "▲▼●■◆★☆✔✖⬆⬇⚠☑".chars() {
                    let width = ctx.fonts_mut(|fonts| fonts.glyph_width(&font, symbol));
                    if width <= 0.0 || width == tofu {
                        missing.push(symbol);
                    }
                }
            }
            missing
        };
        assert!(
            !draws(false).is_empty(),
            "egui's own fonts now have every symbol: the bundled font may be dropped"
        );
        assert_eq!(draws(true), Vec::<char>::new());
    }

    #[test]
    fn math_alphanumerics_have_a_fallback_glyph_in_both_families() {
        if !std::path::Path::new("/System/Library/Fonts/Supplemental/STIXTwoMath.otf").exists() {
            return;
        }
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            let font = egui::FontId::new(14.0, family);
            let width = ctx.fonts_mut(|fonts| fonts.glyph_width(&font, '𝓑'));
            let missing = ctx.fonts_mut(|fonts| fonts.glyph_width(&font, '\u{10FFFF}'));
            assert!(width > 0.0 && width != missing);
        }
    }

    /// A tiny price's zero count (`0.0₅278`) is drawn with these, in the proportional font of
    /// the price axis and in the monospace one (SF Mono has none, so a fallback must).
    #[test]
    fn the_zero_count_subscripts_have_a_glyph_in_both_families() {
        if !std::path::Path::new("/System/Library/Fonts/SFNSMono.ttf").exists() {
            return;
        }
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            let font = egui::FontId::new(14.0, family);
            let missing = ctx.fonts_mut(|fonts| fonts.glyph_width(&font, '\u{10FFFF}'));
            for digit in '₀'..='₉' {
                let width = ctx.fonts_mut(|fonts| fonts.glyph_width(&font, digit));
                assert!(width > 0.0 && width != missing, "{digit} in {font:?}");
            }
        }
    }

    #[test]
    fn the_palette_follows_the_resolved_theme() {
        let _theme = RestoreDefaultTheme;
        let ctx = egui::Context::default();
        install(&ctx, AppTheme::Light);
        assert!(is_light());
        assert_eq!(
            surface(),
            resolve(&AppBuiltIn::Light.palette())[AppColor::Surface.index()]
        );
        assert_eq!(ink(255), Color32::BLACK);
        apply(&ctx, AppTheme::Dark);
        assert!(!is_light());
        assert_eq!(
            text_primary(),
            resolve(&AppBuiltIn::Dark.palette())[AppColor::TextPrimary.index()]
        );
        assert_eq!(ink(255), Color32::WHITE);
    }
}
