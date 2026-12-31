//! The chart window's toolbar, on the shared flat bar (`ui::kit::bar`). Left to right: the symbol
//! of the focused chart, the timeframe, Indicators and a chevron menu of favorited indicators, the
//! chart type, Replay and Alert (the last two icon only), Undo and Redo, in groups divided by
//! separators. On the right: the layout menu, the chart grid menu (presets and linking), chart
//! settings, the snapshot menu, Portfolio, Pine Studio and the watchlist toggle. The replay
//! bar under it (`replay_bar.rs`) uses the same flat style. The symbol, chart type, Indicators and
//! chart settings act on the focused chart.

use crate::i18n::tr;
use crate::model::indicators::catalog;
use crate::model::{ChartSyncSettings, ChartType};
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::chart::type_menu;
use crate::ui::icons::{self, Icon};
use crate::ui::indicator_picker::IndicatorPicker;
use crate::ui::kit::bar::{self, Glyph};
use crate::ui::kit::timeframe_picker::{self, TimeframePick};
use crate::ui::kit::{self, BOLD, REGULAR, SEMIBOLD, size};
use crate::ui::pine::script_catalog;
use crate::ui::shortcut;
use crate::ui::theme;
use crate::ui::workspace::grid::menu::{self as grid_menu, GridMenu};
use degenview_chart_core::grid;
use degenview_market_core::{DataSource, Listing, Timeframe};
use eframe::egui::{self, Color32, Id, Rect, Response, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

pub struct ToolbarInput<'a> {
    pub timeframe: Timeframe,
    /// `false` when no chart would take a pick: a portfolio card in focus, timeframes unlinked.
    pub can_pick_timeframe: bool,
    /// The custom timeframes pinned in the timeframe picker.
    pub pinned: &'a [Timeframe],
    /// The presets removed from the picker.
    pub hidden: &'a [Timeframe],
    /// The favorite timeframes, shown as buttons after the timeframe button.
    pub favorites: &'a [Timeframe],
    /// The market sources of the tab's charts: the picker warns of one that cannot draw a
    /// timeframe.
    pub sources: &'a [Listing],
    /// `None` on a tab with no chart to arrange.
    pub grid: Option<GridMenu>,
    pub layout_name: &'a str,
    pub unsaved: bool,
    pub autosave: AutosaveState,
    /// `(id, name)` of every saved layout, and which one is open.
    pub layouts: &'a [(u64, String)],
    pub active_layout: Option<u64>,
    pub watchlist_visible: bool,
    pub market_flow_visible: bool,
    pub news_visible: bool,
    /// Doji's window is open.
    pub doji_visible: bool,
    pub object_tree_visible: bool,
    /// There is a chart to list the objects of (or a tree to close).
    pub can_list_objects: bool,
    /// The market the focused chart shows, as its exchange names it; `None` with no chart.
    pub symbol: Option<&'a str>,
    /// The focused market chart the chart type, Indicators and settings buttons act on; `None`
    /// on an empty tab or with a portfolio card focused.
    pub chart: Option<ToolbarChart>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub replay_open: bool,
    /// There is a market to replay (or a replay to close).
    pub can_replay: bool,
    /// What the camera menu needs: whether a snapshot is under way, and what the hosted rows lack.
    pub snapshot: crate::ui::workspace::snapshot_menu::SnapshotMenu<'a>,
    /// Shared, read-only: the indicator picker, to list favorites from without opening the modal.
    pub indicator_picker: &'a IndicatorPicker,
}

/// What the toolbar needs of the focused chart.
#[derive(Clone, Copy, Debug)]
pub struct ToolbarChart {
    pub id: u64,
    pub chart_type: ChartType,
    pub source: DataSource,
    /// The market has volume at its timeframe, which Volume Candles needs.
    pub has_volume: bool,
    /// The market draws types other than its own line (a line-only source does not).
    pub chart_types: bool,
    /// The market has a settings sheet (a CoinMarketCap gauge has none).
    pub settings: bool,
    /// Another market can be drawn on it (not a line-only source or a price-based type).
    pub compare: bool,
    /// The market can carry indicators (a prediction market or a gauge cannot).
    pub indicators: bool,
}

/// What the layout menu's Autosave row shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutosaveState {
    /// The tab is on a saved layout; an unnamed tab has nothing to autosave.
    pub available: bool,
    pub on: bool,
    /// The last autosave did not reach disk.
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolbarAction {
    SetTimeframe(Timeframe),
    /// Keep it among the picker's chips and chart it.
    KeepAndSetTimeframe(Timeframe),
    /// A change to the picker's lists.
    EditTimeframes(TimeframeEdit),
    /// Open the symbol picker, to change the focused chart's market.
    OpenSymbolSearch,
    /// Open the symbol picker to compare another market on the focused chart.
    CompareSymbol,
    /// A type picked from the chart-type menu, for the focused chart.
    SetChartType(ChartType),
    ApplyPreset(grid::Preset),
    /// What the tab's charts share, from the grid menu's link column.
    SetSync(ChartSyncSettings),
    SaveLayout,
    ToggleAutosave,
    NewLayout,
    CopyLayout,
    RenameLayout,
    OpenLayout(u64),
    ImportTradingView,
    DeleteLayout(u64),
    ToggleWatchlist,
    ToggleMarketFlow,
    ToggleNews,
    ToggleDoji,
    ToggleObjectTree,
    OpenPortfolio,
    OpenPineStudio,
    /// Open the indicator picker for the focused chart.
    OpenIndicators,
    /// Apply the `index`-th favorited indicator to the focused chart, from the favorites menu.
    ApplyFavoriteIndicator(usize),
    /// Open the focused chart's settings sheet.
    OpenChartSettings,
    ToggleReplay,
    /// Start a price alert on the focused chart's market.
    CreateAlert,
    /// Take this snapshot of the focused chart.
    Snapshot(crate::model::chart::snapshot::SnapshotAction),
    /// Start choosing which part of the charts to capture.
    SelectPortion,
    /// Open the Snapshots page of Settings.
    SnapshotSettings,
    Undo,
    Redo,
}

/// The tooltip of the Replay button.
pub fn replay_tooltip(replay_open: bool, has_market: bool) -> &'static str {
    if replay_open {
        tr!("Close Replay")
    } else if has_market {
        tr!("Historical Replay")
    } else {
        tr!("Historical Replay — add a market chart first")
    }
}

/// The popup a button owns, drawn once the button is.
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    ChartType,
    Timeframe,
    Grid,
    Layout,
    Snapshot,
    Indicators,
}

/// The popup of a button that owns one: the chart type, timeframe, grid, layout and camera menus.
type Item = bar::Item<ToolbarAction, Menu>;
type Button = bar::Button<ToolbarAction, Menu>;

pub fn show(ui: &mut Ui, input: &ToolbarInput) -> Vec<ToolbarAction> {
    bar::show(
        ui,
        &left_items(input),
        &right_items(input),
        |ui, menu, response, actions| match menu {
            Menu::ChartType => {
                if let Some(chart) = input.chart
                    && let Some(picked) = type_menu::menu(
                        ui,
                        response,
                        (chart.source, chart.has_volume),
                        chart.chart_type,
                        chart.id,
                    )
                {
                    actions.push(ToolbarAction::SetChartType(picked));
                }
            }
            Menu::Timeframe => {
                let picker = timeframe_picker::TimeframePickerInput {
                    current: input.timeframe,
                    pinned: input.pinned,
                    hidden: input.hidden,
                    favorites: input.favorites,
                    sources: input.sources,
                };
                match timeframe_picker::show(ui, response, &picker) {
                    Some(TimeframePick::Chart(timeframe)) => {
                        actions.push(ToolbarAction::SetTimeframe(timeframe));
                    }
                    Some(TimeframePick::ChartAndKeep(timeframe)) => {
                        actions.push(ToolbarAction::KeepAndSetTimeframe(timeframe));
                    }
                    Some(TimeframePick::Edit(edit)) => {
                        actions.push(ToolbarAction::EditTimeframes(edit));
                    }
                    None => {}
                }
            }
            Menu::Grid => {
                match input
                    .grid
                    .as_ref()
                    .and_then(|menu| grid_menu::show(ui, response, menu))
                {
                    Some(grid_menu::Pick::Preset(preset)) => {
                        actions.push(ToolbarAction::ApplyPreset(preset));
                    }
                    Some(grid_menu::Pick::Sync(sync)) => {
                        actions.push(ToolbarAction::SetSync(sync));
                    }
                    None => {}
                }
            }
            Menu::Layout => layout_popup(ui, response, input, actions),
            Menu::Snapshot => {
                match crate::ui::workspace::snapshot_menu::menu(ui, response, &input.snapshot) {
                    Some(crate::ui::workspace::snapshot_menu::Pick::Take(picked)) => {
                        actions.push(ToolbarAction::Snapshot(picked));
                    }
                    Some(crate::ui::workspace::snapshot_menu::Pick::SelectPortion) => {
                        actions.push(ToolbarAction::SelectPortion);
                    }
                    Some(crate::ui::workspace::snapshot_menu::Pick::Configure) => {
                        actions.push(ToolbarAction::SnapshotSettings);
                    }
                    None => {}
                }
            }
            Menu::Indicators => {
                let scripts = script_catalog::scripts(ui.ctx());
                let entries = catalog::all(&scripts[..]);
                let favorites = input.indicator_picker.favorite_entries(&entries);
                if favorites.is_empty() {
                    return;
                }
                let rows: Vec<(&str, Option<&str>)> = favorites
                    .iter()
                    .map(|entry| (entry.title.as_str(), None))
                    .collect();
                kit::fitted_menu_rows(ui, response, egui::RectAlign::BOTTOM_START, &rows, |ui| {
                    for (index, entry) in favorites.iter().enumerate() {
                        if kit::menu_row(ui, kit::MenuRow::new(entry.title.as_str())).clicked() {
                            actions.push(ToolbarAction::ApplyFavoriteIndicator(index));
                            ui.close();
                        }
                    }
                });
            }
        },
    )
}

fn left_items(input: &ToolbarInput) -> Vec<Item> {
    let mut items = Vec::new();
    // The market on the chart, as its exchange names it; a click searches for another.
    let mut symbol = Button::new(
        "symbol",
        tr!(
            "Search symbol ({shortcut})",
            shortcut = shortcut::SYMBOL_SEARCH.label()
        ),
    )
    .icon(Icon::Magnifier)
    .label(input.symbol.unwrap_or(tr!("Search")))
    .on_click(ToolbarAction::OpenSymbolSearch);
    symbol.weight = BOLD;
    symbol.keep_label = true;
    symbol.access = Some(match input.symbol {
        Some(symbol) => tr!("Symbol: {symbol}. Search for another", symbol = symbol),
        None => tr!("Search symbol").to_owned(),
    });
    items.push(Item::Button(symbol));
    // Beside the symbol, as TradingView has it: another market on this chart. The Compare page
    // of the chart settings opens the same picker.
    items.push(Item::Button(
        Button::new("compare", tr!("Compare or add symbol"))
            .icon(Icon::PlusCircle)
            .enabled(input.chart.is_some_and(|chart| chart.compare))
            .on_click(ToolbarAction::CompareSymbol),
    ));
    items.push(Item::Separator);
    // The timeframe button, whose popover lists the presets and the pinned ones, and the
    // favorites.
    items.extend(
        timeframe_picker::bar_buttons(
            input.timeframe,
            input.favorites,
            Menu::Timeframe,
            ToolbarAction::SetTimeframe,
        )
        .into_iter()
        .map(|button| Item::Button(button.enabled(input.can_pick_timeframe))),
    );
    items.push(Item::Separator);
    let indicators_tip = if input.chart.is_some_and(|chart| !chart.indicators) {
        tr!("Indicators: this chart takes none")
    } else {
        tr!("Indicators: add one to the focused chart")
    };
    items.push(Item::Button(
        Button::new("indicators", indicators_tip)
            .icon(Icon::Waveform)
            .label(tr!("Indicators"))
            .enabled(input.chart.is_some_and(|chart| chart.indicators))
            .on_click(ToolbarAction::OpenIndicators),
    ));
    let mut favorites_button = Button::new("indicators-favorites", tr!("Favorite indicators"))
        .chevron()
        .with_menu(Menu::Indicators)
        .enabled(input.chart.is_some_and(|chart| chart.indicators));
    favorites_button.keep_label = true;
    favorites_button.optional = true;
    items.push(Item::Button(favorites_button));
    items.push(Item::Separator);
    let chart_type = input
        .chart
        .map_or(ChartType::Candles, |chart| chart.chart_type);
    let mut type_button = Button::new(
        "chart-type",
        tr!(
            "Chart type: {chart_type}",
            chart_type = crate::model::labels::chart_type(chart_type)
        ),
    )
    .enabled(input.chart.is_some_and(|chart| chart.chart_types));
    type_button.glyph = Some(Glyph::Custom(Arc::new(move |painter, rect, color| {
        type_menu::glyph(painter, rect, chart_type, color);
    })));
    type_button.menu = Some(Menu::ChartType);
    items.push(Item::Button(type_button));
    items.push(Item::Separator);

    let mut replay = Button::new(
        "replay",
        replay_tooltip(input.replay_open, input.can_replay),
    )
    .icon(Icon::Rewind)
    .enabled(input.can_replay || input.replay_open)
    .active(input.replay_open)
    .on_click(ToolbarAction::ToggleReplay);
    replay.tint = Some(theme::REPLAY);
    items.push(Item::Button(replay));
    items.push(Item::Button(
        Button::new("alert", tr!("Create price alert"))
            .icon(Icon::BellPlus)
            .enabled(
                input
                    .chart
                    .is_some_and(|chart| crate::ui::supports_alerts(chart.source)),
            )
            .on_click(ToolbarAction::CreateAlert),
    ));
    items.push(Item::Separator);

    items.push(Item::Button(
        Button::new(
            "undo",
            tr!("Undo ({shortcut})", shortcut = shortcut::UNDO.label()),
        )
        .icon(Icon::Undo)
        .enabled(input.can_undo)
        .on_click(ToolbarAction::Undo),
    ));
    items.push(Item::Button(
        Button::new(
            "redo",
            tr!("Redo ({shortcut})", shortcut = shortcut::REDO.label()),
        )
        .icon(Icon::Redo)
        .enabled(input.can_redo)
        .on_click(ToolbarAction::Redo),
    ));
    items
}

/// In display order, left to right.
fn right_items(input: &ToolbarInput) -> Vec<Item> {
    let help = if input.autosave.failed {
        tr!(
            "{layout} — Autosave could not save; choose Save layout",
            layout = input.layout_name
        )
    } else if input.unsaved {
        tr!("{layout} — unsaved changes", layout = input.layout_name)
    } else {
        input.layout_name.to_owned()
    };
    let mut layout = Button::new("layout", help.clone());
    layout.label = Some(input.layout_name.to_owned());
    layout.suffix = input.unsaved.then(|| tr!("(unsaved)").to_owned());
    layout.chevron = true;
    layout.menu = Some(Menu::Layout);
    layout.access = Some(tr!("Layout: {help}", help = help));

    let mut presets = Button::new("grid-preset", tr!("Chart grid"))
        .icon(Icon::SplitColumns)
        .enabled(input.grid.is_some());
    presets.menu = Some(Menu::Grid);

    let mut snapshot = Button::new("snapshot", tr!("Take a snapshot"))
        .icon(Icon::Camera)
        .enabled(input.chart.is_some())
        .busy(input.snapshot.working);
    snapshot.menu = Some(Menu::Snapshot);

    let watchlist_tip = if input.watchlist_visible {
        tr!("Hide Watchlists")
    } else {
        tr!("Show Watchlists")
    };
    let tree_hint = shortcut::OBJECT_TREE.label();
    let object_tree_tip = if input.object_tree_visible {
        tr!("Hide object tree ({shortcut})", shortcut = tree_hint)
    } else {
        tr!("Show object tree ({shortcut})", shortcut = tree_hint)
    };
    let doji_tip = if input.doji_visible {
        tr!(
            "Hide Doji ({shortcut})",
            shortcut = shortcut::TOGGLE_DOJI.label()
        )
    } else {
        tr!(
            "Ask Doji ({shortcut})",
            shortcut = shortcut::TOGGLE_DOJI.label()
        )
    };
    let market_flow_tip = if input.market_flow_visible {
        tr!("Hide Market Flow")
    } else {
        tr!("Show Market Flow")
    };
    let news_tip = if input.news_visible {
        tr!("Hide News")
    } else {
        tr!("Show News")
    };
    // The bar drops its right run from the front: the grid menu, the only way to the link
    // switches, stands behind the layout name so a narrow window keeps it.
    vec![
        Item::Button(layout),
        Item::Button(presets),
        Item::Button(
            Button::new("chart-settings", tr!("Chart settings"))
                .icon(Icon::Gear)
                .enabled(input.chart.is_some_and(|chart| chart.settings))
                .on_click(ToolbarAction::OpenChartSettings),
        ),
        Item::Button(snapshot),
        Item::Separator,
        Item::Button(
            Button::new("portfolio", tr!("Portfolio Tracker"))
                .icon(Icon::Briefcase)
                .on_click(ToolbarAction::OpenPortfolio),
        ),
        Item::Button(
            Button::new("pine-studio", "Pine Studio")
                .icon(Icon::AngleBrackets)
                .on_click(ToolbarAction::OpenPineStudio),
        ),
        Item::Separator,
        Item::Button(
            Button::new("doji", doji_tip)
                .icon(Icon::Doji)
                .active(input.doji_visible)
                .on_click(ToolbarAction::ToggleDoji),
        ),
        Item::Button(
            Button::new("market-flow", market_flow_tip)
                .icon(Icon::Flame)
                .active(input.market_flow_visible)
                .on_click(ToolbarAction::ToggleMarketFlow),
        ),
        Item::Button(
            Button::new("news", news_tip)
                .icon(Icon::Newspaper)
                .active(input.news_visible)
                .on_click(ToolbarAction::ToggleNews),
        ),
        Item::Button(
            Button::new("object-tree", object_tree_tip)
                .icon(Icon::Layers)
                .active(input.object_tree_visible)
                .enabled(input.can_list_objects)
                .on_click(ToolbarAction::ToggleObjectTree),
        ),
        Item::Button(
            Button::new("watchlist", watchlist_tip)
                .icon(Icon::List)
                .active(input.watchlist_visible)
                .on_click(ToolbarAction::ToggleWatchlist),
        ),
    ]
}

/// The menu under the layout button: what can be done with the layout.
fn layout_popup(
    ui: &mut Ui,
    response: &Response,
    input: &ToolbarInput,
    actions: &mut Vec<ToolbarAction>,
) {
    // As wide as the fixed rows and the layout names need. A layout row also holds a trash button
    // at its end, which the two em spaces stand in for when measuring.
    let save_hint = shortcut::SAVE.label();
    let mut rows: Vec<(&str, Option<&str>)> = vec![
        (tr!("Save layout"), Some(&save_hint)),
        (tr!("Autosave"), None),
        (tr!("New layout"), None),
        (tr!("Make a copy"), None),
        (tr!("Rename"), None),
        (tr!("Import from TradingView…"), None),
    ];
    rows.extend(
        input
            .layouts
            .iter()
            .map(|(_, name)| (name.as_str(), Some("\u{2003}\u{2003}"))),
    );
    kit::fitted_menu_rows(ui, response, egui::RectAlign::BOTTOM_END, &rows, |ui| {
        if kit::menu_item_with_shortcut(
            ui,
            Icon::Download,
            tr!("Save layout"),
            Some(&shortcut::SAVE.label()),
            true,
            false,
        ) {
            actions.push(ToolbarAction::SaveLayout);
            ui.close();
        }
        if autosave_row(ui, input.autosave) {
            actions.push(ToolbarAction::ToggleAutosave);
            ui.close();
        }
        kit::menu_separator(ui);
        if kit::menu_item(ui, Icon::Plus, tr!("New layout"), true, false) {
            actions.push(ToolbarAction::NewLayout);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::CopyDoc,
            tr!("Make a copy"),
            input.active_layout.is_some(),
            false,
        ) {
            actions.push(ToolbarAction::CopyLayout);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::Pencil,
            tr!("Rename"),
            input.active_layout.is_some(),
            false,
        ) {
            actions.push(ToolbarAction::RenameLayout);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::Download,
            tr!("Import from TradingView…"),
            true,
            false,
        ) {
            actions.push(ToolbarAction::ImportTradingView);
            ui.close();
        }
        if !input.layouts.is_empty() {
            kit::menu_separator(ui);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label(kit::text(
                    tr!("Layouts"),
                    size::CAPTION + 0.5,
                    SEMIBOLD,
                    theme::text_tertiary(),
                ));
            });
            ui.add_space(4.0);
            for (id, name) in input.layouts {
                match layout_row(ui, *id, name, input.active_layout == Some(*id)) {
                    Some(LayoutRow::Open) => {
                        actions.push(ToolbarAction::OpenLayout(*id));
                        ui.close();
                    }
                    Some(LayoutRow::Delete) => {
                        actions.push(ToolbarAction::DeleteLayout(*id));
                        ui.close();
                    }
                    None => {}
                }
            }
        }
    });
}

/// The Autosave toggle: a check while it is on, dimmed for a tab with no saved layout, and a
/// warning tint when the last autosave failed.
fn autosave_row(ui: &mut Ui, state: AutosaveState) -> bool {
    let width = ui.available_width();
    let sense = if state.available {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), sense);
    let hovered = state.available && response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 5.0, theme::selected_tint(true));
    }
    let color = if state.available {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    if state.on {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(11.0)),
            Icon::Check,
            color,
        );
    }
    let label = kit::galley(
        ui,
        tr!("Autosave"),
        size::BODY,
        REGULAR,
        color,
        width - 70.0,
    );
    let label_width = label.size().x;
    painter.galley(
        pos2(rect.left() + 32.0, rect.center().y - label.size().y / 2.0),
        label,
        color,
    );
    if state.failed {
        icons::paint(
            painter,
            Rect::from_center_size(
                pos2(rect.left() + 32.0 + label_width + 14.0, rect.center().y),
                Vec2::splat(11.0),
            ),
            Icon::TriangleFill,
            if hovered { Color32::WHITE } else { kit::ORANGE },
        );
    }
    let response = crate::ui::accessibility::label(
        response,
        if state.on {
            tr!("Autosave, on")
        } else {
            tr!("Autosave, off")
        },
    );
    let response = if state.available {
        response.on_hover_text(if state.failed {
            tr!("The last autosave could not be written. Choose Save layout.")
        } else {
            tr!("Write changes to this layout a moment after you make them.")
        })
    } else {
        response.on_hover_text(tr!(
            "Save the layout first, then Autosave can keep it up to date."
        ))
    };
    state.available && response.clicked()
}

enum LayoutRow {
    Open,
    Delete,
}

/// A saved layout in the menu: a check on the open one, the name, and a trash button on hover.
fn layout_row(ui: &mut Ui, id: u64, name: &str, current: bool) -> Option<LayoutRow> {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
    let trash = Rect::from_min_size(
        pos2(rect.right() - 26.0, rect.top() + 2.0),
        Vec2::splat(20.0),
    );
    let row = ui.interact(rect, Id::unique(("toolbar-layout-row", id)), Sense::click());
    let delete = ui
        .interact(
            trash,
            Id::unique(("toolbar-layout-delete", id)),
            Sense::click(),
        )
        .on_hover_text(tr!("Delete this layout"));
    let hovered = row.hovered() || delete.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 5.0, theme::selected_tint(true));
    }
    let color = theme::text_primary();
    if current {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(11.0)),
            Icon::Check,
            color,
        );
    }
    let label = kit::galley(ui, name, size::BODY, REGULAR, color, width - 70.0);
    painter.galley(
        pos2(rect.left() + 32.0, rect.center().y - label.size().y / 2.0),
        label,
        color,
    );
    if hovered {
        if delete.hovered() {
            painter.rect_filled(trash, 5.0, theme::ink(40));
        }
        icons::paint(
            painter,
            Rect::from_center_size(trash.center(), Vec2::splat(11.0)),
            Icon::Trash,
            theme::text_primary(),
        );
    }
    if delete.clicked() {
        Some(LayoutRow::Delete)
    } else if row.clicked() {
        Some(LayoutRow::Open)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::kit::bar::{EDGE, HEIGHT};
    use degenview_market_core::exchange::Market;

    const BINANCE_SPOT: [Listing; 1] = [Listing::new(DataSource::Binance, Market::Spot)];

    fn run(ctx: &egui::Context, raw: egui::RawInput, body: impl FnMut(&mut Ui)) {
        let mut output = ctx.run_ui(raw, body);
        output.textures_delta.clear();
    }

    fn input<'a>(layouts: &'a [(u64, String)], focused: bool) -> ToolbarInput<'a> {
        ToolbarInput {
            timeframe: Timeframe::DAY_1,
            can_pick_timeframe: true,
            pinned: &[],
            hidden: &[],
            favorites: &[],
            sources: &BINANCE_SPOT,
            layout_name: "Morning",
            unsaved: false,
            autosave: AutosaveState::default(),
            layouts,
            active_layout: None,
            watchlist_visible: true,
            market_flow_visible: false,
            news_visible: false,
            doji_visible: false,
            object_tree_visible: false,
            can_list_objects: focused,
            symbol: focused.then_some("BTCUSDT"),
            chart: focused.then_some(ToolbarChart {
                has_volume: true,
                id: 1,
                chart_type: ChartType::Candles,
                source: DataSource::Binance,
                chart_types: true,
                settings: true,
                compare: true,
                indicators: true,
            }),
            can_undo: true,
            can_redo: false,
            replay_open: false,
            can_replay: focused,
            grid: None,
            snapshot: crate::ui::workspace::snapshot_menu::SnapshotMenu {
                busy: false,
                working: false,
                hosting_unavailable: None,
                shortcut: &|_| None,
            },
            indicator_picker: Box::leak(Box::new(IndicatorPicker::new(
                Arc::new(std::sync::Mutex::new(
                    crate::store::Store::open_in_memory().expect("open"),
                )),
                crate::store::indicator_picker::PickerPlace::Chart,
                egui::Id::unique(()),
            ))),
        }
    }

    #[test]
    fn the_toolbar_draws_headlessly_with_and_without_a_focused_chart() {
        let layouts = vec![(1, "Morning".to_owned()), (2, "Swing trades".to_owned())];
        let ctx = egui::Context::default();
        for (unsaved, active, focused) in [
            (false, None, false),
            (true, Some(2), true),
            (false, None, true),
        ] {
            let mut input = input(&layouts, focused);
            input.unsaved = unsaved;
            input.active_layout = active;
            input.autosave = AutosaveState {
                available: active.is_some(),
                on: unsaved,
                failed: false,
            };
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(show(ui, &input).is_empty(), "nothing was clicked");
            });
            output.textures_delta.clear();
        }
    }

    /// How soon the toolbar, once it has settled, asks for the next frame.
    fn settled_repaint(input: &ToolbarInput) -> std::time::Duration {
        let ctx = egui::Context::default();
        let mut out = None;
        for step in 0..6 {
            let raw = egui::RawInput {
                time: Some(f64::from(step) * 0.1),
                ..screen(1400.0)
            };
            let mut frame = ctx.run_ui(raw, |ui| {
                show(ui, input);
            });
            frame.textures_delta.clear();
            out = Some(frame);
        }
        out.expect("frames")
            .viewport_output
            .values()
            .map(|viewport| viewport.repaint_delay)
            .min()
            .expect("a viewport")
    }

    #[test]
    fn the_camera_runs_while_a_snapshot_is_made_and_the_bar_is_quiet_otherwise() {
        let layouts = vec![(1, "Morning".to_owned())];
        let mut busy = input(&layouts, true);
        busy.snapshot.working = true;
        assert!(
            settled_repaint(&busy) < std::time::Duration::from_millis(100),
            "the candles only scroll if the window keeps painting"
        );
        let idle = input(&layouts, true);
        assert!(
            settled_repaint(&idle) >= std::time::Duration::from_millis(100),
            "an idle bar asks for nothing"
        );
    }

    fn screen(width: f32) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, HEIGHT))),
            ..Default::default()
        }
    }

    /// Every button's x-range, as the toolbar lays them out at `width`, and whether labels showed.
    fn layout_at(
        input: &ToolbarInput,
        width: f32,
    ) -> (bool, Vec<(f32, f32, Option<ToolbarAction>)>) {
        let ctx = egui::Context::default();
        let mut out = (false, Vec::new());
        run(&ctx, screen(width), |ui| {
            let (labels, placed) =
                bar::geometry(ui, &left_items(input), &right_items(input), width);
            out = (
                labels,
                placed
                    .into_iter()
                    .map(|button| (button.from, button.to, button.action))
                    .collect(),
            );
        });
        out
    }

    #[test]
    fn labels_fall_back_to_icons_and_no_two_buttons_overlap() {
        let layouts = Vec::new();
        let input = input(&layouts, true);
        let mut previous_labels = true;
        for width in [1600.0_f32, 1100.0, 900.0, 760.0] {
            let (labels, mut buttons) = layout_at(&input, width);
            buttons.sort_by(|a, b| a.0.total_cmp(&b.0));
            for pair in buttons.windows(2) {
                assert!(pair[0].1 <= pair[1].0, "overlap at {width}: {pair:?}");
            }
            let last = buttons.last().expect("buttons");
            assert!(last.1 <= width - EDGE + 0.5, "past the edge at {width}");
            assert!(
                previous_labels || !labels,
                "labels only go away as the bar narrows (at {width})"
            );
            previous_labels = labels;
            if width >= 1600.0 {
                assert!(labels, "a wide bar has room for the labels");
            }
        }
        assert!(!previous_labels, "760 wide has no room for labels");
    }

    /// The longer, bracketed words of the pseudo-locale still fit: no two buttons overlap or run
    /// past the edge, labels only go away as the bar narrows, and no word was left out of `tr!`.
    #[test]
    fn the_toolbar_lays_out_and_draws_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::{Screen, gallery_dir};
        let _theme = theme::RestoreDefaultTheme;
        let layouts = vec![(1, "Morning".to_owned()), (2, "Swing trades".to_owned())];
        let mut input = input(&layouts, true);
        input.unsaved = true;
        with_locale(Locale::PSEUDO, || {
            let mut previous_labels = true;
            for width in [1600.0_f32, 1100.0, 900.0, 760.0] {
                let (labels, mut buttons) = layout_at(&input, width);
                buttons.sort_by(|a, b| a.0.total_cmp(&b.0));
                for pair in buttons.windows(2) {
                    assert!(pair[0].1 <= pair[1].0, "overlap at {width}: {pair:?}");
                }
                let last = buttons.last().expect("buttons");
                assert!(last.1 <= width - EDGE + 0.5, "past the edge at {width}");
                assert!(
                    previous_labels || !labels,
                    "labels only go away as the bar narrows (at {width})"
                );
                previous_labels = labels;
            }
            assert!(!previous_labels, "760 wide has no room for labels");
            for (name, width, light) in [
                ("toolbar-pseudo-wide-dark", 1600.0, false),
                ("toolbar-pseudo-narrow-dark", 760.0, false),
                ("toolbar-pseudo-wide-light", 1600.0, true),
                ("toolbar-pseudo-narrow-light", 760.0, true),
            ] {
                // The light pictures only when asked for: the theme is shared by every test.
                if light && gallery_dir().is_none() {
                    continue;
                }
                let mut screen = Screen::new(vec2(width, HEIGHT));
                theme::apply(
                    &screen.ctx,
                    if light {
                        theme::AppTheme::Light
                    } else {
                        theme::AppTheme::Dark
                    },
                );
                let mut last = None;
                for _ in 0..3 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        show(ui, &input);
                    }));
                }
                let frame = last.expect("a frame");
                let texts = Screen::words(&frame);
                // Narrow, the bar is icons and the symbol: no words to bracket.
                assert!(
                    width < 1000.0 || texts.iter().any(|text| text.starts_with('[')),
                    "{name}: no bracketed text was drawn"
                );
                assert_eq!(
                    Screen::untranslated(&texts, &["BTCUSDT", "Morning", "1D"]),
                    Vec::<&str>::new(),
                    "{name}: text that did not go through tr!"
                );
                assert_eq!(
                    Screen::truncated_text(&frame),
                    Vec::<String>::new(),
                    "{name}: a label was cut"
                );
                screen.save(name, frame);
                if light {
                    theme::apply(&screen.ctx, theme::AppTheme::Dark);
                }
            }
        });
    }

    /// The timeframes the bar has a button for at `width`, and everything else it asks for.
    fn favorites_and_the_rest(
        favorites: &[Timeframe],
        width: f32,
    ) -> (Vec<Timeframe>, Vec<ToolbarAction>) {
        let mut data = input(&[], true);
        data.favorites = favorites;
        let mut shown = Vec::new();
        let mut rest = Vec::new();
        for action in layout_at(&data, width).1.into_iter().filter_map(|b| b.2) {
            match action {
                ToolbarAction::SetTimeframe(timeframe) => shown.push(timeframe),
                other => rest.push(other),
            }
        }
        (shown, rest)
    }

    #[test]
    fn favorites_give_way_before_any_other_button() {
        for width in [960.0_f32, 1100.0, 1300.0, 1600.0] {
            let (shown, rest) = favorites_and_the_rest(&Timeframe::PRESETS, width);
            let (_, without) = favorites_and_the_rest(&[], width);
            assert_eq!(rest, without, "a favorite cost a button at {width}");
            // The current timeframe is on the bar whatever else gives way.
            let current = input(&[], true).timeframe;
            let others: Vec<Timeframe> = shown.into_iter().filter(|tf| *tf != current).collect();
            assert_eq!(
                others,
                Timeframe::PRESETS
                    .into_iter()
                    .filter(|tf| *tf != current)
                    .take(others.len())
                    .collect::<Vec<_>>(),
                "the first favorites stay at {width}"
            );
        }
        let few = [Timeframe::MINUTE_15, Timeframe::HOUR_4, Timeframe::DAY_1];
        assert_eq!(favorites_and_the_rest(&few, 1600.0).0, few);
    }

    /// The popover hangs from the timeframe button: it has to stay that button, in that place,
    /// while stars come and go.
    #[test]
    fn the_timeframe_picker_stays_open_and_put_while_favorites_change() {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |favorites: &[Timeframe], events: Vec<egui::Event>| {
            time += 0.1;
            let mut data = input(&[], true);
            data.favorites = favorites;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 900.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, HEIGHT));
                ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
                    show(ui, &data);
                });
            });
            output.textures_delta.clear();
            // Where the popover's own "45s" chip is drawn: no favorite below is "45s".
            let chip = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == "45s" => Some(text.pos),
                    _ => None,
                });
            (egui::Popup::is_any_open(&ctx), chip)
        };
        let (at, _) = timeframe_button(&input(&[], true), 1600.0);
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&[], vec![]);
        frame(&[], vec![egui::Event::PointerMoved(at)]);
        frame(&[], vec![click(true)]);
        frame(&[], vec![click(false)]);
        frame(&[], vec![]);
        let (open, start) = frame(&[], vec![]);
        assert!(open && start.is_some(), "the picker opened");
        let both = [Timeframe::MINUTE_15, Timeframe::HOUR_4];
        for favorites in [&both[..1], &both[..], &[]] {
            frame(favorites, vec![]);
            frame(favorites, vec![]);
            assert_eq!(frame(favorites, vec![]), (true, start), "{favorites:?}");
        }
    }

    /// Clicks the centre of the button that asks for `target` and returns what the bar asked for.
    fn click_on(input: &ToolbarInput, width: f32, target: ToolbarAction) -> Vec<ToolbarAction> {
        let (_, buttons) = layout_at(input, width);
        let (from, to, _) = *buttons
            .iter()
            .find(|button| button.2 == Some(target))
            .unwrap_or_else(|| panic!("{target:?} is not on the bar at {width}"));
        let at = pos2((from + to) / 2.0, HEIGHT / 2.0);
        let ctx = egui::Context::default();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut asked = Vec::new();
        let mut time = 0.0;
        for events in [
            vec![],
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            vec![],
        ] {
            time += 0.1;
            let mut raw = screen(width);
            raw.time = Some(time);
            raw.events = events;
            run(&ctx, raw, |ui| asked.extend(show(ui, input)));
        }
        asked
    }

    /// The middle of the timeframe button as the bar lays it out at `width`.
    fn timeframe_button(input: &ToolbarInput, width: f32) -> (egui::Pos2, f32) {
        let ctx = egui::Context::default();
        let mut found = None;
        run(&ctx, screen(width), |ui| {
            let (_, placed) = bar::geometry(ui, &left_items(input), &right_items(input), width);
            found = placed
                .into_iter()
                .find(|button| button.menu == Some(Menu::Timeframe))
                .map(|button| {
                    (
                        pos2((button.from + button.to) / 2.0, HEIGHT / 2.0),
                        button.to - button.from,
                    )
                });
        });
        found.expect("the timeframe button is on the bar")
    }

    #[test]
    fn one_button_names_the_timeframe_at_every_width() {
        let layouts = Vec::new();
        let mut input = input(&layouts, true);
        input.timeframe = Timeframe::HOUR_4;
        let labelled = left_items(&input)
            .into_iter()
            .filter_map(|item| match item {
                Item::Button(button) if button.menu == Some(Menu::Timeframe) => Some(button),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(labelled.len(), 1, "one button, not a row of them");
        assert_eq!(labelled[0].label.as_deref(), Some("4h"));
        assert!(labelled[0].chevron && labelled[0].keep_label);
        // It keeps its text when the other labels go, so it is as wide as text and chevron.
        let (_, wide) = timeframe_button(&input, 1600.0);
        for width in [1100.0, 960.0, 760.0] {
            let (_, narrow) = timeframe_button(&input, width);
            assert_eq!(narrow, wide, "at {width}");
        }
    }

    /// One frame of the bar with `events`, run on `ctx` at `time`.
    fn frame_with(
        ctx: &egui::Context,
        input: &ToolbarInput,
        width: f32,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Vec<ToolbarAction> {
        let mut asked = Vec::new();
        let mut raw = screen(width);
        raw.screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 400.0)));
        raw.time = Some(time);
        raw.events = events;
        run(ctx, raw, |ui| {
            let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, HEIGHT));
            let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
            asked.extend(show(&mut bar_ui, input));
        });
        asked
    }

    /// Opens the timeframe picker with a click, lets it settle, then sends `events` and returns
    /// what the bar asked for in the frames that followed.
    fn through_the_picker(
        input: &ToolbarInput,
        typed: &str,
        key: egui::Modifiers,
    ) -> Vec<ToolbarAction> {
        let width = 1400.0;
        let (at, _) = timeframe_button(input, width);
        let ctx = egui::Context::default();
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut time = 0.0;
        let mut asked = Vec::new();
        let script = [
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
            vec![],
            vec![],
            vec![],
            vec![egui::Event::Text(typed.to_owned())],
            vec![],
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: key,
            }],
            vec![],
        ];
        for events in script {
            time += 0.1;
            asked.extend(frame_with(&ctx, input, width, time, events));
        }
        asked
    }

    #[test]
    fn a_timeframe_typed_in_the_picker_asks_to_chart_it() {
        let layouts = Vec::new();
        let input = input(&layouts, true);
        let custom = Timeframe::new(22, degenview_market_core::TimeUnit::Minute).unwrap();
        assert_eq!(
            through_the_picker(&input, "22m", egui::Modifiers::NONE),
            vec![ToolbarAction::SetTimeframe(custom)]
        );
    }

    #[test]
    fn shift_return_in_the_picker_asks_to_chart_and_add_it() {
        let layouts = Vec::new();
        let input = input(&layouts, true);
        let custom = Timeframe::new(7, degenview_market_core::TimeUnit::Hour).unwrap();
        assert_eq!(
            through_the_picker(&input, "7h", egui::Modifiers::SHIFT),
            vec![ToolbarAction::KeepAndSetTimeframe(custom)]
        );
    }

    #[test]
    fn the_timeframe_button_asks_for_nothing_by_itself() {
        let layouts = Vec::new();
        let input = input(&layouts, true);
        for width in [1400.0, 960.0] {
            let (at, _) = timeframe_button(&input, width);
            let ctx = egui::Context::default();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let mut asked = Vec::new();
            for (step, events) in [
                vec![egui::Event::PointerMoved(at)],
                vec![button(true)],
                vec![button(false)],
                vec![],
            ]
            .into_iter()
            .enumerate()
            {
                asked.extend(frame_with(&ctx, &input, width, step as f64 * 0.1, events));
            }
            assert!(asked.is_empty(), "opening the picker picks nothing");
            assert!(
                egui::Popup::is_any_open(&ctx),
                "the click opened it at {width}"
            );
        }
    }

    /// The grid menu is the only way to the link switches.
    #[test]
    fn the_grid_button_survives_the_narrowest_window() {
        let layouts = Vec::new();
        let input = input(&layouts, true);
        for width in [1400.0, 960.0] {
            let ctx = egui::Context::default();
            let mut menus = Vec::new();
            run(&ctx, screen(width), |ui| {
                let (left, right) = (left_items(&input), right_items(&input));
                let (_, buttons) = bar::geometry(ui, &left, &right, width);
                menus = buttons
                    .into_iter()
                    .filter_map(|button| button.menu)
                    .collect();
            });
            assert!(menus.contains(&Menu::Grid), "gone at {width}");
        }
    }

    #[test]
    fn indicators_are_off_on_a_chart_that_takes_none() {
        let layouts = Vec::new();
        let mut input = input(&layouts, true);
        input.chart = input.chart.map(|chart| ToolbarChart {
            indicators: false,
            ..chart
        });
        assert!(click_on(&input, 1400.0, ToolbarAction::OpenIndicators).is_empty());
    }

    #[test]
    fn each_new_button_asks_for_its_action() {
        let layouts = Vec::new();
        let mut input = input(&layouts, true);
        input.can_undo = true;
        input.can_redo = true;
        for target in [
            ToolbarAction::Undo,
            ToolbarAction::Redo,
            ToolbarAction::ToggleReplay,
            ToolbarAction::CreateAlert,
            ToolbarAction::CompareSymbol,
            ToolbarAction::OpenIndicators,
            ToolbarAction::OpenChartSettings,
        ] {
            for width in [1400.0, 960.0] {
                assert_eq!(click_on(&input, width, target), vec![target], "{target:?}");
            }
        }
    }

    #[test]
    fn indicators_favorites_button_is_a_chevron_menu() {
        let layouts = Vec::new();
        let input = input(&layouts, true);
        let (left, _) = (left_items(&input), right_items(&input));
        let buttons: Vec<&Button> = left
            .iter()
            .filter_map(|item| match item {
                Item::Button(button) => Some(button),
                _ => None,
            })
            .collect();
        let indicators: Vec<&Button> = buttons
            .iter()
            .copied()
            .filter(|button| matches!(button.menu, Some(Menu::Indicators)))
            .collect();
        assert_eq!(indicators.len(), 1, "the indicators favorites menu button");
        let favorites = indicators[0];
        assert!(favorites.chevron);
        assert!(favorites.optional);
        assert!(favorites.action.is_none());
        // The original Indicators button keeps its direct action.
        let originals: Vec<&Button> = buttons
            .iter()
            .copied()
            .filter(|button| button.action == Some(ToolbarAction::OpenIndicators))
            .collect();
        assert_eq!(originals.len(), 1);
        assert!(!originals[0].chevron);
        assert!(originals[0].action.is_some());
    }

    #[test]
    fn indicators_favorites_are_read_from_picker() {
        use crate::model::indicators::catalog::EntryKey;
        let store = Arc::new(std::sync::Mutex::new(
            crate::store::Store::open_in_memory().expect("open"),
        ));
        store
            .lock()
            .unwrap()
            .toggle_indicator_favorite(&EntryKey::Native(crate::model::BuiltIn::Volume))
            .expect("toggle favorite");
        let picker = IndicatorPicker::new(
            store,
            crate::store::indicator_picker::PickerPlace::Chart,
            egui::Id::unique(()),
        );
        let all = catalog::all(&[]);
        let favs = picker.favorite_entries(&all);
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].key, EntryKey::Native(crate::model::BuiltIn::Volume));
    }

    #[test]
    fn a_disabled_button_never_asks_for_anything() {
        let layouts = Vec::new();
        // No focused chart, nothing to undo or redo, nothing to replay.
        let mut input = input(&layouts, false);
        input.can_undo = false;
        let ctx = egui::Context::default();
        let mut buttons = Vec::new();
        run(&ctx, screen(1400.0), |ui| {
            let (left, right) = (left_items(&input), right_items(&input));
            for item in left.iter().chain(&right) {
                if let Item::Button(button) = item
                    && !button.enabled
                {
                    buttons.push(button.action);
                }
            }
            let _ = ui;
        });
        let disabled: Vec<ToolbarAction> = buttons.into_iter().flatten().collect();
        for expected in [
            ToolbarAction::Undo,
            ToolbarAction::Redo,
            ToolbarAction::ToggleReplay,
            ToolbarAction::CreateAlert,
            ToolbarAction::CompareSymbol,
            ToolbarAction::OpenIndicators,
            ToolbarAction::OpenChartSettings,
        ] {
            assert!(disabled.contains(&expected), "{expected:?} is not disabled");
        }
        // The chart-type button is disabled too, and has no action of its own.
        for target in disabled {
            assert!(click_on(&input, 1400.0, target).is_empty(), "{target:?}");
        }
    }

    /// Pictures of the bar in the states worth a look: wide, hovered, replaying, narrow, nothing
    /// focused, and with the chart-type menu open.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_toolbar() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let layouts = vec![(1, "Morning".to_owned()), (2, "Swing trades".to_owned())];
        let centre_of = |input: &ToolbarInput, width: f32, target: ToolbarAction| {
            let (_, buttons) = layout_at(input, width);
            let (from, to, _) = *buttons
                .iter()
                .find(|button| button.2 == Some(target))
                .expect("on the bar");
            pos2((from + to) / 2.0, HEIGHT / 2.0)
        };
        type Tweak = fn(&mut ToolbarInput);
        let favorites: Tweak = |input| {
            input.favorites = &[
                Timeframe::MINUTE_15,
                Timeframe::HOUR_1,
                Timeframe::HOUR_4,
                Timeframe::DAY_1,
                Timeframe::WEEK_1,
            ];
        };
        let cases: [(&str, f32, Tweak, Option<ToolbarAction>); 10] = [
            ("toolbar-wide", 1400.0, |_| {}, None),
            ("toolbar-favorites", 1400.0, favorites, None),
            ("toolbar-favorites-narrow", 960.0, favorites, None),
            (
                "toolbar-hover",
                1400.0,
                |_| {},
                Some(ToolbarAction::OpenIndicators),
            ),
            (
                "toolbar-replay",
                1400.0,
                |input| {
                    input.replay_open = true;
                    input.unsaved = true;
                    input.can_redo = true;
                },
                None,
            ),
            ("toolbar-narrow", 760.0, |_| {}, None),
            (
                "toolbar-empty",
                1400.0,
                |input| {
                    input.chart = None;
                    input.can_undo = false;
                    input.can_replay = false;
                },
                None,
            ),
            ("toolbar-tiny", 900.0, |input| input.unsaved = true, None),
            ("toolbar-narrowest", 960.0, |_| {}, None),
            (
                "toolbar-snapshot-busy",
                1400.0,
                |input| input.snapshot.working = true,
                None,
            ),
        ];
        for (name, width, tweak, hover) in cases {
            let mut input = input(&layouts, true);
            tweak(&mut input);
            let mut screen = Screen::new(vec2(width, HEIGHT));
            let events = hover
                .map(|target| vec![egui::Event::PointerMoved(centre_of(&input, width, target))])
                .unwrap_or_default();
            let mut last = None;
            for frame in 0..3 {
                let events = if frame == 0 {
                    events.clone()
                } else {
                    Vec::new()
                };
                last = Some(screen.run(events, |ui| {
                    show(ui, &input);
                }));
            }
            screen.save(name, last.expect("a frame"));
        }

        // The chart-type menu, opened with a click on its button.
        let input = input(&layouts, true);
        let width = 1400.0;
        let at = centre_of(&input, width, ToolbarAction::OpenIndicators);
        let _ = at;
        let (_, buttons) = layout_at(&input, width);
        // The left run is symbol | timeframe | Indicators | chart type | Replay, Alert | undo, redo; a
        // separator is the only gap wider than a button gap.
        let left_run: Vec<_> = buttons.iter().filter(|button| button.0 < 700.0).collect();
        let starts: Vec<usize> = std::iter::once(0)
            .chain(
                left_run
                    .windows(2)
                    .enumerate()
                    .filter(|(_, pair)| pair[1].0 - pair[0].1 > 8.0)
                    .map(|(at, _)| at + 1),
            )
            .collect();
        let type_button = *left_run[starts[3]];
        assert!(
            type_button.2.is_none(),
            "the chart-type button opens a menu"
        );
        let at = pos2((type_button.0 + type_button.1) / 2.0, HEIGHT / 2.0);
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut screen = Screen::new(vec2(width, 540.0));
        let mut last = None;
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ] {
            last = Some(screen.run(events, |ui| {
                let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, HEIGHT));
                let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
                show(&mut bar_ui, &input);
            }));
        }
        screen.save("toolbar-chart-type-menu", last.expect("a frame"));
    }

    /// Pictures of the timeframe picker in both themes: the button closed, the popover open on
    /// the current timeframe, with a typed one, with text that is none, with a pinned chip and
    /// with the warning for a chart whose source cannot draw the highlighted timeframe.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_timeframe_picker() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use degenview_market_core::TimeUnit;
        if gallery_dir().is_none() {
            return;
        }
        let _theme = theme::RestoreDefaultTheme;
        let layouts = vec![(1, "Morning".to_owned())];
        let pinned = [Timeframe::new(22, TimeUnit::Minute).unwrap()];
        let width = 920.0;
        // (name, pinned, sources, text typed into the field; `None` leaves the popover closed)
        let warned: [Listing; 2] = [DataSource::Binance, DataSource::CoinGecko].map(Listing::from);
        type Case<'a> = (&'a str, &'a [Timeframe], &'a [Listing], Option<&'a str>);
        let starred = [Timeframe::MINUTE_15, Timeframe::HOUR_1, Timeframe::DAY_1];
        let cases: [Case; 8] = [
            ("closed", &[], &BINANCE_SPOT[..], None),
            ("starred", &[], &BINANCE_SPOT[..], Some("")),
            ("open", &[], &BINANCE_SPOT[..], Some("")),
            ("typed", &[], &BINANCE_SPOT[..], Some("22m")),
            ("error", &[], &BINANCE_SPOT[..], Some("30s")),
            ("pinned", &pinned, &BINANCE_SPOT[..], Some("")),
            ("warning", &pinned, &warned[..], Some("1m")),
            ("customize", &pinned, &BINANCE_SPOT[..], Some("")),
        ];
        for (theme_name, app_theme) in [
            ("dark", theme::AppTheme::Dark),
            ("light", theme::AppTheme::Light),
        ] {
            for (name, pinned, sources, typed) in cases {
                let mut input = input(&layouts, true);
                input.timeframe = Timeframe::HOUR_1;
                input.pinned = pinned;
                if name == "starred" {
                    input.favorites = &starred;
                }
                input.sources = sources;
                let height = if typed.is_some() { 640.0 } else { HEIGHT };
                let mut screen = Screen::new(vec2(width, height));
                theme::apply(&screen.ctx, app_theme);
                let (at, _) = timeframe_button(&input, width);
                let click = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                let mut script = vec![vec![]];
                if let Some(text) = typed {
                    script.extend([
                        vec![egui::Event::PointerMoved(at)],
                        vec![click(true)],
                        vec![click(false)],
                        vec![],
                        vec![],
                        vec![],
                    ]);
                    if !text.is_empty() {
                        script.push(vec![egui::Event::Text(text.to_owned())]);
                    }
                    // The pointer rests away from the popover, so no chip looks hovered.
                    script.extend([
                        vec![egui::Event::PointerMoved(pos2(width - 5.0, 5.0))],
                        vec![],
                    ]);
                } else {
                    script.extend([vec![], vec![]]);
                }
                let mut last = None;
                for events in script {
                    last = Some(screen.run(events, |ui| {
                        let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, HEIGHT));
                        let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
                        show(&mut bar_ui, &input);
                    }));
                }
                let gallery_click = |at, pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                if name == "customize" {
                    // Where "Customize" is drawn, found in the frame just painted.
                    let at = last
                        .as_ref()
                        .and_then(|frame| {
                            frame
                                .shapes
                                .iter()
                                .find_map(|clipped| match &clipped.shape {
                                    egui::Shape::Text(text)
                                        if text.galley.text() == "Customize" =>
                                    {
                                        Some(text.pos + vec2(10.0, 5.0))
                                    }
                                    _ => None,
                                })
                        })
                        .expect("the Customize button is drawn");
                    for events in [
                        vec![egui::Event::PointerMoved(at)],
                        vec![gallery_click(at, true)],
                        vec![gallery_click(at, false)],
                        vec![egui::Event::PointerMoved(pos2(width - 5.0, 5.0))],
                        vec![],
                        vec![],
                    ] {
                        last = Some(screen.run(events, |ui| {
                            let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, HEIGHT));
                            let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
                            show(&mut bar_ui, &input);
                        }));
                    }
                }
                screen.save(
                    &format!("timeframe-picker-{name}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}
