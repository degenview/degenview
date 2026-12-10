# Phone layout

One page with three tabs under it, for a screen with no room for a window per tab: the phone build,
and a desktop window narrow enough to want the same. It is a second way to draw the same app, not a
second app.

## The choice

`model::ui_mode::UiMode` is `Auto`, `Desktop` or `Phone`, saved under the setting key `ui.mode`
(`UiMode::KEY`). `Auto` resolves to `Phone` on Android and `Desktop` everywhere else, so nothing
changes for anyone who never opens the row.

Settings ▸ Appearance ▸ Window layout writes it (`SettingsAction::SetUiMode`), and the page asks for
a restart. It must: the two layouts need opposite root viewports, and both are fixed in
`eframe::NativeOptions` before the event loop starts.

| Layout | Root viewport | Tab surfaces |
| --- | --- | --- |
| Desktop | 1×1, hidden, off-screen at `[-10_000, -10_000]` | one deferred native viewport per tab |
| Phone | visible, fullscreen | the root viewport only; tabs are pages |

`run_gui_inner` reads the setting from the store before it builds `NativeOptions`, so the choice
that applies is the one saved at the last start.

## What draws what

`app::mobile` holds the layout and nothing else; every page inside it is the desktop's own code.

| Page | Drawn by | Reused from |
| --- | --- | --- |
| Chart | `DegenViewApp::phone_chart` | `app::tabs::show_tab`, under `ui.push_id(tab_id)` |
| Watchlist | `DegenViewApp::phone_watchlist` | `ChartWorkspace::show_watchlist_page` |
| Settings | `DegenViewApp::phone_settings` | `ui::settings::window::show_page` |

- The chart page is the tab's content as a desktop window draws it, minus the strip. One tab shows:
  the focused one, else the first (`phone_window`). There is one surface, so there is nowhere to put
  a second.
- The watchlist page bypasses `egui::Panel::right("watchlist")` and its 270–286 pt minimum
  (`show_watchlist_page`), because a phone has no edge to dock a panel to.
- The settings page drops the window's 224 pt sidebar for the same reason. The sections the sidebar
  lists become one pull-down above the page (`show_page`), so every page stays reachable.
- `ui_phone` is a `TopBottomPanel::bottom` holding the three tabs and a `CentralPanel` holding the
  page, both with `Margin::ZERO`; `TAB_BAR_HEIGHT` (52) plus `SAFE_AREA_BOTTOM` (24) keeps the bar
  clear of the gesture bar.

`DegenViewApp::logic` branches on `is_phone()`: the phone runs `sync_phone_viewports` (which syncs
nothing, since the root is the only viewport) instead of `sync_viewports`, `sync_settings_viewport`
and `sync_alerts_viewport`. `DegenViewApp::ui` returns after `ui_phone`, so no desktop viewport is
ever asked for.

## What the desktop keeps

`WindowEnv` is built in one place for both layouts (`DegenViewApp::window_env`), so a page cannot
drift from what a window would have given it.

`window::SettingsHandles`, `window::SettingsActionEnv` and `window::apply_settings_host_actions` are
shared by the Settings window and the phone's page: the page only reports actions, and the same
function carries them out in both layouts.

## Android

- `lib.rs` exports `android_main` under `cfg(target_os = "android")`, which hands the `AndroidApp`
  to `paths::set_android_app` and then calls `run_gui_inner`.
- `paths::data_dir` and `paths::cache_dir` read `AndroidApp::internal_data_path()` through that
  thread-local; `CACHE_DIR_ENV` still wins.
- `android/` holds the Gradle project: `GameActivity` from `androidx.games`, one `libdegenview.so`
  per ABI, `minSdk 26`, `targetSdk 35`.
- The libraries are built by `cargo ndk` and copied into `jniLibs`;
  `.github/workflows/android.yml` does that and assembles the APK.
- winit's Android backend ignores every window attribute but the surface, so a phone build cannot
  ask for a second window even if it wanted one.

## Limits

- The layout is inherited, not redesigned: at 412 dp the chart grid is one column because
  `GRID_MIN_COLUMN_WIDTH` is 280, the tool sidebar is 44 pt, and body text is 13 pt. Usable, not
  comfortable.
- The switch needs a restart; nothing is swapped at run time.
- The phone layout does not draw the tab strip, so it cannot reorder, tear off or add tabs. The tab
  it shows is whichever one the desktop layout left focused.
