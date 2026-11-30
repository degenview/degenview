//! The timeframe controls of a bar (the chart toolbar's and Pine Studio's): the button that
//! names the current timeframe and opens the picker, then one button for each favorite.

use crate::i18n::tr;
use crate::model::labels;
use crate::ui::kit::SEMIBOLD;
use crate::ui::kit::bar::Button;
use degenview_market_core::Timeframe;

/// The picker button's width while favorites follow it, so that they hold still when the current
/// timeframe's name grows or shrinks.
const WIDTH_BEFORE_FAVORITES: f32 = 56.0;

/// The picker button, which owns `menu`, and after it a button per favorite asking `chart` for
/// its timeframe. The picker button comes first and is the same button whatever is starred: its
/// popover hangs from it, and stays put while stars come and go. The favorites give way when the
/// bar is crowded.
pub fn bar_buttons<A, M>(
    current: Timeframe,
    favorites: &[Timeframe],
    menu: M,
    chart: impl Fn(Timeframe) -> A,
) -> Vec<Button<A, M>> {
    let mut picker = Button::new("timeframe", tr!("Timeframe"))
        .label(current.label())
        .chevron()
        .with_menu(menu);
    picker.keep_label = true;
    picker.weight = SEMIBOLD;
    picker.access = Some(tr!(
        "Timeframe: {timeframe}. Choose another",
        timeframe = labels::timeframe_description(current)
    ));
    if !favorites.is_empty() {
        picker.min_width = WIDTH_BEFORE_FAVORITES;
    }
    let mut buttons = vec![picker];
    buttons.extend(favorites.iter().map(|&timeframe| {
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
        button.optional = true;
        button
    }));
    buttons
}
