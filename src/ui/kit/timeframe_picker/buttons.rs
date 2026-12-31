//! The timeframe controls of a bar (the chart toolbar's and the Pine editor's), laid out as
//! TradingView lays them out: with no favorites, one button naming the current timeframe that opens
//! the picker; with favorites, a button for each of them (and for the current timeframe when it is
//! none of them, lit), then a bare chevron that opens the picker.

use crate::i18n::tr;
use crate::model::labels;
use crate::ui::kit::SEMIBOLD;
use crate::ui::kit::bar::Button;
use degenview_market_core::Timeframe;

/// The picker button, which owns `menu`, and a button per favorite asking `chart` for its
/// timeframe. The current timeframe is always on the bar and lit: a favorite's button, or one of
/// its own in the favorites' order. The favorites give way when the bar is crowded; the current
/// timeframe and the picker never do.
pub fn bar_buttons<A, M>(
    current: Timeframe,
    favorites: &[Timeframe],
    menu: M,
    chart: impl Fn(Timeframe) -> A,
) -> Vec<Button<A, M>> {
    let mut picker = Button::new("timeframe", tr!("Timeframe"))
        .chevron()
        .with_menu(menu);
    picker.access = Some(tr!(
        "Timeframe: {timeframe}. Choose another",
        timeframe = labels::timeframe_description(current)
    ));
    if favorites.is_empty() {
        picker = picker.label(current.label());
        picker.keep_label = true;
        picker.weight = SEMIBOLD;
        return vec![picker];
    }
    let mut shown = favorites.to_vec();
    if !shown.contains(&current) {
        shown.push(current);
    }
    shown.sort();
    let mut buttons: Vec<Button<A, M>> = shown
        .into_iter()
        .map(|timeframe| {
            let mut button = Button::new(
                ("timeframe-favorite", timeframe),
                labels::timeframe_description(timeframe),
            )
            .label(timeframe.label())
            .active(timeframe == current)
            .on_click(chart(timeframe));
            button.keep_label = true;
            button.quiet = true;
            button.compact = true;
            button.optional = timeframe != current;
            button
        })
        .collect();
    buttons.push(picker);
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(current: Timeframe, favorites: &[Timeframe]) -> Vec<Button<(), ()>> {
        bar_buttons(current, favorites, (), |_| ())
    }

    fn labels_of(buttons: &[Button<(), ()>]) -> Vec<Option<&str>> {
        buttons
            .iter()
            .map(|button| button.label.as_deref())
            .collect()
    }

    #[test]
    fn with_no_favorites_one_button_names_the_current_timeframe() {
        let buttons = bar(Timeframe::HOUR_1, &[]);
        assert_eq!(labels_of(&buttons), [Some("1h")]);
        assert!(buttons[0].chevron);
    }

    #[test]
    fn with_favorites_the_picker_is_a_bare_chevron_after_them() {
        let favorites = [Timeframe::DAY_1, Timeframe::MINUTE_15];
        let buttons = bar(Timeframe::DAY_1, &favorites);
        assert_eq!(labels_of(&buttons), [Some("15m"), Some("1D"), None]);
        assert!(buttons[2].chevron);
        assert_eq!(
            buttons
                .iter()
                .map(|button| button.active)
                .collect::<Vec<_>>(),
            [false, true, false],
            "the current favorite is lit"
        );
    }

    #[test]
    fn a_current_timeframe_that_is_no_favorite_is_lit_among_them_and_never_left_out() {
        let favorites = [Timeframe::MINUTE_15, Timeframe::DAY_1];
        let buttons = bar(Timeframe::HOUR_4, &favorites);
        assert_eq!(
            labels_of(&buttons),
            [Some("15m"), Some("4h"), Some("1D"), None]
        );
        let lit: Vec<bool> = buttons.iter().map(|button| button.active).collect();
        assert_eq!(lit, [false, true, false, false]);
        let optional: Vec<bool> = buttons.iter().map(|button| button.optional).collect();
        assert_eq!(optional, [true, false, true, false]);
    }
}
