# Tabs, windows, and state guidance

## Ownership

- Each tab owns one `ChartWorkspace`, never app-global. The app's `TabState` owns `TabSlot`s holding
  a workspace, portfolio tab, or Pine Studio; window callbacks reach them through `SharedTabs`.
- Live feeds/refreshes follow the workspace window's visibility/occlusion
  (`ChartWorkspace::update_market_data`); hidden tabs suspend. What a hidden tab did ask for, when
  it was opened again with the app or since an agent or a linked tab changed its market or timeframe,
  still arrives: the app's loop takes the answers for every tab (`ChartWorkspace::take_answers`) and
  asks again after a failure that passes, until the candles are here. A replay on the tab moves onto
  the new bars the same way; it does not play until the tab is shown.
  The markets compared on its charts and its Pine scripts wait until it is shown. Fetching never belongs in `ui` alone.
  Stores and portfolio/paper/alert/webhook/Pine hosts are shared `Arc<Mutex>`; presentation state is
  per tab/window. The watchlist sidebar's selected list ID is saved in `PersistedWorkspace` alongside
  visibility and detail-card state. It survives list renames and restarts, including with the sidebar
  hidden. A tab whose list is missing shows Favorites, else the first list, and keeps the saved ID, so
  the list is shown again if it returns. The selection is local to the tab and does not change a
  saved layout.
- Layout dirty state (`ChartWorkspace::is_dirty`) is a comparison with what was saved, not a flag
  or an edit counter: a `LayoutSnapshot` fingerprint (timeframe, chart configs with their indicators and
  Pine scripts, columns, the sizes someone dragged, linking) and each chart's own drawings; not zoom,
  pane heights and folding, replay or market data. Sizes are empty for an even grid, so drawing a tab
  never changes the fingerprint; with one layout open in two tabs the later save wins, sizes included.
  Shared drawings are stored as they are made and count only on a tab with no saved layout, which
  alone holds its layout-shared ones. It decides "(unsaved)", the "save changes?" question and what
  Autosave writes. `store::chart::saved_view` owns the library, the workspace the active layout. Named
  layouts autosave after two seconds and flush before switch/quit; Unnamed never autosaves.
- A tab saves its layout id (`PersistedWorkspace::active_view`); the name is looked up on restore,
  a deleted layout restores as Unnamed. While a tab holds unsaved edits its row also keeps what
  they started from (`PersistedWorkspace::unsaved`), so a restart keeps them unsaved (a base
  stored before indicators and scripts were compared takes them from the layout's row); the open
  layout's stored drawings are then merged in three ways. Never take the stored layout as that
  base: what it gained while the tab was closed would count as deleted here.
- The same layout can be open in several tabs. A visible tab merges the stored drawings in after
  any database write (`follow_stored_layout`) and every save merges first
  (`merge_stored_layout`), so no tab writes over drawings it never saw. New drawings that took the
  same id are both kept. Charts added or removed are still the last save's.
- Shared drawings are not part of a layout's JSON: each is a row every workspace follows
  (`follow_shared_drawings`: each frame, on a market change, and before saving the layout). See
  [Drawing tools](../drawing-tools.md#shared-drawings).
- `ChartWorkspace::title()` (focused-chart title, else layout name, else “New tab”) names the OS
  window, accessibility label and Move Tab to Window rows. The strip paints a chart tab from
  `ChartWorkspace::tab_chart()` via `model::tab::title`: logo, symbol, `▲`/`▼`, price and change,
  `/ <layout name>`. Market: the **focused chart's** (first chart if none; a portfolio card gives
  none). Layout: `LayoutSession::active_view_name`, following the layout, not the symbol; unnamed
  has no `/` segment. Session persistence: debounced ten seconds, plus on save/quit.
- Tab prices come from the shared `WatchlistQuoteBook` (provider's reference: rolling 24h or
  previous close), never chart candles; a missing price or reference is omitted, not zero.
  `TabState::tick_quotes` requests them, only when the set changed, with one non-lapsing
  demand owner (`TAB_QUOTE_OWNER`, `1 << 60`) for every open chart tab in every window; demand
  merges by market, so markets a sidebar or alert follows cost nothing. Prediction markets and
  CoinMarketCap are skipped (`tab_title::wants_quote`). The coordinator repaints only the root
  viewport, so that tick repaints every tab window when `quote_book.revision()` moves.
- Tab width: uniform per strip (reorder math relies on it), at most `MAX_TAB_WIDTH` (300). Detail
  is chosen from width alone (`tab_title::Detail`), never live text, so ticks move nothing.
  `/ layout name` (from `Detail::LAYOUT_WIDTH`, 260) is cut at the tab's end with a fade into its
  fill, no ellipsis; the price block keeps its widest width (egui temp memory). At `MIN_TAB_WIDTH`
  a tab is its logo.
- At minimum width, overflow scrolls the strip (`tab_bar::max_scroll`), including wheel and
  edge drag. Ease the active tab into view when it or the count changes and keep `+` pinned.
  Publish the temporary offset with `TabBarOutput::scroll` / `publish_geometry`. Reorder/drop
  uses `pointer.x - strip.left() + scroll`; paint the dragged tab at `left - scroll`.

- Custom title (`PersistedWorkspace::custom_title`, context menu Rename Tab…) replaces symbol and
  price; symbol/layout changes never touch it. App-wide style (symbol+price+layout, symbol only,
  layout name only): `tab.title_style` (`host::tab::title`, Settings ▸ Appearance ▸ Tabs). Both
  device-local: the `tab` table and that key never sync.
- Hairline (`theme::separator()`, `paint_separators`) only between two neighbours at rest: not the
  showing, dragged or hovered tab, not across an incoming-tab gap. It follows animated tab rects.
- **No underline by default**, showing or not (no blue selection line; the showing tab joins the
  content). A Tab Linking colour (`PersistedWorkspace::link`, device-local; see
  [Tab Linking](../tab-linking.md)) underlines the tab in that colour, showing or not: data, not a
  control or the accent. The right-click menu ends, after a separator, with Link Tabs (swatches,
  plus the group's four switches once a colour is chosen; `TabBarEvent::SetLink` /
  `SetLinkToggles`); re-picking the chosen colour unlinks. No toolbar button.

## Windows and tabs

- Every tab kind's top bar is the shared `ui::kit::bar` (44 pt, `theme::chrome()`); see [Workspace toolbar](../workspace-toolbar.md). macOS's View menu (between Edit and Window) opens the Pine Studio and Portfolio tabs.
- Tabs are app-owned on every OS; native automatic tabbing off. Each deferred viewport renders one
  `TabWindow` with `ui::window::tab_bar` as title bar. The coordinator window stays hidden: the
  root is built hidden and the `degenview-eframe` crate (eframe plus window fixes, see its README)
  never presents a viewport the app hid, on any platform. On Wayland it never maps, so its passes
  (which create and remove every other window) never wait on a frame callback the compositor may
  withhold while it is minimized or on another desktop. On Windows a hidden root that presented every
  heartbeat queued behind the mouse-driven frames of the visible windows and made the cursor feel stuck.
  The same crate creates every other window hidden and shows it after its first painted frame, so
  none flashes white; the app sends no `Visible` command for it, and one it does send decides alone.
- macOS: transparent full-size content, traffic-light `leading_inset` (zero fullscreen).
  Windows/Linux: undecorated, `trailing_inset` for controls; the app draws the resize borders on
  both (`handle_resize_edges`, called last in the frame). A press on a border is taken out
  of the raw input by an egui plugin: egui routes a press by the pointer's last place in the frame
  and the previous frame's widgets, so no widget over the content can own it. winit leaves
  an undecorated Windows window no native border but one row at the top.
  `TabBarOutput::strip` excludes both. Empty strip drags; double-click maximizes. Strip height
  `tab_bar::HEIGHT` (40); recenter macOS traffic lights in it each frame. Settings/Alerts keep
  native title bars.
- Linux tab windows round their own corners (`ui::window::corners`; macOS uses AppKit's; Windows 11 uses
  DWM's corner preference, set once per window by `native_bridge::round_window_corners` on every window of the
  main thread (winit keeps `WS_CAPTION` on a tab window, so the style cannot tell them apart; the
  attribute is write-only); Windows 10 stays square). egui only blends, so windows are transparent
  (`window_chrome::rounded_corners` on the root viewport, setting the shared surface's alpha mode,
  and each tab window; `App::clear_color` clear) and `show_window` finishes with a paint callback
  erasing outside a corner arc (`dst * (1 - a)`, antialiased). Decided at startup: Wayland, or X11
  with a compositor owning `_NET_WM_CM_S<n>`; else square, not black corners. Maximized/fullscreen
  square. Not handled: tiling compositors (winit 0.30 reports no tiled state), a compositor started
  after the app.
- macOS tab windows are set non-movable each frame next to the traffic lights, else AppKit drags
  from the title-bar band (top ~28 pt of the strip) before egui sees the press, blocking reorder
  and tear-off. Windows still move via `StartDrag` (empty strip) and `OuterPosition` (torn-off tab).
- Window callbacks look up content live via `TabWindowHost`/`TabRegistry`, under
  `ui.push_id(tab_id)`. Never capture content or key tab state by viewport.
- Select/reorder/move/detach mutate `TabWindows` immediately. New and Close are `TabRequest`s for
  `DegenViewApp::process_commands`. OS close becomes `CloseWindow`: it closes the window's tabs, except
  the last window on Windows/Linux (`LAST_WINDOW_QUITS`), which quits like Quit and keeps its tabs
  for the next launch. Closing the last *tab* still removes it, then quits.

## Dragging and restore

- `TabWindowHost::drive_drag` runs from every window. Reorder when the dragged center crosses a
  neighbor; past the tear-off zone, detach and follow the OS cursor. Over another strip: incoming
  gap, floating window hidden; release moves the tab.
- Hidden windows run no frames, so macOS/Windows drags use the global OS cursor/button and any window
  may drive them; never derive the cursor from the moving window. X11: same via `XQueryPointer`
  (`native_bridge::x11_pointer`, one cached connection, button 1 from the mask). Wayland has no
  cursor or window positions: a lone tab uses OS drag, no drop onto another window, merge via
  **Move Tab to Window**.
- macOS menus emit `NativeCommand`s. Windows/Linux: `ui::shortcut` for tab create/close; next/previous
  tab everywhere. No menu bar there, so Settings is Ctrl+, or the strip's settings button (left of
  the window buttons), both `TabRequest::OpenSettings`. macOS: Settings… in its menu, no button.
- A window left maximized is built maximized (`Placement::apply`), at its saved place, so its first frame is drawn at the size it is shown at and the OS puts it on the display it was left on; `degenview-eframe` holds it hidden until that frame is painted. A window left fullscreen is built as an ordinary window and switched into fullscreen after it has drawn (one made fullscreen from the start opens on the main display; `Opening`). Where the OS ignores a hidden window's maximized state (X11 window managers), the same switch maximizes it after the first draw. A window manager may also maximize a large new window by itself (GNOME does), so a maximized window opening fullscreen is still switched (`Opening::reached`).
- macOS full screen is View ▸ Enter Full Screen (⌃⌘F): AppKit's `toggleFullScreen:` with no target,
  so every window that can fill the screen gets it. Not an app shortcut there. Windows/Linux tab
  windows: F11 (`shortcut::TOGGLE_FULL_SCREEN`) or the strip's button beside Settings; a Pine
  Studio tab keeps F11 for Step Into. In full screen the title bar moves nothing and the maximize
  button leaves full screen. On Windows a window is never maximized and full screen at once
  (`full_screen_commands`): winit 0.30 sizes such a window to the work area and leaves it screen
  sized afterwards, so it is unmaximized going in and maximized again coming out. Each switch also
  sends `Decorations(false)`: the undecorated window's shadow otherwise stays in full screen and
  leaves a black line along the top. A lone tab of a full screen window cannot be dragged out of
  its strip, and a tab torn out of a screen-filling window opens at an ordinary size.
- GitHub/Buy Me a Coffee (`tab_bar::GITHUB_URL`/`COFFEE_URL`): gray icons at the strip's far right,
  left of the window buttons, every platform; also in macOS's Help menu. User guide
  (`tab_bar::DOCS_URL`): first Help item on macOS, Documentation row in Settings ▸ About everywhere.
- First window: the last one the user worked in, as it was left (`model::tab::saved_window`, setting
  `window.frame`, device-local): ordinary frame, display layout and mode (normal, maximized,
  fullscreen). `TabWindowHost::restore_frames` notes the focused window every root tick
  (minimized changes nothing; maximized/fullscreen keep the last ordinary frame to leave to);
  `unsaved_frame` offers it once it held still 1 s, and quit flushes it. The position is used only
  when `native_bridge::screen_layout` equals the one saved; otherwise size and mode are kept,
  clamped to the work area and centered. Without a layout (Windows/Linux) only size and mode return.
  Where the platform hides the position (Wayland) it is saved as `null` and only size and mode
  return (`publish_view` reports the window without it). A window left fullscreen is created
  ordinary at its saved place (fullscreen from creation opens on the main display on macOS,
  whatever the position), then switched into the mode after its first frame (`Opening`); so is a
  maximized one the window manager showed ordinary. Full screen entered from a maximized window is
  its own mode (`FullscreenOverMaximized`, stored as `fullscreen` with `over_maximized`, which an
  older version ignores): built maximized, then switched, so leaving it goes back to maximized.
  The mode is read from `publish_view`, which
  Wayland reports too. No frame is sent when the user leaves
  the mode: the OS keeps the one to go back to, and a snap or a drag stays. Each window keeps its own last ordinary frame; Quit samples the windows again
  (`note_views`). Restore keeps the size on unchanged displays and leaves the tab's minimum to
  the window's `min_inner_size`. Verified live on macOS, Fedora (Wayland) and
  Windows 11; GNOME auto-maximizes windows near a small screen's size. Only one window is
  remembered because grouping is not persisted. No saved frame, or an unusable
  one: below.
- Default first window: 80% width, 90% height of the main screen's usable area (`NSScreen.visibleFrame`,
  `native_bridge::main_work_area`), min 960x620, max 2000x1300, never bigger than the area,
  centered (`Placement::for_work_area`). Windows/Linux lack screen lookup: fixed
  `Placement::DEFAULT_SIZE`. Torn-off windows keep the source's size. Share and limits are taste,
  not measured.
- macOS `FrameMemory` (in memory only) saves frames per stable `native_bridge::screen_layout`, excluding
  OS-forced placement during a change (empty layout disables this elsewhere). On restoring a
  layout or detecting sleep via the 250 ms root tick, `TabWindowHost::restore_frames` sends
  `OuterPosition`/ `InnerSize` for differences over 1 pt, up to 6 s. Skip during drag and for
  minimized, maximized and fullscreen windows. Timing is inferred and multi-display sleep
  remains unverified.

- Window grouping is not persisted: restore puts all tabs in one window, sorted by old window and
  strip position. `PersistedTab` is untagged so old chart rows stay compatible; special tabs need
  `kind`. A row with a numeric `id` that this version cannot read (a kind a newer build added, e.g.
  after an rc → stable downgrade) decodes as `PersistedTab::Unknown`, is not restored, and is
  written back verbatim after the open tabs (`SessionState::kept`); new tab ids start above it.
  Without this, `replace_documents`' strict read failed every save forever.
- A failed session save shows one dismissible notice in the focused window (raw error as
  selectable detail); the 10 s save keeps retrying silently, and only a different error, or one
  after a successful save, shows again.
- New/first-launch tabs are empty (`ChartWorkspace::empty`); opening a market on an empty unnamed tab or via Watchlist ▸ Open in New Tab (`ChartWorkspace::new_for_watchlist`) loads it into the most recently opened saved layout (`open_in_last_layout`, clean baseline so Autosave never clobbers the saved symbol), or a bare chart when no layouts exist. The Layout menu’s **New layout** resets to a fresh Unnamed chart on the focused market. Cache empty-page database/Keychain reads per visit, not per frame.
- Snapshot choices (`snapshot.prefs` in the `setting` table: host, trading overlays, scale, the
  Screenshot Studio's look, approved hosts) are app-wide in `host::snapshot::SnapshotHost`, shared by all windows and Settings. An
  in-flight snapshot belongs to its workspace; closing the tab drops its result (a sent upload
  cannot be recalled). Token in the Keychain.
