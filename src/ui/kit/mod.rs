//! Small building blocks shared by the Swift-styled windows, one file per widget family: the
//! macOS type scale with real SF weights (`text`), the system palette (`palette`), status pills
//! (`pill`), ticker icons (`ticker_icon`), segmented section bars (`tab_bar`), menus (`menu`),
//! buttons, fields and form controls, cards, confirmation alerts and empty states. Every widget is
//! re-exported here, so callers write `kit::push_button` whichever file draws it.

pub(in crate::ui) mod art;
mod autosave;
pub mod bar;
mod button;
mod card;
pub mod click;
pub mod color_picker;
pub mod column_chart;
mod confirm;
pub mod date_picker;
pub mod dialog;
pub mod disclosure;
pub mod emblem;
pub mod error_notice;
mod field;
mod figure_row;
pub mod fit;
pub mod focus;
mod form;
pub mod header_controls;
pub mod hints;
pub mod icon_tabs;
pub mod keycap;
pub mod loading;
pub mod markdown_view;
pub mod matching;
mod menu;
pub(in crate::ui) mod outline;
mod page;
mod palette;
mod pill;
pub mod popover;
mod promise;
pub mod ruler;
pub mod scroll;
pub mod search_box;
pub mod series_chart;
pub mod sheet;
pub mod sheet_parts;
pub mod source_logo;
pub mod sparkline;
pub mod split;
mod star;
mod steps;
mod tab_bar;
pub mod table;
mod text;
mod text_edit;
mod ticker_icon;
pub mod time_text;
pub mod timeframe_picker;
pub mod window_text;

pub use autosave::Autosave;
/// The layer of what floats over a chart and belongs to it: the drawing toolbar, the in-place text
/// editor, the point prompt and the favorites bar. It is above the charts and under every menu,
/// popover, dialog and sheet, which are all `Order::Foreground`. Within one order egui puts the
/// latest shown area on top, so a bar that shared theirs would cover a sheet it appeared after.
pub const CHART_FLOAT_ORDER: eframe::egui::Order = eframe::egui::Order::Middle;

pub use button::{
    FooterButton, SHEET_BUTTON_HEIGHT, child_button_id, cta_button, destructive_button,
    destructive_sheet_button, footer_button, hover_button, large_button, large_prominent_button,
    link, neutral_button, neutral_button_width, open_button, push_button, push_button_on,
    push_button_width, sheet_button, sheet_button_beside_segments, sheet_button_focusable,
    sheet_button_width, tinted_button,
};
pub use card::{
    CARD_RADIUS, card_frame, divider, folding_toggle_card, paint_card_badge, paint_well,
    panel_divider, toggle_card,
};
pub use confirm::{Alert, Confirm, ConfirmOutcome, Notice, alert, confirm, notice, notice_with};
pub use field::{
    FIELD_HEIGHT, field, field_frame, field_hint, field_title, input_frame, plain_field,
    search_field,
};
pub use figure_row::{FigureRow, RowKind, figure_row};
pub use form::{
    STEPPER_SIZE, Segment, StepDirection, color_well, color_well_split, paint_switch, segmented,
    segmented_filling, segments, segments_filling, segments_width, stepper, stepper_arrows, switch,
    switch_row,
};
pub(crate) use menu::compact_menu_row;
pub use menu::{
    HEADING_INSET, MenuRow, ModelMenuEvent, context_popup, fitted_context_menu,
    fitted_context_menu_min, fitted_menu, fitted_menu_rows, fitted_picker_width, menu_fill,
    menu_fit, menu_fit_rows, menu_frame, menu_heading, menu_item, menu_item_marked,
    menu_item_with_shortcut, menu_picker, menu_picker_field, menu_picker_fitted,
    menu_picker_hinted, menu_popup, menu_row, menu_scope, menu_separator, menu_submenu, model_menu,
    picker_trigger, show_popup,
};
pub(crate) use menu::{
    MENU_FRAME_MARGIN, MENU_MAX_HEIGHT, MENU_ROW_HEIGHT, menu_width_for, menu_width_for_rows,
};
pub use page::{empty_state, footer_bar, footer_bar_with, notice_card};
pub use palette::{ACCENT, GREEN, ORANGE, RED, Tone, hairline, primary, window};
pub use pill::{
    ChipMark, StarredChip, chip_size, delay_badge, delay_badge_size, paint_chip, paint_count,
    paint_delay_badge, paint_status_badge, status_badge, status_badge_size, tile_chip_starred,
    tile_chip_text_width, title_pill, title_pill_size, value_chip,
};
pub use promise::promises;
pub use star::{paint_star, star_button};
pub use steps::{Opens, Step, steps, steps_bare};
pub use tab_bar::{
    TabItem, tab_bar, tab_bar_fitting, tab_bar_regular, tab_bar_regular_width, tab_bar_slim,
    tab_bar_tight,
};
pub use text::{
    BOLD, MEDIUM, REGULAR, SEMIBOLD, centered_paragraph, digits, galley, galley_centred,
    galley_fitted, galley_on, galley_rows, galley_words, paragraph, size, text,
};
pub use text_edit::TextEdit;
pub use ticker_icon::{
    cached_logo, chart_icon, chart_icon_with_label, fits_a_circle, monogram_on, monogram_text,
    monogram_with, round_image, source_badge, ticker_icon,
};
