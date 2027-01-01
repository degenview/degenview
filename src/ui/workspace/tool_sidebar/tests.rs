use super::flyout::{FLYOUT_CORNER, Flyout};
use super::layout::{BUTTON, SPACING};
use super::*;
use crate::model::ToolGroup;
use crate::model::drawings::tool_menu::ToolMenu;
use eframe::egui::{self, Id, Pos2, Rect, Vec2, pos2, vec2};

#[test]
fn the_strip_draws_headlessly_in_every_state() {
    let ctx = egui::Context::default();
    for (tool, paper, market, unseen) in [
        (Tool::Cursor, false, true, 0),
        (Tool::FibRetracement, true, true, 3),
        (Tool::Ruler, false, false, 120),
    ] {
        let mut input = state();
        input.hand.tool = tool;
        input.prefs.magnet = MagnetMode::Weak;
        input.paper_open = paper;
        input.zoom.has_market = market;
        input.unseen_alerts = unseen;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(show(ui, &input).is_empty(), "nothing was clicked");
        });
        output.textures_delta.clear();
    }
}

/// A list of favorites that are all tools.
fn favs(tools: &[Tool]) -> Arc<Vec<Favorite>> {
    Arc::new(tools.iter().copied().map(Favorite::Tool).collect())
}

fn state() -> ToolSidebarInput {
    ToolSidebarInput {
        hand: Hand {
            tool: Tool::Cursor,
            zoom_armed: false,
            cursor: CursorMode::Cross,
        },
        prefs: DrawingPrefs {
            keep_drawing: true,
            sync: None,
            ..DrawingPrefs::default()
        },
        zoom: ZoomState {
            has_market: true,
            can_zoom_out: false,
        },
        drawings: DrawingsState {
            any: true,
            all_locked: false,
            hidden: false,
        },
        paper_open: false,
        unseen_alerts: 0,
        favorites: Arc::default(),
    }
}

/// The resting strip with this in hand.
fn holding(tool: Tool, zoom_armed: bool, cursor: CursorMode) -> ToolSidebarInput {
    ToolSidebarInput {
        hand: Hand {
            tool,
            zoom_armed,
            cursor,
        },
        ..state()
    }
}

/// Runs the strip in a screen of `size`, feeding it `events`, and returns what it asked for
/// and the grouped menu's rectangle if it is open.
fn frame(
    ctx: &egui::Context,
    time: &mut f64,
    size: Vec2,
    events: Vec<egui::Event>,
    input: &ToolSidebarInput,
) -> (Vec<ToolSidebarAction>, Option<Rect>) {
    *time += 0.1;
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(raw, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
            |ui| actions = show(ui, input),
        );
    });
    output.textures_delta.clear();
    let menu = egui::Popup::is_any_open(ctx)
        .then(|| {
            ctx.memory(|memory| {
                memory
                    .layer_ids()
                    .filter(|layer| layer.order == egui::Order::Foreground)
                    .find_map(|layer| memory.area_rect(layer.id))
            })
        })
        .flatten();
    (actions, menu)
}

fn click(
    ctx: &egui::Context,
    time: &mut f64,
    size: Vec2,
    at: Pos2,
    input: &ToolSidebarInput,
) -> Vec<ToolSidebarAction> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(ctx, time, size, vec![egui::Event::PointerMoved(at)], input);
    frame(ctx, time, size, vec![button(true)], input);
    frame(ctx, time, size, vec![button(false)], input).0
}

/// The grouped tile's arrow, where its menu opens from.
const GROUP_ARROW: Pos2 = pos2(31.0, 236.0);

/// The patterns tile's arrow, where its menu opens from.
const PATTERNS_ARROW: Pos2 = pos2(31.0, 156.0);

/// The forecasting, volume and measurement tile's arrow.
const FORECAST_ARROW: Pos2 = pos2(31.0, 196.0);

#[test]
fn the_grouped_menu_opens_from_the_arrow_lists_every_tool_and_arms_the_pick() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let input = state();
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    // A click on the tile itself arms its tool and opens nothing.
    let actions = click(&ctx, &mut time, size, pos2(14.0, 220.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::Brush)]);
    assert!(frame(&ctx, &mut time, size, Vec::new(), &input).1.is_none());

    // The arrow opens the menu, beside the strip and whole on a tall window.
    let actions = click(&ctx, &mut time, size, GROUP_ARROW, &input);
    assert!(actions.is_empty());
    let mut menu = None;
    for _ in 0..3 {
        menu = frame(&ctx, &mut time, size, Vec::new(), &input).1;
    }
    let menu = menu.expect("the menu is open");
    assert!(
        menu.left() >= WIDTH,
        "beside the strip, not over it: {menu:?}"
    );
    assert!(
        menu.height() > 540.0,
        "every row fits on a tall window: {menu:?}"
    );
    assert!(menu.bottom() <= size.y, "{menu:?}");
}

#[test]
fn the_grouped_menu_scrolls_on_a_short_window_and_stays_on_screen() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 420.0));
    let input = state();
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    click(&ctx, &mut time, size, GROUP_ARROW, &input);
    let mut menu = None;
    for _ in 0..3 {
        menu = frame(&ctx, &mut time, size, Vec::new(), &input).1;
    }
    let menu = menu.expect("open");
    assert!(
        menu.top() >= 0.0 && menu.bottom() <= size.y + 0.5,
        "{menu:?}"
    );
}

/// The Lines tile's arrow, where its menu opens from.
const LINES_ARROW: Pos2 = pos2(31.0, 76.0);
/// The arrow of the Fibonacci and Gann tile, below the Lines tile.
const FIB_ARROW: Pos2 = pos2(31.0, 116.0);

/// Opens the menu from `arrow` on a tall window and returns the tools its rows arm, top to
/// bottom, each by clicking it in a fresh strip.
fn tools_armed_by_the_menu(arrow: Pos2) -> (Rect, Vec<Tool>) {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 1100.0));
    let input = state();
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    click(&ctx, &mut time, size, arrow, &input);
    let mut menu = None;
    for _ in 0..3 {
        menu = frame(&ctx, &mut time, size, Vec::new(), &input).1;
    }
    let menu = menu.expect("open");
    let mut armed = Vec::new();
    let mut y = menu.top() + 40.0;
    while y < menu.bottom() - 10.0 {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        click(&ctx, &mut time, size, arrow, &input);
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, pos2(menu.left() + 60.0, y), &input);
        if let [ToolSidebarAction::Arm(tool)] = actions[..] {
            assert!(Tool::GROUPED.contains(&tool));
            if !armed.contains(&tool) {
                armed.push(tool);
            }
            // It closed.
            let after = frame(&ctx, &mut time, size, Vec::new(), &input).1;
            assert!(after.is_none(), "the menu stays open after {tool:?}");
        }
        y += 10.0;
    }
    (menu, armed)
}

#[test]
fn picking_a_row_arms_that_tool_and_closes_the_menu() {
    let (_, armed) = tools_armed_by_the_menu(GROUP_ARROW);
    let expected: Vec<Tool> = ToolGroup::MENU
        .iter()
        .flat_map(|group| Tool::in_group(*group))
        .collect();
    assert_eq!(armed, expected, "every row, in order");
    assert_eq!(armed.len(), 16);
}

/// The cursor tile's centre.
const CURSOR_TILE: Pos2 = pos2(WIDTH / 2.0, 10.0 + BUTTON / 2.0);

/// The cursor tile's arrow, where its menu opens from.
const CURSOR_ARROW: Pos2 = pos2(31.0, 36.0);

fn open_cursor_menu(input: &ToolSidebarInput) -> (egui::Context, f64, Rect) {
    let size = vec2(900.0, 700.0);
    let ctx = egui::Context::default();
    let mut time = 0.0;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), input);
    }
    click(&ctx, &mut time, size, CURSOR_ARROW, input);
    let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), input);
    let menu = menu.expect("a click on the cursor tile's arrow opens its menu");
    (ctx, time, menu)
}

/// The centre of the `n`th row of the cursor menu (the toggle is row `CursorMode::ALL.len()`
/// and sits after the separator).
fn cursor_row(menu: Rect, n: usize) -> Pos2 {
    let separator = if n >= CursorMode::ALL.len() { 9.0 } else { 0.0 };
    pos2(
        menu.center().x,
        menu.top() + 5.0 + 32.0 * n as f32 + 16.0 + separator,
    )
}

/// Whether a frame with the pointer resting on `at` for a while draws a strip label.
fn label_after_resting_on(
    ctx: &egui::Context,
    at: Pos2,
    label: &str,
    before_frame: impl Fn(&egui::Context),
) -> bool {
    fn has_text(shape: &egui::Shape, label: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text() == label,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_text(shape, label)),
            _ => false,
        }
    }
    let (mut time, size, input) = (0.0, vec2(900.0, 900.0), state());
    let mut shown = false;
    for step in 0..8 {
        time += 0.1;
        before_frame(ctx);
        let events = if step == 0 {
            vec![egui::Event::PointerMoved(at)]
        } else {
            Vec::new()
        };
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
                |ui| {
                    show(ui, &input);
                },
            );
        });
        output.textures_delta.clear();
        shown = output
            .shapes
            .iter()
            .any(|clipped| has_text(&clipped.shape, label));
    }
    shown
}

/// The label of the cursor tile, drawn once the pointer has rested on the tile.
const CURSOR_LABEL: &str = "Cursors";

#[test]
fn a_tile_shows_its_label_once_the_pointer_rests_on_it() {
    let ctx = egui::Context::default();
    assert!(label_after_resting_on(
        &ctx,
        CURSOR_TILE,
        CURSOR_LABEL,
        |_| {}
    ));
}

#[test]
fn a_popup_open_elsewhere_does_not_silence_the_labels() {
    // egui keeps one popup open per window: a menu of the top bar or a context menu, kept open
    // by the view that shows it, must not hide the strip's labels.
    let ctx = egui::Context::default();
    let elsewhere = Id::unique("a popup of some other view");
    let shown = label_after_resting_on(&ctx, CURSOR_TILE, CURSOR_LABEL, |ctx| {
        egui::Popup::open_id(ctx, elsewhere)
    });
    assert!(egui::Popup::is_any_open(&ctx), "the popup stayed open");
    assert!(shown);
}

#[test]
fn a_menu_of_the_strip_takes_the_place_of_its_own_tiles_label() {
    let ctx = egui::Context::default();
    let open = |ctx: &egui::Context| {
        if !egui::Popup::is_any_open(ctx) {
            egui::Popup::open_id(ctx, Flyout::Cursors.popup_id());
        }
    };
    assert!(!label_after_resting_on(
        &ctx,
        CURSOR_TILE,
        CURSOR_LABEL,
        open
    ));
}

#[test]
fn a_menu_of_the_strip_leaves_the_labels_of_tiles_away_from_it() {
    // The cursor menu hangs from the top; the bell is at the foot of the strip.
    let ctx = egui::Context::default();
    let open = |ctx: &egui::Context| {
        if !egui::Popup::is_any_open(ctx) {
            egui::Popup::open_id(ctx, Flyout::Cursors.popup_id());
        }
    };
    let bell = pos2(WIDTH / 2.0, 900.0 - 10.0 - BUTTON / 2.0);
    assert!(label_after_resting_on(
        &ctx,
        bell,
        "View Price Alerts",
        open
    ));
    assert!(egui::Popup::is_id_open(&ctx, Flyout::Cursors.popup_id()));
}

#[test]
fn a_click_on_the_cursor_tile_with_the_cursor_in_hand_opens_its_menu_and_picks_nothing() {
    let size = vec2(900.0, 700.0);
    for cursor in CursorMode::ALL {
        let input = holding(Tool::Cursor, false, cursor);
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let (actions, _) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(actions.is_empty());
        let actions = click(&ctx, &mut time, size, CURSOR_TILE, &input);
        assert!(actions.is_empty(), "{cursor:?}: {actions:?}");
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_some(), "{cursor:?}: the click opened no menu");
        // The same click shuts it again.
        click(&ctx, &mut time, size, CURSOR_TILE, &input);
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_none(), "{cursor:?}: the second click left it open");
    }
}

#[test]
fn a_click_on_the_cursor_tile_with_a_tool_armed_asks_for_the_cursor_back() {
    let size = vec2(900.0, 700.0);
    let input = holding(Tool::TrendLine, true, CursorMode::Dot);
    let ctx = egui::Context::default();
    let mut time = 0.0;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let actions = click(&ctx, &mut time, size, CURSOR_TILE, &input);
    assert_eq!(actions, vec![ToolSidebarAction::SetCursor(CursorMode::Dot)]);
    let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
    assert!(menu.is_none(), "putting the tool down opens no menu");
}

#[test]
fn the_cursor_tiles_arrow_opens_the_menu_without_picking_anything() {
    let size = vec2(900.0, 700.0);
    for cursor in CursorMode::ALL {
        let input = holding(Tool::Cursor, false, cursor);
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, CURSOR_ARROW, &input);
        assert!(
            actions.is_empty(),
            "opening the menu changes nothing: {actions:?}"
        );
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_some(), "{cursor:?}: the menu is open");
    }
}

#[test]
fn a_right_click_on_a_tile_does_nothing() {
    let size = vec2(900.0, 700.0);
    let input = state();
    let ctx = egui::Context::default();
    let mut time = 0.0;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    for at in [CURSOR_TILE, pos2(14.0, 60.0), pos2(14.0, 220.0)] {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut time,
            size,
            vec![egui::Event::PointerMoved(at)],
            &input,
        );
        frame(&ctx, &mut time, size, vec![button(true)], &input);
        let (actions, _) = frame(&ctx, &mut time, size, vec![button(false)], &input);
        assert!(actions.is_empty(), "{at:?}: {actions:?}");
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_none(), "{at:?}: a right-click opened a menu");
    }
}

#[test]
fn picking_a_cursor_row_reports_it_and_closes_the_menu() {
    let size = vec2(900.0, 700.0);
    for (n, cursor) in CursorMode::ALL.into_iter().enumerate() {
        let input = state();
        let (ctx, mut time, menu) = open_cursor_menu(&input);
        let actions = click(&ctx, &mut time, size, cursor_row(menu, n), &input);
        assert_eq!(actions, vec![ToolSidebarAction::SetCursor(cursor)]);
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_none(), "picking {cursor:?} closes the menu");
    }
}

#[test]
fn a_cursors_star_marks_a_favorite_without_picking_the_cursor_or_closing_the_menu() {
    let size = vec2(900.0, 700.0);
    for starred in [Vec::new(), vec![Favorite::Cursor(CursorMode::Dot)]] {
        let input = ToolSidebarInput {
            favorites: Arc::new(starred),
            ..state()
        };
        for (n, mode) in CursorMode::ALL.into_iter().enumerate() {
            let (ctx, mut time, menu) = open_cursor_menu(&input);
            let row = cursor_row(menu, n);
            let star = pos2(menu.right() - 21.0, row.y);
            let actions = click(&ctx, &mut time, size, star, &input);
            assert_eq!(
                actions,
                [ToolSidebarAction::ToggleFavorite(Favorite::Cursor(mode))]
            );
            let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(menu.is_some(), "the menu closed on the star of {mode:?}");
        }
    }
}

#[test]
fn the_values_tooltip_switch_keeps_the_menu_open() {
    let size = vec2(900.0, 700.0);
    let input = state();
    let (ctx, mut time, menu) = open_cursor_menu(&input);
    let toggle = cursor_row(menu, CursorMode::ALL.len());
    let actions = click(&ctx, &mut time, size, toggle, &input);
    assert_eq!(actions, vec![ToolSidebarAction::ToggleValuesTooltip]);
    let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
    assert!(menu.is_some(), "a switch does not close the menu");
}

#[test]
fn the_cursor_menu_is_as_wide_as_its_rows_need() {
    let input = state();
    let (ctx, _, menu) = open_cursor_menu(&input);
    let mut wanted = 0.0;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        wanted = cursor_menu::width(ui);
    });
    output.textures_delta.clear();
    assert!(
        (menu.width() - wanted).abs() <= 1.0,
        "the popup is {} wide, its rows need {wanted}",
        menu.width()
    );
    // The longest row is the switch's label: it, the switch and their padding fit, no more.
    assert!(wanted < 300.0, "no guessed width: {wanted}");
}

/// Lets the strip settle, then returns whether a menu is open.
fn open_after(ctx: &egui::Context, time: &mut f64, size: Vec2, input: &ToolSidebarInput) -> bool {
    let mut open = false;
    for _ in 0..3 {
        open = frame(ctx, time, size, Vec::new(), input).1.is_some();
    }
    open
}

#[test]
fn a_tile_whose_tool_is_in_hand_opens_its_menu_and_shuts_it_again_instead_of_arming() {
    let size = vec2(900.0, 900.0);
    // Each tile with a menu, with the tool it shows armed: the click opens the menu.
    for (y, tool) in [
        (60.0, Tool::TrendLine),
        (100.0, Tool::FibRetracement),
        (140.0, Tool::XabcdPattern),
        (180.0, Tool::LongPosition),
        (220.0, Tool::Brush),
        (260.0, Tool::Text),
    ] {
        let input = holding(tool, false, CursorMode::Cross);
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, pos2(14.0, y), &input);
        assert!(actions.is_empty(), "{tool:?}: {actions:?}");
        assert!(
            open_after(&ctx, &mut time, size, &input),
            "{tool:?}: no menu"
        );
        click(&ctx, &mut time, size, pos2(14.0, y), &input);
        assert!(
            !open_after(&ctx, &mut time, size, &input),
            "{tool:?}: still open"
        );
    }
}

#[test]
fn a_tile_arms_a_tool_that_is_not_in_hand_and_opens_nothing() {
    let size = vec2(900.0, 900.0);
    // Another tool, Zoom In and nothing at all are in hand: the tile arms what it shows.
    for held in [Tool::Rectangle, Tool::Cursor] {
        for zoom_armed in [false, true] {
            let input = holding(held, zoom_armed, CursorMode::Cross);
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            let actions = click(&ctx, &mut time, size, pos2(14.0, 60.0), &input);
            assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::TrendLine)]);
            assert!(!open_after(&ctx, &mut time, size, &input));
        }
    }
}

#[test]
fn the_arrow_opens_the_menu_without_arming_whatever_is_in_hand() {
    let size = vec2(900.0, 900.0);
    for held in [Tool::Cursor, Tool::Rectangle, Tool::TrendLine] {
        let input = holding(held, false, CursorMode::Cross);
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, LINES_ARROW, &input);
        assert!(actions.is_empty(), "{held:?}: {actions:?}");
        assert!(open_after(&ctx, &mut time, size, &input), "{held:?}");
        click(&ctx, &mut time, size, LINES_ARROW, &input);
        assert!(!open_after(&ctx, &mut time, size, &input), "{held:?}");
    }
}

#[test]
fn the_arrow_is_the_bottom_right_corner_and_the_rest_of_the_tile_arms() {
    let size = vec2(900.0, 900.0);
    let input = state();
    let (left, top) = ((WIDTH - BUTTON) / 2.0, 10.0 + BUTTON + SPACING);
    // Every point of the Lines tile on a 2 point grid: only the corner square opens the menu.
    for column in 0..(BUTTON as i32 / 2) {
        for row in 0..(BUTTON as i32 / 2) {
            let at = pos2(
                left + column as f32 * 2.0 + 1.0,
                top + row as f32 * 2.0 + 1.0,
            );
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            let actions = click(&ctx, &mut time, size, at, &input);
            let in_corner =
                at.x >= left + BUTTON - FLYOUT_CORNER && at.y >= top + BUTTON - FLYOUT_CORNER;
            if in_corner {
                assert!(actions.is_empty(), "{at:?}: {actions:?}");
                assert!(open_after(&ctx, &mut time, size, &input), "{at:?}");
            } else {
                assert_eq!(
                    actions,
                    vec![ToolSidebarAction::Arm(Tool::TrendLine)],
                    "{at:?}"
                );
                assert!(!open_after(&ctx, &mut time, size, &input), "{at:?}");
            }
        }
    }
}

#[test]
fn a_click_on_another_tile_with_a_menu_open_closes_it_and_arms_that_tile() {
    let size = vec2(900.0, 900.0);
    let input = state();
    let ctx = egui::Context::default();
    let mut time = 0.0;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    click(&ctx, &mut time, size, LINES_ARROW, &input);
    assert!(open_after(&ctx, &mut time, size, &input));
    let actions = click(&ctx, &mut time, size, pos2(14.0, 100.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::FibRetracement)]);
    assert!(!open_after(&ctx, &mut time, size, &input));
}

#[test]
fn the_cursor_tile_is_lit_while_nothing_else_is_in_hand() {
    assert!(state().hand.is_at_rest());
    for held in [Tool::TrendLine, Tool::Ruler, Tool::Brush] {
        let input = holding(held, false, CursorMode::Cross);
        assert!(!input.hand.is_at_rest(), "{held:?}");
    }
    let zooming = holding(Tool::Cursor, true, CursorMode::Cross);
    assert!(!zooming.hand.is_at_rest());
}

#[test]
fn escape_shuts_an_open_menu_and_is_spent_on_it() {
    let size = vec2(900.0, 900.0);
    let input = state();
    let escape = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    // Every tile with a menu: its menu takes the key and nothing behind it does.
    for at in [
        CURSOR_ARROW,
        LINES_ARROW,
        FIB_ARROW,
        PATTERNS_ARROW,
        FORECAST_ARROW,
        GROUP_ARROW,
    ] {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        click(&ctx, &mut time, size, at, &input);
        assert!(open_after(&ctx, &mut time, size, &input), "{at:?}");
        let raw = egui::RawInput {
            events: vec![escape(true)],
            ..Default::default()
        };
        let mut spent = false;
        let mut output = ctx.run_ui(raw, |ui| spent = close_menu_on_escape(ui.ctx()));
        output.textures_delta.clear();
        assert!(spent, "{at:?}: the menu left the key to the chart");
        assert!(!open_after(&ctx, &mut time, size, &input), "{at:?}");
        // With nothing open the key is the chart's.
        let mut spent = true;
        let raw = egui::RawInput {
            events: vec![escape(true)],
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| spent = close_menu_on_escape(ui.ctx()));
        output.textures_delta.clear();
        assert!(!spent, "{at:?}");
    }
}

#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_cursor_menu() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let _restore = theme::RestoreDefaultTheme;
    for (name, cursor, light) in [
        ("cursor-menu-cross", CursorMode::Cross, false),
        ("cursor-menu-eraser", CursorMode::Eraser, false),
        ("cursor-menu-dot-light", CursorMode::Dot, true),
    ] {
        let mut screen = Screen::new(vec2(360.0, 260.0));
        theme::apply(
            &screen.ctx,
            if light {
                theme::AppTheme::Light
            } else {
                theme::AppTheme::Dark
            },
        );
        let input = ToolSidebarInput {
            favorites: Arc::new(vec![
                Favorite::Cursor(CursorMode::Cross),
                Favorite::Cursor(CursorMode::Eraser),
            ]),
            ..holding(Tool::Cursor, false, cursor)
        };
        let run = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 260.0))),
                    |ui| {
                        show(ui, &input);
                    },
                );
            })
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: CURSOR_ARROW,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..3 {
            run(&mut screen, Vec::new());
        }
        run(&mut screen, vec![egui::Event::PointerMoved(CURSOR_ARROW)]);
        run(&mut screen, vec![button(true)]);
        run(&mut screen, vec![button(false)]);
        let mut last = None;
        for _ in 0..4 {
            last = Some(run(&mut screen, Vec::new()));
        }
        screen.save(name, last.expect("a frame"));
    }
}

/// A menu is as wide as its longest row needs, no more and no less: nothing is cut and no width
/// is guessed.
fn assert_menu_fits_its_rows(menu: Rect, which: ToolMenu) {
    let ctx = egui::Context::default();
    let mut wanted = 0.0;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        wanted = Flyout::Tools(which).width(ui);
    });
    output.textures_delta.clear();
    assert!(
        (menu.width() - wanted).abs() <= 1.0,
        "{which:?}: the popup is {} wide, its rows need {wanted}",
        menu.width()
    );
}

#[test]
fn the_lines_menu_lists_lines_channels_and_pitchforks_in_order() {
    let (menu, armed) = tools_armed_by_the_menu(LINES_ARROW);
    let expected: Vec<Tool> = ToolGroup::LINE_MENU
        .iter()
        .flat_map(|group| Tool::in_group(*group))
        .collect();
    assert_eq!(armed, expected, "every row, in order");
    assert_eq!(armed.len(), 17);
    assert_eq!(armed[0], Tool::TrendLine);
    assert_eq!(armed[9], Tool::ParallelChannel);
    assert_eq!(armed[13], Tool::Pitchfork);
    assert!(menu.left() >= WIDTH);
    assert_menu_fits_its_rows(menu, ToolMenu::Lines);
}

#[test]
fn the_fibonacci_menu_lists_fibonacci_then_gann_in_order() {
    let (menu, armed) = tools_armed_by_the_menu(FIB_ARROW);
    let expected: Vec<Tool> = ToolGroup::FIB_MENU
        .iter()
        .flat_map(|group| Tool::in_group(*group))
        .collect();
    assert_eq!(armed, expected, "every row, in order");
    assert_eq!(armed.len(), Tool::fib_tools().count());
    assert_eq!(armed[0], Tool::FibRetracement);
    assert!(menu.left() >= WIDTH);
    assert_menu_fits_its_rows(menu, ToolMenu::Fib);
}

#[test]
fn the_patterns_menu_lists_patterns_waves_and_cycles_in_order() {
    let (menu, armed) = tools_armed_by_the_menu(PATTERNS_ARROW);
    let expected: Vec<Tool> = ToolGroup::PATTERN_MENU
        .iter()
        .flat_map(|group| Tool::in_group(*group))
        .collect();
    assert_eq!(armed, expected, "every row, in order");
    assert_eq!(armed.len(), 14);
    assert_eq!(armed[0], Tool::XabcdPattern);
    assert_eq!(armed[6], Tool::ElliottImpulse);
    assert_eq!(armed[11], Tool::CyclicLines);
    assert!(menu.left() >= WIDTH);
    assert_menu_fits_its_rows(menu, ToolMenu::Patterns);
}

#[test]
fn the_forecast_menu_lists_forecasting_volume_and_measurement_in_order() {
    let (menu, armed) = tools_armed_by_the_menu(FORECAST_ARROW);
    let expected: Vec<Tool> = ToolGroup::FORECAST_MENU
        .iter()
        .flat_map(|group| Tool::in_group(*group))
        .collect();
    assert_eq!(armed, expected, "every row, in order");
    assert_eq!(armed.len(), 12);
    assert_eq!(armed[0], Tool::LongPosition);
    assert_eq!(armed[6], Tool::AnchoredVwap);
    assert_eq!(armed[9], Tool::PriceRange);
    assert!(menu.left() >= WIDTH);
    assert_menu_fits_its_rows(menu, ToolMenu::Forecast);
}

#[test]
fn the_forecast_tile_shows_its_last_tool_and_a_click_arms_it() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let mut input = state();
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let actions = click(&ctx, &mut time, size, pos2(14.0, 180.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::LongPosition)]);
    input.prefs.remember_tool(Tool::DateAndPriceRange);
    let actions = click(&ctx, &mut time, size, pos2(14.0, 180.0), &input);
    assert_eq!(
        actions,
        vec![ToolSidebarAction::Arm(Tool::DateAndPriceRange)]
    );
    assert!(ToolMenu::Forecast.contains(Tool::AnchoredVolumeProfile));
    assert!(
        !ToolMenu::Forecast.contains(Tool::SineLine) && !ToolMenu::Patterns.contains(Tool::Sector)
    );
}

#[test]
fn the_patterns_tile_shows_its_last_tool_and_a_click_arms_it() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let mut input = state();
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let actions = click(&ctx, &mut time, size, pos2(14.0, 140.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::XabcdPattern)]);
    input.prefs.remember_tool(Tool::SineLine);
    let actions = click(&ctx, &mut time, size, pos2(14.0, 140.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::SineLine)]);
    assert!(ToolMenu::Patterns.contains(Tool::ElliottTripleCombo));
    assert!(!ToolMenu::Patterns.contains(Tool::Arc) && !ToolMenu::Shapes.contains(Tool::SineLine));
}

#[test]
fn zoom_in_sits_under_the_ruler_and_a_click_arms_the_mode() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let mut input = state();
    input.zoom.has_market = true;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    // The ruler is the ninth row's neighbour above: rows are 40 points apart from y = 10.
    let ruler = 10.0 + 40.0 * 7.0 + BUTTON / 2.0;
    let zoom = ruler + 40.0;
    let actions = click(&ctx, &mut time, size, pos2(22.0, ruler), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::Ruler)]);
    let actions = click(&ctx, &mut time, size, pos2(22.0, zoom), &input);
    assert_eq!(actions, vec![ToolSidebarAction::ArmZoomIn]);
    // The mode is its own state: lit from it, whatever drawing tool is armed.
    input.hand.zoom_armed = true;
    let actions = click(&ctx, &mut time, size, pos2(22.0, zoom), &input);
    assert_eq!(actions, vec![ToolSidebarAction::ArmZoomIn]);
}

#[test]
fn zoom_out_appears_under_zoom_in_only_with_a_zoom_to_go_back_from() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let mut input = state();
    input.zoom.has_market = true;
    let zoom_out = 10.0 + 40.0 * 9.0 + BUTTON / 2.0;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    // Nothing there: the row below Zoom in is the magnet, whose click is not Zoom out.
    let actions = click(&ctx, &mut time, size, pos2(22.0, zoom_out), &input);
    assert!(!actions.contains(&ToolSidebarAction::ZoomOut));
    input.zoom.can_zoom_out = true;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let actions = click(&ctx, &mut time, size, pos2(22.0, zoom_out), &input);
    assert_eq!(actions, vec![ToolSidebarAction::ZoomOut]);
}

/// The options are dropped from the last up, then Zoom out, then Zoom in; the tools and the foot
/// never are.
#[test]
fn a_shorter_window_drops_the_options_before_the_zoom_and_never_a_tool() {
    let mut input = state();
    input.zoom.can_zoom_out = true;
    let (head, foot) = (entries::head(&input), entries::foot(&input));
    let drawn = |height: f32| -> Vec<Id> {
        let strip = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, height));
        layout::arrange(strip, &head, &foot)
            .iter()
            .filter_map(|(_, entry)| match &entry.content {
                Content::Tile(tile, _) => Some(tile.id()),
                Content::Rule => None,
            })
            .collect()
    };
    let optional = [
        "zoom-in", "zoom-out", "magnet", "keep", "sync", "lock", "hide",
    ]
    .map(tile::tile_id);
    let all = drawn(1000.0);
    assert!(optional.iter().all(|id| all.contains(id)));
    let mut kept = optional.len();
    for height in (200..1000).rev() {
        let now = drawn(height as f32);
        let left = optional.iter().filter(|id| now.contains(id)).count();
        assert!(left <= kept, "{height}: a shorter window shows no more");
        kept = left;
        let expected: Vec<Id> = all
            .iter()
            .copied()
            .filter(|id| !optional[kept..].contains(id))
            .collect();
        assert_eq!(now, expected, "{height}");
    }
    assert_eq!(kept, 0, "the shortest window has none of them");
}

#[test]
fn on_a_short_window_zoom_out_gives_way_to_the_bottom_group() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 520.0));
    let mut input = state();
    input.zoom.has_market = true;
    input.zoom.can_zoom_out = true;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let zoom_out = 10.0 + 40.0 * 9.0 + BUTTON / 2.0;
    let actions = click(&ctx, &mut time, size, pos2(22.0, zoom_out), &input);
    assert!(!actions.contains(&ToolSidebarAction::ZoomOut));
    // Zoom in itself still fits there.
    let zoom = zoom_out - 40.0;
    let actions = click(&ctx, &mut time, size, pos2(22.0, zoom), &input);
    assert_eq!(actions, vec![ToolSidebarAction::ArmZoomIn]);
}

#[test]
fn zoom_in_is_inert_without_a_market_chart() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let mut input = state();
    input.zoom.has_market = false;
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let zoom = 10.0 + 40.0 * 8.0 + BUTTON / 2.0;
    assert!(click(&ctx, &mut time, size, pos2(22.0, zoom), &input).is_empty());
}

#[test]
fn the_lines_tile_shows_its_last_tool_and_a_click_arms_it() {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 900.0));
    let mut input = state();
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), &input);
    }
    let actions = click(&ctx, &mut time, size, pos2(14.0, 60.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::TrendLine)]);
    input.prefs.remember_tool(Tool::SchiffPitchfork);
    let actions = click(&ctx, &mut time, size, pos2(14.0, 60.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::SchiffPitchfork)]);
    // The Fibonacci tile is the next one down, and arming its tool lights neither of the others.
    let actions = click(&ctx, &mut time, size, pos2(14.0, 100.0), &input);
    assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::FibRetracement)]);
    assert!(ToolMenu::Fib.contains(Tool::FibRetracement));
    assert!(
        !ToolMenu::Lines.contains(Tool::FibRetracement)
            && !ToolMenu::Shapes.contains(Tool::FibRetracement)
    );
    assert!(
        ToolMenu::Lines.contains(Tool::Pitchfork) && !ToolMenu::Shapes.contains(Tool::Pitchfork)
    );
    assert!(ToolMenu::Shapes.contains(Tool::Arc) && !ToolMenu::Lines.contains(Tool::Arc));
}

/// Opens the grouped menu, clicks `at` (relative to the menu's top-left) and returns what
/// that asked for and whether the menu is still open.
fn click_in_the_grouped_menu(
    input: &ToolSidebarInput,
    at: impl Fn(Rect) -> Pos2,
) -> (Vec<ToolSidebarAction>, bool) {
    let ctx = egui::Context::default();
    let (mut time, size) = (0.0, vec2(900.0, 1100.0));
    for _ in 0..3 {
        frame(&ctx, &mut time, size, Vec::new(), input);
    }
    click(&ctx, &mut time, size, GROUP_ARROW, input);
    let mut menu = None;
    for _ in 0..3 {
        menu = frame(&ctx, &mut time, size, Vec::new(), input).1;
    }
    let menu = menu.expect("open");
    let actions = click(&ctx, &mut time, size, at(menu), input);
    let open = frame(&ctx, &mut time, size, Vec::new(), input).1.is_some();
    (actions, open)
}

#[test]
fn a_star_marks_a_favorite_without_picking_the_tool_or_closing_the_menu() {
    for starred in [Vec::new(), vec![Tool::Brush, Tool::Highlighter]] {
        let input = ToolSidebarInput {
            favorites: favs(&starred),
            ..state()
        };
        // The centres of the first two rows, Brush and Highlighter, at the star's column.
        for (row, tool) in [(38.0, Tool::Brush), (68.0, Tool::Highlighter)] {
            let (actions, open) = click_in_the_grouped_menu(&input, |menu| {
                pos2(menu.right() - 21.0, menu.top() + row)
            });
            assert_eq!(
                actions,
                [ToolSidebarAction::ToggleFavorite(Favorite::Tool(tool))]
            );
            assert!(open, "the menu closed on the star of {tool:?}");
        }
    }
}

/// The stars of Brush and Highlighter as a screen reader gets them with the Shapes menu open.
fn star_states(
    starred: Vec<Tool>,
) -> (
    Option<egui::accesskit::Toggled>,
    Option<egui::accesskit::Toggled>,
) {
    use crate::ui::accessibility::AccessNodes;
    let ctx = egui::Context::default();
    let mut nodes = AccessNodes::start(&ctx);
    let input = ToolSidebarInput {
        favorites: favs(&starred),
        ..state()
    };
    let (mut time, size) = (0.0, vec2(900.0, 1100.0));
    let mut step = |events: Vec<egui::Event>| {
        time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(raw, |ui| {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
                |ui| {
                    show(ui, &input);
                },
            );
        });
        nodes.absorb(output);
    };
    let button = |pressed| egui::Event::PointerButton {
        pos: GROUP_ARROW,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for _ in 0..3 {
        step(Vec::new());
    }
    step(vec![egui::Event::PointerMoved(GROUP_ARROW)]);
    step(vec![button(true)]);
    step(vec![button(false)]);
    for _ in 0..4 {
        step(Vec::new());
    }
    let toggled = |label: &str| nodes.find(label).expect(label).toggled();
    (toggled("Favorite Brush"), toggled("Favorite Highlighter"))
}

#[test]
fn a_star_tells_a_screen_reader_whether_the_tool_is_a_favorite() {
    use egui::accesskit::Toggled;
    assert_eq!(
        star_states(vec![Tool::Brush]),
        (Some(Toggled::True), Some(Toggled::False))
    );
    assert_eq!(
        star_states(vec![Tool::Highlighter]),
        (Some(Toggled::False), Some(Toggled::True))
    );
}

#[test]
fn a_click_on_the_name_still_arms_the_tool() {
    let (actions, open) =
        click_in_the_grouped_menu(&state(), |menu| pos2(menu.left() + 60.0, menu.top() + 40.0));
    assert!(
        matches!(actions[..], [ToolSidebarAction::Arm(_)]),
        "{actions:?}"
    );
    assert!(!open);
}

/// One frame of the strip with the favorites bar over the charts beside it.
fn frame_with_the_bar(
    ctx: &egui::Context,
    time: &mut f64,
    events: Vec<egui::Event>,
    starred: &[Tool],
    prefs: crate::model::drawings::favorites::BarPrefs,
) -> Vec<ToolSidebarAction> {
    use crate::ui::workspace::favorites_bar::{self, FavoritesBarInput};
    let size = vec2(900.0, 700.0);
    *time += 0.1;
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let input = ToolSidebarInput {
        favorites: favs(starred),
        ..state()
    };
    let items = favs(starred);
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(raw, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
            |ui| actions = show(ui, &input),
        );
        favorites_bar::show(
            ui.ctx(),
            &FavoritesBarInput {
                id: Id::unique("test-favorites-bar"),
                items: &items,
                active_tool: Tool::Cursor,
                cursor: CursorMode::Cross,
                zoom_armed: false,
                prefs,
                area: Rect::from_min_size(pos2(WIDTH, 0.0), vec2(size.x - WIDTH, size.y)),
                window: Rect::from_min_size(Pos2::ZERO, size),
            },
        );
    });
    output.textures_delta.clear();
    actions
}

#[test]
fn a_favorites_bar_that_appears_does_not_cover_the_open_menu() {
    use crate::model::drawings::favorites::{BarPrefs, placement_from};
    use crate::ui::workspace::favorites_bar::bar_size;
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut prefs = BarPrefs::default();
    let mut starred: Vec<Tool> = Vec::new();
    let mut run = |ctx: &egui::Context, events, starred: &[Tool], prefs| {
        frame_with_the_bar(ctx, &mut time, events, starred, prefs)
    };
    let click = |run: &mut dyn FnMut(Vec<egui::Event>) -> Vec<ToolSidebarAction>, at: Pos2| {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(vec![egui::Event::PointerMoved(at)]);
        run(vec![button(true)]);
        run(vec![button(false)])
    };
    for _ in 0..3 {
        run(&ctx, Vec::new(), &starred, prefs);
    }
    click(
        &mut |events| run(&ctx, events, &starred, prefs),
        LINES_ARROW,
    );
    for _ in 0..3 {
        run(&ctx, Vec::new(), &starred, prefs);
    }
    let menu = ctx
        .memory(|memory| {
            memory
                .layer_ids()
                .filter(|layer| layer.order == egui::Order::Foreground)
                .find_map(|layer| memory.area_rect(layer.id))
        })
        .expect("the Lines menu is open");
    // The first row's star: Trend line.
    let star = pos2(menu.right() - 21.0, menu.top() + 38.0);

    let actions = click(&mut |events| run(&ctx, events, &starred, prefs), star);
    assert_eq!(
        actions,
        [ToolSidebarAction::ToggleFavorite(Favorite::Tool(
            Tool::TrendLine
        ))]
    );
    starred.push(Tool::TrendLine);
    // The bar is saved right over that star, as in a narrow chart area.
    let size = bar_size(1);
    let at = star - vec2(40.0, 19.0);
    prefs.placement = Some(placement_from(
        [at.x, at.y],
        [WIDTH, 0.0],
        [900.0 - WIDTH, 700.0],
        [size.x, size.y],
    ));
    for _ in 0..3 {
        run(&ctx, Vec::new(), &starred, prefs);
    }
    let top = ctx.layer_id_at(star).expect("something is under the star");
    assert_ne!(
        top.id,
        Id::unique("test-favorites-bar"),
        "the bar is above the open menu"
    );
    let actions = click(&mut |events| run(&ctx, events, &starred, prefs), star);
    assert_eq!(
        actions,
        [ToolSidebarAction::ToggleFavorite(Favorite::Tool(
            Tool::TrendLine
        ))]
    );
}

/// The strip around Zoom in: resting, hovered, armed, and with Zoom out offered, in both
/// themes. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_zoom_in() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::theme::{self, AppTheme};
    if gallery_dir().is_none() {
        return;
    }
    let hover = pos2(22.0, 10.0 + 40.0 * 8.0 + BUTTON / 2.0);
    for (theme_name, appearance) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (name, armed, zoom_out, pointer) in [
            ("rest", false, false, None),
            ("hover", false, false, Some(hover)),
            ("armed", true, false, None),
            ("zoom-out", false, true, Some(hover + vec2(0.0, 40.0))),
        ] {
            let mut screen = Screen::new(vec2(300.0, 640.0));
            theme::apply(&screen.ctx, appearance);
            let mut input = state();
            input.zoom.has_market = true;
            input.hand.zoom_armed = armed;
            input.zoom.can_zoom_out = zoom_out;
            let mut last = None;
            for _ in 0..5 {
                theme::sync(&screen.ctx);
                let events = pointer
                    .map(|at| vec![egui::Event::PointerMoved(at)])
                    .unwrap_or_default();
                last = Some(screen.run(events, |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 640.0))),
                        |ui| {
                            show(ui, &input);
                        },
                    );
                }));
            }
            screen.save(
                &format!("zoom-in-{name}-{theme_name}"),
                last.expect("a frame"),
            );
        }
    }
}

/// Both menus as a picture. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_menus() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    for (name, corner) in [
        ("menu-lines", LINES_ARROW),
        ("menu-fib", FIB_ARROW),
        ("menu-patterns", PATTERNS_ARROW),
        ("menu-forecast", FORECAST_ARROW),
        ("menu-shapes", GROUP_ARROW),
    ] {
        let mut screen = Screen::new(vec2(420.0, 700.0));
        let input = ToolSidebarInput {
            favorites: favs(&[
                Tool::Brush,
                Tool::Highlighter,
                Tool::TrendLine,
                Tool::FibRetracement,
                Tool::XabcdPattern,
                Tool::LongPosition,
            ]),
            ..holding(Tool::Brush, false, CursorMode::Cross)
        };
        let run = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 700.0))),
                    |ui| {
                        show(ui, &input);
                    },
                );
            })
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: corner,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..3 {
            run(&mut screen, Vec::new());
        }
        run(&mut screen, vec![egui::Event::PointerMoved(corner)]);
        run(&mut screen, vec![button(true)]);
        run(&mut screen, vec![button(false)]);
        let mut last = None;
        for _ in 0..4 {
            last = Some(run(&mut screen, Vec::new()));
        }
        screen.save(name, last.expect("a frame"));
    }
}
