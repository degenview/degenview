//! The Indicators page: the built-in indicators and their settings.

use super::ChartSettingsContext;
use super::style::{color_sub_row, switch_row};
use crate::i18n::tr;
use crate::model::forecast::style::ProfileVolume;
use crate::model::indicators::profile::ProfileSettings;
use crate::model::{
    BOLLINGER_MULTIPLIER, BOLLINGER_PERIOD, EMA_PERIODS, SUPERTREND_MULTIPLIER, SUPERTREND_PERIOD,
    VOLUME_FOLLOW_ALPHA,
};
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::theme;
use eframe::egui::{DragValue, Ui};

pub(super) fn indicators_page(ui: &mut Ui, c: &mut ChartSettingsContext) {
    card::section_title(
        ui,
        tr!("Indicators"),
        Some(tr!(
            "Add context to the chart without changing its underlying data."
        )),
    );
    ui.spacing_mut().item_spacing.y = 8.0;
    let source = c.source;
    let has_volume = c.card.has_volume(source);
    let appearance = c.card.appearance();
    let config = &mut *c.indicators;
    // Line sources report one price per timestamp and no turnover at all.
    if !source.is_line_chart() {
        let hint = if has_volume {
            tr!("Turnover per candle, drawn along the bottom of the chart.").to_owned()
        } else if source.reports_volume() {
            tr!("This market has no volume at this timeframe").to_owned()
        } else {
            tr!(
                "{market} doesn't report per-candle volume, so bars aren't available for this chart.",
                market = source.display_name()
            )
        };
        let ([br, bg, bb], [er, eg, eb]) = theme::candle_colors(&appearance);
        // The colours follow the candles' until one is picked. They have a line of their own
        // under the text, and only while the bars are on.
        let colours = (has_volume && config.show_volume).then_some(|ui: &mut Ui| {
            color_sub_row(
                ui,
                tr!("Rising volume"),
                &mut config.volume_up,
                [br, bg, bb, VOLUME_FOLLOW_ALPHA],
            );
            color_sub_row(
                ui,
                tr!("Falling volume"),
                &mut config.volume_down,
                [er, eg, eb, VOLUME_FOLLOW_ALPHA],
            );
        });
        // Left visible rather than hidden: a greyed-out switch with a reason reads better than a
        // setting that silently does nothing.
        let mut show_volume = config.show_volume;
        card::card_below(
            ui,
            Icon::BarChart,
            tr!("Volume Bars"),
            Some(&hint),
            card::CONTROL_RESERVE,
            |ui| {
                card::switch_enabled(ui, &mut show_volume, has_volume);
            },
            colours,
        );
        config.show_volume = show_volume;
        if has_volume {
            switch_row(
                ui,
                Icon::BarChart,
                tr!("Color based on previous close"),
                tr!(
                    "Colors a bar's volume by its close against the previous close, not against its own open."
                ),
                &mut config.volume_by_previous_close,
            );
        }
    }
    card::card(
        ui,
        Icon::ChartLine,
        tr!("EMA"),
        Some(tr!(
            "Exponential moving average over the closes, drawn on the price scale."
        )),
        |ui| {
            card::switch(ui, &mut config.show_ema);
            ui.add_space(4.0);
            let labels: Vec<String> = EMA_PERIODS.iter().map(usize::to_string).collect();
            let selected = EMA_PERIODS
                .iter()
                .position(|&period| period == config.ema_period)
                .unwrap_or(0);
            if let Some(index) =
                kit::menu_picker_fitted(ui, 72.0, &labels, selected, config.show_ema)
            {
                config.ema_period = EMA_PERIODS[index];
            }
        },
    );
    card::card(
        ui,
        Icon::Bands,
        tr!("Bollinger Bands"),
        Some(&tr!(
            "{period}-period average with bands {multiplier} standard deviations either side — wide when volatile, tight when calm.",
            period = BOLLINGER_PERIOD,
            multiplier = BOLLINGER_MULTIPLIER as i64
        )),
        |ui| {
            card::switch(ui, &mut config.show_bollinger);
        },
    );
    card::card(
        ui,
        Icon::Cycle,
        tr!("Trend Flips"),
        Some(&tr!(
            "Bullish and bearish markers from {period}-period ATR × {multiplier}. Signals appear after the candle closes and can whipsaw in sideways markets.",
            period = SUPERTREND_PERIOD,
            multiplier = SUPERTREND_MULTIPLIER as i64
        )),
        |ui| {
            card::switch(ui, &mut config.show_trend_flips);
        },
    );
    if !source.is_line_chart() {
        profile_card(
            ui,
            tr!("Visible Range Volume Profile"),
            tr!("Volume at each price over the bars in view."),
            has_volume,
            &mut config.show_visible_profile,
            &mut config.visible_profile,
        );
        profile_card(
            ui,
            tr!("Session Volume Profile"),
            tr!("Volume at each price for every trading day."),
            has_volume,
            &mut config.show_session_profile,
            &mut config.session_profile,
        );
    }
}

/// One volume profile: its switch and, while it is on, what it is drawn with.
fn profile_card(
    ui: &mut Ui,
    title: &str,
    hint: &str,
    has_volume: bool,
    shown: &mut bool,
    settings: &mut ProfileSettings,
) {
    let mut on = *shown;
    let options = (has_volume && *shown).then_some(|ui: &mut Ui| {
        card::sub_row(ui, tr!("Rows"), None, |ui| {
            ui.add(DragValue::new(&mut settings.rows).range(1..=500));
        });
        card::sub_row(ui, tr!("Volume"), None, |ui| {
            const MODES: [ProfileVolume; 3] = [
                ProfileVolume::UpDown,
                ProfileVolume::Total,
                ProfileVolume::Delta,
            ];
            let labels = [tr!("Up/Down"), tr!("Total"), tr!("Delta")].map(str::to_owned);
            let selected = MODES
                .iter()
                .position(|&mode| mode == settings.volume)
                .unwrap_or(0);
            if let Some(index) = kit::menu_picker_fitted(ui, 96.0, &labels, selected, true) {
                settings.volume = MODES[index];
            }
        });
        card::sub_row(ui, tr!("Value area"), None, |ui| {
            ui.add(
                DragValue::new(&mut settings.value_area)
                    .range(0..=100)
                    .suffix("%"),
            );
        });
        card::sub_row(ui, tr!("Width"), None, |ui| {
            ui.add(
                DragValue::new(&mut settings.width)
                    .range(ProfileSettings::MIN_WIDTH..=ProfileSettings::MAX_WIDTH)
                    .suffix("%"),
            );
        });
        card::sub_row(ui, tr!("Point of control"), None, |ui| {
            card::switch(ui, &mut settings.poc);
        });
        card::sub_row(ui, tr!("Value area lines"), None, |ui| {
            card::switch(ui, &mut settings.value_area_lines);
        });
    });
    card::card_below(
        ui,
        Icon::BarChart,
        title,
        Some(hint),
        card::CONTROL_RESERVE,
        |ui| {
            card::switch_enabled(ui, &mut on, has_volume);
        },
        options,
    );
    *shown = on;
}
