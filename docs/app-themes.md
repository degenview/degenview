# App themes

Every colour of the app's interface, its market colours and the default colours of its charts come
from one theme. Built-ins: Dark, Light, Midnight, Dracula, Nord, Solarized Dark, Solarized Light. A
person can duplicate any of them and change its colours. The Pine editor has its own themes
([Editor themes](editor-themes.md)); its "Automatic" follows whether the app theme is light or dark.

## Where it lives

| Layer | What |
| --- | --- |
| `model/app_theme/` | `AppColor` (one token each, grouped for the editor), `AppPalette`, `AppBuiltIn`, `CustomTheme` and its book, the slots, the theme file (`codec`). Pure. |
| `store/app_theme/` | Custom themes in the `app_theme` table; settings `appTheme` and `app.themeSlots`. |
| `host/app_theme/` | The one owner at run time: wears the theme, saves a moment after the last change, reloads after iCloud Sync. |
| `ui/theme/` | `wear` resolves two palettes into the colours `theme::` hands out and into egui's visuals. |
| `ui/settings/app_themes/` | The tiles on Settings ▸ Appearance and the colour editor. `ui/settings/theme_parts.rs` is what it shares with the Pine Studio page. |

## Rules

- **A colour is read through `theme::`** (`theme::background()`, `theme::color(AppColor::…)`,
  `theme::up()`), never a literal. A literal does not follow a theme.
- **Fill and ink change together.** Theme text goes on a theme fill. Ink on a fill a theme (app,
  chart or editor) can change is taken from that fill (`price_text::on_color`, `theme::text_on`, and
  `theme::inks_on` for text on a chart's own background). A fixed
  dark fill under theme text, or fixed white on a theme fill, is unreadable in the other appearance.
- **A new token** goes into `AppColor`, its group and label, every built-in (`builtin.rs`, and
  `seeds.rs` for those derived from a few colours) and every catalog. Its key is stored in theme
  files and in iCloud: never rename one.
- **A custom theme is a built-in plus overrides**, one level deep. The base says whether it is light
  or dark. Overrides and fields a newer version wrote are kept.
- **Readable text.** A primary, secondary or tertiary text colour with a contrast below 1.5 on the
  background or a dialog is worn as one that can be read (mid grey when one of the two surfaces is
  light and the other dark), and the editor says so: a theme can never make Settings unusable.
- **Two slots.** `app.themeSlots` names the theme of a light and of a dark appearance; `appTheme`
  (System, Light, Dark) says which shows. Picking a theme fills its slot and switches to that
  appearance. Older versions know only `appTheme` and still follow it. A slot naming a theme that is
  not here wears the built-in Light or Dark, without rewriting the choice.
- **Charts.** A chart's own colours and its template win. Without either, it takes the theme's chart
  and candle colours ([Chart canvas](chart-canvas.md)). *Scale lines* is see-through in every built-in:
  a theme that wants the lines gives the token an opacity.

## Theme files

`<name>.degenview-app-theme.json`:

```json
{
  "format": "degenview-app-theme",
  "version": 1,
  "name": "My Nord",
  "base": "builtin.nord",
  "colors": { "background": "#2E3440", "textPrimary": "#ECEFF4" }
}
```

An export has every colour, so the theme looks the same if a later version retunes its base. An
import keeps only what differs from the base, skips and reports values it cannot read, and never
replaces a theme. Files over 256 KB are refused.

## iCloud Sync

Custom themes follow the Templates switch; `appTheme` and `app.themeSlots` follow Preferences. With
Preferences on and Templates off, a slot can name a theme that never arrives, and the built-in shows.

What arrives is laid under this Mac's unsaved changes (`model::editor_theme::lay_over`, shared with the
editor's themes): an edit beats a delete, and a change to the theme open in the editor becomes what
*Reset Changes* goes back to.

## Limits

- Secondary windows' native title bars are only light or dark.
- Brand logos, picture headers, snapshot backgrounds and status colours do not follow a theme.

## Looking at it

```bash
DEGENVIEW_GALLERY_DIR=/tmp/themes cargo test --lib app_themes::tests::gallery -- --ignored
```
