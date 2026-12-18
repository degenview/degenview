# Phone layout

The app's own structure on a screen with no room for a window per tab: the same tab strip and the
same tab content a desktop window draws, in the one surface a phone has. It is a second way to lay out
the app, not a second app.

## The choice

`model::ui_mode::UiMode` is `Auto`, `Desktop` or `Phone`, saved under the setting key `ui.mode`
(`UiMode::KEY`). `Auto` follows the device: `Phone` on Android, `Desktop` elsewhere, so nothing changes
for anyone who never opens the row. On Android the choice is forced to `Phone` regardless of what is
saved — a phone has a single surface, so the desktop layout's one-native-window-per-tab would stack
every window onto it.

Settings ▸ Appearance ▸ Window layout writes it (`SettingsAction::SetUiMode`) and asks for a restart.
It must: the two layouts need opposite root viewports, and both are fixed in `eframe::NativeOptions`
before the event loop starts.

| Layout | Root viewport | Tab surfaces |
| --- | --- | --- |
| Desktop | 1×1, hidden, off-screen at `[-10_000, -10_000]` | one deferred native viewport per tab |
| Phone | visible, the whole screen | the root viewport only; the strip and the focused tab are drawn in it |

`run_gui_inner` reads the setting from the store before it builds `NativeOptions`, so the choice that
applies is the one saved at the last start.

## What draws what

`app::mobile` holds the layout and nothing else; every piece inside it is the desktop's own code.

- `DegenViewApp::ui_phone` draws the official `tab_bar::panel` at the top (`phone_tab_strip`) and the
  focused tab's content below it (`show_tab`, under `ui.push_id(tab_id)`). The focused tab, else the
  first, is the one shown (`phone_window`). There is one surface, so there is nowhere to put a second.
- The strip is the very panel a desktop window opens, with the same `TabBar`, the same update mark and
  the same event handling (`window::apply_tab_bar_events`): custom titles, link/title styles and the
  update-mark click behave identically. A detach lands back in the strip.
- Settings is a sheet over the app: an `egui::Modal` with no close button, where a tap outside closes
  it. Its body drops the window's 224 pt sidebar for the narrow screen; the sections the sidebar
  lists become one pull-down above the page (`show_page`), so every page stays reachable.
- Nothing here is fullscreen: `safe_area` reads the system bars through JNI and hands egui
  `SafeAreaInsets`, so `ui_phone` keeps the strip below the status bar and the content above the
  gesture bar. All four sides matter — a landscape notch or a folded screen also cuts into left and
  right, and those insets are honoured too. The bands the bars cover are painted in the strip's own
  colour so they read as part of it.

`DegenViewApp::logic` branches on `is_phone()`: the phone runs `sync_phone_viewports` (which syncs
nothing, since the root is the only viewport) instead of `sync_viewports`, `sync_settings_viewport`
and `sync_alerts_viewport`. `DegenViewApp::ui` returns after `ui_phone`, so no desktop viewport is
ever asked for.

## What the desktop keeps

`WindowEnv` is built in one place for both layouts (`DegenViewApp::window_env`), so a page cannot
drift from what a window would have given it.

`window::SettingsHandles`, `window::SettingsActionEnv` and `window::apply_settings_host_actions` are
shared by the Settings window and the phone's sheet: the page only reports actions, and the same
function carries them out in both layouts.

## Android

- `lib.rs` exports `android_main` under `cfg(target_os = "android")`, which hands the `AndroidApp`
  to `paths::set_android_app` and then calls `run_gui_inner`.
- `paths::data_dir` and `paths::cache_dir` read `AndroidApp::internal_data_path()` through that
  thread-local; `CACHE_DIR_ENV` still wins.
- `android/` holds the Gradle project: `GameActivity` from `androidx.games`, one `libdegenview.so`
  per ABI, `minSdk 26`, `targetSdk 35`. `MainActivity` measures the system insets and bridges the
  system clipboard to the library through JNI.
- The libraries are built by `cargo ndk` and copied into `jniLibs`;
  `.github/workflows/android.yml` does that and assembles the APK.
- winit's Android backend ignores every window attribute but the surface, so a phone build cannot
  ask for a second window even if it wanted one.

## Limits

- The layout is inherited, not redesigned: at 412 dp the chart grid is one column because
  `GRID_MIN_COLUMN_WIDTH` is 280, the tool sidebar is 44 pt, and body text is 13 pt. Usable, not
  comfortable.
- The switch needs a restart; nothing is swapped at run time, and on Android only the phone layout
  can be drawn.
- The strip is drawn inside the page, so tearing a tab off cannot open a second window: a phone has
  one surface. Dragging a tab out of the strip lands it back in the strip.

## Building and publishing an APK

`.github/workflows/android.yml` checks the library for `aarch64-linux-android` and assembles a signed
APK; `android-release.yml` runs it on every push to `main` and publishes the result.

### One signing key, or updates cannot install

Android replaces an installed app only when the new APK is signed with the **same key** as the old
one. A fresh key per build would mean uninstalling before every update — which loses the app's data,
the store and every script in it. So the key is fixed, held in repository secrets, and read by the
build:

| Secret | What it is |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | The keystore, base64-encoded (`base64 -w0 degenview-release.keystore`) |
| `ANDROID_KEYSTORE_PASSWORD` | Its password |
| `ANDROID_KEY_ALIAS` | The key's alias, `degenview` |
| `ANDROID_KEY_PASSWORD` | The key's password (the keystore's, in a PKCS#12 file) |

Without `ANDROID_KEYSTORE_BASE64` the build still works: it signs with a throwaway key and says so in
the run's summary, in `signing.txt` beside the APK, and in the release notes. Such a build installs
but cannot upgrade one signed with another key.

To make a key with the same shape, where a JDK is available:

```sh
keytool -genkeypair -v -keystore degenview-release.keystore -alias degenview \
  -keyalg RSA -keysize 4096 -validity 10000 -storetype PKCS12
base64 -w0 degenview-release.keystore     # macOS: base64 -i degenview-release.keystore
```

`keytool` prompts for the password twice; put the same value in both secrets. **Keep the file and the
password.** Without them no later build can upgrade an install made by this one.

### Which key signed a build

Every APK is published beside `signing.txt`:

```
apk=DegenView-android-arm64-v8a.apk
sha256=<the APK's own checksum>
signer=<SHA-256 of the signing certificate>
release_key=yes
```

`signer` is what `apk verify --print-certs` and Android's app info both show. Compare it with the
install already on the phone: the same value means an update installs over it.

### What a push publishes

`android-release.yml` tags the commit `v<app version>-android.<date>.<run number>` and publishes a
prerelease carrying the APK. The version's first part is `Cargo.toml`'s, so it moves with the app;
the date and run number make the tag sort above what it came from and never repeat.

A push that changed nothing a build reads — documentation, the changelog, this page — publishes
nothing. Neither does a push that only touched files outside `src/`, `crates/`, `assets/`, `android/`,
the two Cargo files, `build.rs` or `native/`.

The desktop's `release.yml` is untouched by all of this. It still cuts every desktop release from the
maintainer's signed tag and still asserts its exact set of eleven assets, none of which an APK from a
fork could satisfy; that is why the phone has a release of its own rather than a loosened copy.

