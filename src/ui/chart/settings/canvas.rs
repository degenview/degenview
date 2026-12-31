//! The Canvas page of the chart settings: the background, grid, separators, crosshair,
//! watermark, scales, on-chart buttons and margins. Each control writes straight into the chart's
//! [`ChartCanvas`], so the chart behind the sheet changes as the control does. Nothing here
//! touches the market data, the bars or a script: it is the look of the page the chart is drawn on.
//!
//! A colour left unset follows the app theme (the swatch shows what it follows); once picked it
//! stays through theme changes until "Reset" hands it back.

use super::style::{color_control, int_row, number_field, reset_once_set};
use crate::i18n::tr;
use crate::model::ChartCanvas;
use crate::model::chart::canvas::{
    BackgroundMode, ButtonVisibility, ChartMargins, LINE_WIDTHS, LineAppearance, PriceMarkStyle,
    ScaleTextSize, WatermarkMode,
};
use crate::model::chart::kind::{LineDash, Rgba};
use crate::ui::chart::canvas::{self, CanvasStyle, Fill};
use crate::ui::chart::card::ChartCard;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::theme;
use eframe::egui::color_picker::Alpha;
use eframe::egui::{self, Id, Sense, Stroke, StrokeKind, Ui, vec2};

/// The width of a switch: the column rows without one keep free (or put a preview in), so the
/// controls of every row line up on the right.
const SWITCH_COLUMN: f32 = 36.0;

/// Room kept for the controls of a card that holds several.
const WIDE: f32 = 330.0;

/// The vertical rhythm used by the Appearance page between its setting cards.
const CARD_SPACING: f32 = 8.0;

/// A theme default as the `Rgba` a swatch shows.
fn swatch(color: egui::Color32) -> Rgba {
    color.to_srgba_unmultiplied()
}

/// Draw a section heading without letting its tight title/subtitle spacing leak into the cards
/// below it. Appearance restores this spacing after its heading, so Canvas does the same for each
/// of its sections.
fn section_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    card::section_title(ui, title, subtitle);
    ui.spacing_mut().item_spacing.y = CARD_SPACING;
}

/// What the page draws for `card`. `has_panes` is whether the chart has script panes: the
/// separator setting has nothing to style without them. `beside_reset` draws what sits next to
/// the reset button.
pub fn show(
    ui: &mut Ui,
    card: &mut ChartCard,
    id: Id,
    beside_reset: impl FnOnce(&mut Ui, &mut ChartCard),
) {
    let has_panes = card.pane_count() > 0;
    ui.spacing_mut().item_spacing.y = CARD_SPACING;
    let defaults = CanvasStyle::resolve(&ChartCanvas::default());
    let (up, down) = theme::candle_colors(&card.appearance());
    let up_down = [up, down].map(|[r, g, b]| egui::Color32::from_rgb(r, g, b));
    let canvas = &mut card.appearance_mut().canvas;

    section_title(
        ui,
        tr!("Chart basic styles"),
        Some(tr!(
            "The page the chart is drawn on. Colors you leave alone follow the app theme."
        )),
    );
    background_row(ui, canvas, &defaults);
    grid_row(
        ui,
        tr!("Vertical grid lines"),
        tr!("Drawn on the time axis' labels."),
        Icon::SplitColumns,
        &mut canvas.vertical_grid,
        swatch(
            defaults
                .vertical_grid
                .map_or(egui::Color32::GRAY, |line| line.stroke.color),
        ),
    );
    grid_row(
        ui,
        tr!("Horizontal grid lines"),
        tr!("Drawn on the price axis' labels."),
        Icon::List,
        &mut canvas.horizontal_grid,
        swatch(
            defaults
                .horizontal_grid
                .map_or(egui::Color32::GRAY, |line| line.stroke.color),
        ),
    );
    separator_row(
        ui,
        id,
        &mut canvas.pane_separator,
        swatch(
            defaults
                .separator
                .map_or(egui::Color32::GRAY, |line| line.stroke.color),
        ),
        has_panes,
    );
    crosshair_row(
        ui,
        id,
        &mut canvas.crosshair,
        swatch(defaults.crosshair.stroke.color),
    );
    watermark_row(ui, canvas, swatch(defaults.watermark));

    ui.add_space(16.0);
    section_title(ui, tr!("Scales"), Some(tr!("The price and time axes.")));
    scales_rows(ui, canvas, &defaults, up_down, id);

    ui.add_space(16.0);
    section_title(
        ui,
        tr!("Buttons"),
        Some(tr!(
            "Hiding a button group hides only the buttons: the wheel, the trackpad and the keyboard still work."
        )),
    );
    button_rows(ui, canvas);

    ui.add_space(16.0);
    section_title(
        ui,
        tr!("Margins"),
        Some(tr!("The room around the price range.")),
    );
    margin_rows(ui, id, &mut canvas.margins);

    ui.add_space(12.0);
    let changed = *canvas != ChartCanvas::default();
    ui.horizontal(|ui| {
        if kit::push_button(ui, Some(Icon::Undo), tr!("Reset Canvas to Defaults"), changed)
            .on_hover_text(tr!(
                "Puts every setting on this page back. Candle colors and the chart type are not touched."
            ))
            .clicked()
        {
            card.appearance_mut().canvas = ChartCanvas::default();
        }
        beside_reset(ui, card);
    });
}

// MARK: Background

fn background_row(ui: &mut Ui, canvas: &mut ChartCanvas, defaults: &CanvasStyle) {
    let default_fill = defaults.fill;
    let Fill::Solid(surface) = default_fill else {
        return;
    };
    let surface = swatch(surface);
    let bottom_default = {
        let mut gradient = ChartCanvas::default();
        gradient.background.mode = BackgroundMode::Gradient;
        match CanvasStyle::resolve(&gradient).fill {
            Fill::Gradient { bottom, .. } => swatch(bottom),
            Fill::Solid(color) => swatch(color),
        }
    };
    let preview = CanvasStyle::resolve(canvas).fill;
    let background = &mut canvas.background;
    let modes: Vec<String> = BackgroundMode::ALL
        .iter()
        .map(|mode| mode.label().to_owned())
        .collect();
    card::card_reserving(
        ui,
        Icon::Palette,
        tr!("Background"),
        Some(tr!(
            "One color, or a gradient from top to bottom, behind the plot, its scales and every pane."
        )),
        WIDE,
        |ui| {
            let custom = match background.mode {
                BackgroundMode::Solid => background.solid.is_some(),
                BackgroundMode::Gradient => background.top.is_some() || background.bottom.is_some(),
            };
            if reset_once_set(ui, custom) {
                match background.mode {
                    BackgroundMode::Solid => background.solid = None,
                    BackgroundMode::Gradient => {
                        background.top = None;
                        background.bottom = None;
                    }
                }
            }
            match background.mode {
                BackgroundMode::Solid => {
                    well(ui, tr!("Background color"), &mut background.solid, surface);
                }
                BackgroundMode::Gradient => {
                    // Right to left: the bottom stop first, so the top reads first.
                    well(
                        ui,
                        tr!("Gradient bottom color"),
                        &mut background.bottom,
                        bottom_default,
                    );
                    well(ui, tr!("Gradient top color"), &mut background.top, surface);
                }
            }
            let selected = BackgroundMode::ALL
                .iter()
                .position(|mode| *mode == background.mode)
                .unwrap_or(0);
            if let Some(index) = kit::menu_picker_fitted(ui, 96.0, &modes, selected, true) {
                background.mode = BackgroundMode::ALL[index];
            }
            fill_preview(ui, preview);
        },
    );
}

/// A small swatch of what the backdrop looks like now.
fn fill_preview(ui: &mut Ui, fill: Fill) {
    let (rect, response) = ui.allocate_exact_size(vec2(SWITCH_COLUMN, 24.0), Sense::hover());
    crate::ui::accessibility::label_as(
        response,
        egui::Role::Image,
        match fill {
            Fill::Solid(_) => tr!("Background preview, one color"),
            Fill::Gradient { .. } => tr!("Background preview, a gradient"),
        },
    );
    let painter = ui.painter().with_clip_rect(rect);
    canvas::paint_background(&painter, rect, fill);
    ui.painter().rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, crate::ui::theme::ink(40)),
        StrokeKind::Inside,
    );
}

/// A colour well that follows `default` until picked. A colour without a reset button of its
/// own: the card's one "Reset" covers it.
fn well(ui: &mut Ui, name: &str, slot: &mut Option<Rgba>, default: Rgba) {
    if let Some(picked) = kit::color_well(
        ui,
        vec2(44.0, 24.0),
        name,
        slot.unwrap_or(default),
        egui::color_picker::Alpha::OnlyBlend,
    ) {
        *slot = Some(picked);
    }
}

// MARK: Lines

fn dash_labels() -> Vec<String> {
    LineDash::ALL
        .iter()
        .map(|dash| crate::model::labels::line_dash(*dash).to_owned())
        .collect()
}

pub(super) fn dash_picker(ui: &mut Ui, dash: &mut LineDash) {
    let selected = LineDash::ALL.iter().position(|d| d == dash).unwrap_or(0);
    if let Some(index) = kit::menu_picker_fitted(ui, 92.0, &dash_labels(), selected, true) {
        *dash = LineDash::ALL[index];
    }
}

/// A grid in one card: on/off, its colour (its opacity is the colour's) and its line style.
fn grid_row(
    ui: &mut Ui,
    title: &str,
    hint: &str,
    icon: Icon,
    line: &mut LineAppearance,
    default: Rgba,
) {
    card::card_reserving(ui, icon, title, Some(hint), WIDE - 90.0, |ui| {
        card::switch(ui, &mut line.visible);
        if line.visible {
            dash_picker(ui, &mut line.dash);
            color_control(ui, title, &mut line.color, default);
        }
    });
}

fn separator_row(ui: &mut Ui, id: Id, line: &mut LineAppearance, default: Rgba, has_panes: bool) {
    if !has_panes {
        card::card(
            ui,
            Icon::Layers,
            tr!("Pane separators"),
            Some(tr!(
                "The line between the price chart and a script's pane. It appears once a script with its own pane is on the chart."
            )),
            |ui| {
                ui.add_enabled(
                    false,
                    egui::Label::new(crate::ui::kit::text(
                        tr!("No panes"),
                        11.0,
                        kit::REGULAR,
                        crate::ui::theme::text_tertiary(),
                    )),
                );
            },
        );
        return;
    }
    card::card_reserving(
        ui,
        Icon::Layers,
        tr!("Pane separators"),
        Some(tr!(
            "The line between the price chart and each script pane."
        )),
        WIDE + 80.0,
        |ui| {
            card::switch(ui, &mut line.visible);
            if line.visible {
                width_stepper(ui, id.with("separator-width"), &mut line.width);
                dash_picker(ui, &mut line.dash);
                color_control(ui, tr!("Pane separators"), &mut line.color, default);
            }
        },
    );
}

fn crosshair_row(ui: &mut Ui, id: Id, line: &mut LineAppearance, default: Rgba) {
    card::card_reserving(
        ui,
        Icon::Plus,
        tr!("Crosshair"),
        Some(tr!(
            "The lines that follow the pointer. Color, opacity, thickness and style."
        )),
        WIDE + 80.0,
        |ui| {
            ui.add_space(SWITCH_COLUMN + ui.spacing().item_spacing.x);
            width_stepper(ui, id.with("crosshair-width"), &mut line.width);
            dash_picker(ui, &mut line.dash);
            color_control(ui, tr!("Crosshair"), &mut line.color, default);
        },
    );
}

/// The thickness in points, a number field with its stepper.
fn width_stepper(ui: &mut Ui, id: Id, width: &mut u8) {
    let range = f64::from(*LINE_WIDTHS.start())..=f64::from(*LINE_WIDTHS.end());
    if let Some(next) = number_field(ui, id, f64::from(*width), 1.0, range, 0) {
        *width = next.round() as u8;
    }
}

// MARK: Watermark

fn watermark_row(ui: &mut Ui, canvas: &mut ChartCanvas, default: Rgba) {
    let watermark = &mut canvas.watermark;
    let options: Vec<(WatermarkMode, &str)> = WatermarkMode::ALL
        .into_iter()
        .map(|mode| (mode, mode.label()))
        .collect();
    let labels: Vec<String> = options
        .iter()
        .map(|(_, label)| (*label).to_owned())
        .collect();
    let selected = options
        .iter()
        .position(|(mode, _)| *mode == watermark.mode)
        .unwrap_or(0);
    let hint = match watermark.mode {
        WatermarkMode::Hidden => tr!("A faint market name behind the candles. Off."),
        WatermarkMode::Symbol => tr!("The market and its timeframe, behind the candles."),
        WatermarkMode::Replay => {
            tr!("The market and its timeframe, behind the candles while a replay is running.")
        }
    };
    card::card_reserving(ui, Icon::Tag, tr!("Watermark"), Some(hint), 250.0, |ui| {
        ui.add_space(SWITCH_COLUMN + ui.spacing().item_spacing.x);
        if watermark.mode != WatermarkMode::Hidden {
            color_control(ui, tr!("Watermark"), &mut watermark.color, default);
        }
        if let Some(index) = kit::menu_picker_fitted(ui, 120.0, &labels, selected, true) {
            watermark.mode = options[index].0;
        }
    });
}

// MARK: Scales

fn scales_rows(
    ui: &mut Ui,
    canvas: &mut ChartCanvas,
    defaults: &CanvasStyle,
    up_down: [egui::Color32; 2],
    id: Id,
) {
    let hairline = swatch(CanvasStyle::resolve(canvas).hairline);
    let scales = &mut canvas.scales;
    let sizes: Vec<String> = ScaleTextSize::ALL.iter().map(|size| size.label()).collect();
    let selected = ScaleTextSize::ALL
        .iter()
        .position(|size| *size == scales.text_size)
        .unwrap_or(0);
    card::card_reserving(
        ui,
        Icon::TextFormat,
        tr!("Text"),
        Some(tr!("The size and color of the price and time labels.")),
        WIDE - 80.0,
        |ui| {
            color_control(
                ui,
                tr!("Scale text"),
                &mut scales.text_color,
                swatch(defaults.text_color),
            );
            if let Some(index) = kit::menu_picker_fitted(ui, 88.0, &sizes, selected, true) {
                scales.text_size = ScaleTextSize::ALL[index];
            }
        },
    );
    scale_lines_row(
        ui,
        &mut scales.line_color,
        swatch(defaults.scale_line),
        hairline,
    );
    scale_chart_only_row(ui, &mut canvas.scale_chart_only);
    last_price_card(ui, id.with("last-price"), canvas, up_down);
    high_low_card(ui, id.with("high-low"), canvas);
    countdown_row(ui, &mut canvas.bar_countdown);
}

/// The lines beside the scales: on/off and their colour. They are drawn while their colour can be
/// seen, so the switch sets that colour and nothing of its own is saved.
fn scale_lines_row(ui: &mut Ui, color: &mut Option<Rgba>, theme: Rgba, hairline: Rgba) {
    card::card(
        ui,
        Icon::LineDiagonal,
        tr!("Lines"),
        Some(tr!("The lines that bound the price and time axes.")),
        |ui| {
            let mut on = seen(color.unwrap_or(theme));
            if card::switch(ui, &mut on) {
                *color = switched_lines(on, theme, hairline);
            }
            if on {
                well(ui, tr!("Scale lines"), color, theme);
                // Off is the switch's: a drag to no opacity would take the open picker away.
                if let Some([_, _, _, alpha]) = color {
                    *alpha = (*alpha).max(1);
                }
            }
        },
    );
}

const fn seen([_, _, _, alpha]: Rgba) -> bool {
    alpha > 0
}

/// The colour that turns the lines beside the scales `on` or off: `theme`'s own where that does
/// it, else a `hairline`, or the theme's made see-through.
fn switched_lines(on: bool, theme: Rgba, hairline: Rgba) -> Option<Rgba> {
    let [red, green, blue, _] = theme;
    (seen(theme) != on).then_some(if on { hairline } else { [red, green, blue, 0] })
}

/// What the automatic price range fits. Off, it takes in every indicator and script that is
/// drawn on the price scale; on, only the price series and the markets compared with it, and an
/// indicator far from the price is drawn off the scale. The axis menu's check is this switch.
fn scale_chart_only_row(ui: &mut Ui, on: &mut bool) {
    let hint = if *on {
        tr!(
            "The price range fits the candles and compared markets; indicators far from the price are drawn off the scale."
        )
    } else {
        tr!(
            "The price range fits the candles, compared markets and every indicator on the price scale."
        )
    };
    card::card(
        ui,
        Icon::PriceScale,
        tr!("Scale price chart only"),
        Some(hint),
        |ui| {
            card::switch(ui, on);
        },
    );
}

/// What a price mark's colour box shows until a colour is picked.
enum Unpicked {
    /// The colour follows the price change: the rising and the falling colour.
    PriceChange([egui::Color32; 2]),
    One(Rgba),
}

/// The last price's label on the axis and its line across the plot.
fn last_price_card(ui: &mut Ui, id: Id, canvas: &mut ChartCanvas, up_down: [egui::Color32; 2]) {
    price_mark_card(
        ui,
        id,
        Icon::Tag,
        tr!("Last price"),
        tr!(
            "The newest price: its label on the price axis and its line across the chart. It takes the color of the price change."
        ),
        (&mut canvas.last_price_label, &mut canvas.last_price_line),
        &mut canvas.last_price_style,
        Unpicked::PriceChange(up_down),
    );
}

/// The same for the highest and lowest prices in view.
fn high_low_card(ui: &mut Ui, id: Id, canvas: &mut ChartCanvas) {
    price_mark_card(
        ui,
        id,
        Icon::ArrowUpDown,
        tr!("High and low"),
        tr!(
            "The highest and lowest prices in view: their labels on the price axis and their lines across the chart."
        ),
        (&mut canvas.high_low_label, &mut canvas.high_low_line),
        &mut canvas.high_low_style,
        Unpicked::One(swatch(theme::text_secondary())),
    );
}

/// A card for a price the chart marks: its colour, and switches for its label and its line, with
/// the line's thickness under them while there is one.
#[allow(clippy::too_many_arguments)]
fn price_mark_card(
    ui: &mut Ui,
    id: Id,
    icon: Icon,
    title: &str,
    hint: &str,
    (label, line): (&mut bool, &mut bool),
    style: &mut PriceMarkStyle,
    unpicked: Unpicked,
) {
    let shown = *label || *line;
    let PriceMarkStyle { color, width } = style;
    card::card_below(
        ui,
        icon,
        title,
        Some(hint),
        card::CONTROL_RESERVE,
        |ui| {
            if !shown {
                return;
            }
            match unpicked {
                Unpicked::One(default) => color_control(ui, title, color, default),
                Unpicked::PriceChange(up_down) => {
                    if reset_once_set(ui, color.is_some()) {
                        *color = None;
                    }
                    let size = vec2(44.0, 24.0);
                    let picked = match *color {
                        Some(set) => kit::color_well(ui, size, title, set, Alpha::OnlyBlend),
                        None => kit::color_well_split(ui, size, title, up_down, Alpha::OnlyBlend),
                    };
                    *color = picked.or(*color);
                }
            }
        },
        Some(|ui: &mut Ui| {
            card::sub_row(ui, tr!("Label"), None, |ui| {
                card::switch(ui, label);
            });
            card::sub_row(ui, tr!("Line"), None, |ui| {
                card::switch(ui, line);
            });
            if *line {
                card::sub_row(ui, tr!("Thickness"), None, |ui| {
                    width_stepper(ui, id.with("width"), width);
                });
            }
        }),
    );
}

/// The time the forming bar has left, under the last price's tag on the axis. Set per chart, and
/// kept when the chart changes to a type or market that has no such bar.
fn countdown_row(ui: &mut Ui, on: &mut bool) {
    let hint = if *on {
        tr!(
            "The time left in the forming bar, under the last price. Not shown on Renko, Kagi, Line Break, Point & Figure and Range charts, in a replay, or for markets without clock-cut bars."
        )
    } else {
        tr!("The last price's tag shows the price alone.")
    };
    card::card(
        ui,
        Icon::Clock,
        tr!("Countdown to bar close"),
        Some(hint),
        |ui| {
            card::switch(ui, on);
        },
    );
}

// MARK: Buttons

fn button_rows(ui: &mut Ui, canvas: &mut ChartCanvas) {
    visibility_row(
        ui,
        Icon::ArrowLeftRight,
        tr!("Navigation"),
        tr!("Zoom, scroll and reset, at the foot of the chart."),
        &mut canvas.buttons.navigation,
    );
    visibility_row(
        ui,
        Icon::Layers,
        tr!("Pane"),
        tr!("Move, collapse, maximize and remove, on each script pane."),
        &mut canvas.buttons.pane,
    );
}

fn visibility_row(ui: &mut Ui, icon: Icon, title: &str, hint: &str, value: &mut ButtonVisibility) {
    let options: Vec<(ButtonVisibility, &str)> = ButtonVisibility::ALL
        .into_iter()
        .map(|option| (option, option.label()))
        .collect();
    let labels: Vec<String> = options
        .iter()
        .map(|(_, label)| (*label).to_owned())
        .collect();
    let selected = options
        .iter()
        .position(|(option, _)| option == value)
        .unwrap_or(0);
    if let Some(index) = card::card_reserving(ui, icon, title, Some(hint), 190.0, |ui| {
        kit::menu_picker_fitted(ui, 170.0, &labels, selected, true)
    }) {
        *value = options[index].0;
    }
}

// MARK: Margins

fn margin_rows(ui: &mut Ui, id: Id, margins: &mut ChartMargins) {
    // The pair may not leave less than a fifth of the height: the bound of one is what the other
    // leaves, so an edit never has to take a value back from the other field.
    let top_room = ChartMargins::MAX_COMBINED
        .saturating_sub(margins.bottom)
        .min(ChartMargins::MAX_VERTICAL);
    let mut top = i64::from(margins.top);
    if int_row(
        ui,
        id.with("margin-top"),
        Icon::Percent,
        tr!("Top"),
        Some(tr!(
            "Percent of the chart's height kept free above the highest price."
        )),
        &mut top,
        0..=i64::from(top_room),
    ) {
        margins.top = top as u8;
    }
    let bottom_room = ChartMargins::MAX_COMBINED
        .saturating_sub(margins.top)
        .min(ChartMargins::MAX_VERTICAL);
    let mut bottom = i64::from(margins.bottom);
    if int_row(
        ui,
        id.with("margin-bottom"),
        Icon::Percent,
        tr!("Bottom"),
        Some(tr!(
            "Percent of the chart's height kept free below the lowest price."
        )),
        &mut bottom,
        0..=i64::from(bottom_room),
    ) {
        margins.bottom = bottom as u8;
    }
    let mut right = i64::from(margins.right);
    if int_row(
        ui,
        id.with("margin-right"),
        Icon::Hash,
        tr!("Right"),
        Some(tr!("Bars of empty space after the newest bar.")),
        &mut right,
        0..=i64::from(ChartMargins::MAX_RIGHT),
    ) {
        margins.right = right as u16;
    }
    *margins = margins.sanitized();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Clicker;

    fn draw(card: &mut ChartCard) -> f32 {
        let ctx = egui::Context::default();
        let mut height = 0.0;
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let start = ui.cursor().top();
                show(ui, card, Id::unique("test-canvas"), |_, _| {});
                height = ui.cursor().top() - start;
            });
            output.textures_delta.clear();
        }
        height
    }

    #[test]
    fn the_page_draws_with_every_option_in_every_state() {
        let mut card = ChartCard::default();
        let plain = draw(&mut card);
        assert!(plain > 600.0, "{plain}");
        {
            let canvas = &mut card.appearance_mut().canvas;
            canvas.background.mode = BackgroundMode::Gradient;
            canvas.vertical_grid.visible = false;
            canvas.horizontal_grid.dash = LineDash::Dotted;
            canvas.watermark.mode = WatermarkMode::Symbol;
            canvas.ohlc_readout = false;
            canvas.bar_countdown = false;
            canvas.last_price_label = false;
            canvas.last_price_line = false;
        }
        assert!(draw(&mut card) > 600.0);
        {
            let canvas = &mut card.appearance_mut().canvas;
            canvas.last_price_line = true;
            canvas.high_low_label = true;
            canvas.high_low_line = true;
            canvas.high_low_style.color = Some([1, 2, 3, 255]);
        }
        assert!(draw(&mut card) > 600.0);
        assert!(
            !card.appearance().canvas.ohlc_readout && !card.appearance().canvas.bar_countdown,
            "drawing keeps them off"
        );
    }

    #[test]
    fn the_scale_lines_switch_shows_and_hides_them_whether_or_not_the_theme_has_any() {
        let hairline = [52, 55, 58, 255];
        for theme in [[57, 68, 73, 0], [57, 68, 73, 255]] {
            for on in [true, false] {
                let mut canvas = ChartCanvas::default();
                canvas.scales.line_color = switched_lines(on, theme, hairline);
                let drawn = canvas.scales.line_color.unwrap_or(theme);
                assert_eq!(seen(drawn), on, "{theme:?}");
                // What the theme says already is left to the theme.
                assert_eq!(canvas.scales.line_color.is_none(), seen(theme) == on);
            }
        }
    }

    /// The page as pictures, the lines beside the scales off and on. Run by hand:
    /// `DEGENVIEW_GALLERY_DIR=… cargo test --lib gallery_of_the_canvas_page -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_canvas_page() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::AppTheme;
        if gallery_dir().is_none() {
            return;
        }
        let _theme = theme::RestoreDefaultTheme;
        for (look, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (name, line_color) in [("off", None), ("on", Some([110, 120, 126, 255]))] {
                let mut screen = Screen::new(vec2(660.0, 2000.0));
                theme::apply(&screen.ctx, app_theme);
                let mut card = ChartCard::default();
                card.appearance_mut().canvas.scales.line_color = line_color;
                let mut last = None;
                for _ in 0..3 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        let page = ui.max_rect();
                        ui.painter().rect_filled(page, 0.0, kit::window());
                        let inset = egui::UiBuilder::new().max_rect(page.shrink(20.0));
                        ui.scope_builder(inset, |ui| {
                            show(ui, &mut card, Id::unique("gallery"), |_, _| {});
                        });
                    }));
                }
                let last = last.expect("a frame");
                screen.save(&format!("canvas-page-{name}-{look}"), last);
            }
        }
    }

    #[test]
    fn a_colour_left_alone_stays_unset_after_drawing() {
        let mut card = ChartCard::default();
        draw(&mut card);
        assert_eq!(card.appearance().canvas, ChartCanvas::default());
    }

    #[test]
    fn picking_the_first_background_colour_keeps_the_picker_open() {
        fn page(canvas: &mut ChartCanvas) -> impl FnMut(&mut Ui) + '_ {
            move |ui| background_row(ui, canvas, &CanvasStyle::resolve(&ChartCanvas::default()))
        }
        for (mode, name) in [
            (BackgroundMode::Solid, "Background color"),
            (BackgroundMode::Gradient, "Gradient top color"),
            (BackgroundMode::Gradient, "Gradient bottom color"),
        ] {
            let mut screen = Clicker::new(vec2(900.0, 700.0));
            let mut canvas = ChartCanvas::default();
            canvas.background.mode = mode;
            // The first frame is drawn before the screen has its size.
            screen.frame(Vec::new(), &mut page(&mut canvas));
            screen.frame(Vec::new(), &mut page(&mut canvas));
            screen.click(name, &mut page(&mut canvas));
            // "Reset" appears beside the boxes with the first pick.
            for _ in 0..2 {
                let square = screen.rect_of("Saturation and brightness");
                screen.click_at(square.lerp_inside(vec2(0.3, 0.3)), &mut page(&mut canvas));
                screen.frame(Vec::new(), &mut page(&mut canvas));
                assert!(screen.popup_open(), "{name}: {:?}", canvas.background);
            }
            assert_ne!(canvas, {
                let mut plain = ChartCanvas::default();
                plain.background.mode = mode;
                plain
            });
        }
    }

    #[test]
    fn margin_bounds_leave_the_other_field_its_room() {
        let mut margins = ChartMargins {
            top: 45,
            bottom: 35,
            right: 0,
        };
        // Drawing never changes a valid pair.
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            margin_rows(ui, Id::unique("m"), &mut margins);
        });
        output.textures_delta.clear();
        assert_eq!((margins.top, margins.bottom), (45, 35));
    }
}
