# UI style

Use the Settings window (`src/ui/settings/window.rs`) as the reference for new UI.
Limit restyling to the requested screens.

## Rules

- **One bundled UI font.** Text is Inter Regular on every platform (`theme::bundled_ui_font`, first of the
  proportional family); never reintroduce a system font for text. One weight only: `strong()` brightens, it
  does not embolden. Inter SemiBold (`theme::semibold`) is for the chart axes' bold labels only. No tabular digits (egui has no OpenType features). Details: `assets/fonts/README.md`.
- **Flat surfaces.** Faint fill (`theme::card_fill`), 1px hairline (`theme::card_border`, a clearly
  visible lighter gray, not faint), radius `kit::CARD_RADIUS` (10). Build cards with `kit::card_frame`.
  No gradients, lit top edge or drop shadows; shadows only for things floating above the app (menus,
  popovers, dialogs).
- **The chart grid is the exception.** Its cards are square and fill the grid edge to edge, told
  apart by one hairline seam; no gaps, radius or margin (`ui::workspace::grid::card`). Only focus
  (gray) and replay outline a card. An edge between two cards shows a gray line only under the pointer
  (`ui::workspace::grid::splitter`).
- **A chart at rest shows the market.** What only acts on a card (star, grip, cross, the price scale's
  button) comes up while the pointer is on it, in the pill the zoom buttons have
  (`chart::buttons::reveal`, `paint_group`). What says something stays: the session button, a notice.
  Which way a bar went is said once, by the change in the header; its O H L C values are gray.
- **Colours come from the theme.** Read them through `theme::` (`theme::color(AppColor::…)` for a
  token without its own accessor), never a literal: people recolour the app
  ([App themes](../app-themes.md)).
- **Icons stand alone.** Bare, in `theme::text_secondary()` (`text_primary()` when the row is
  selected): no tile, disc, circle, rounded square or colour behind. Cards use `kit::paint_card_badge`
  (18px, no tile); sidebars 16px icons. Exception: a brand logo (broker, data source) keeps its own
  mark, with a hairline.
- **Picture headers** (`ui::kit::art`, `settings_art`, `alert_art`) may colour marks inside the picture;
  Settings pictures set `Art::flat` so no coloured disc sits behind them.
- **Colour means state or data.** Selected row `theme::selected_tint`, status `kit::status_badge`,
  a series or price its own colour. Chrome, icons, controls neutral. Never blue; see
  Buttons and Links below.
- **One app surface.** The page, the toolbars, side panels, sheets and the showing tab share one colour,
  `theme::background()` (`theme::chrome()` is its name for bars and sheets; Doji's window is the same
  surface when docked). Panels and bars are told apart by a hairline, never by a lighter or darker fill.
- **What floats is lifted.** Sheets, dialogs, pickers over a dimmed chart and the floating Doji window
  are `theme::floating()`, lighter than the surface in dark, so they stand out from the scrim and the
  chart behind them (the same surface would vanish into it). A scroll fade inside one fades to
  `floating()`, not `chrome()`. Menus and popovers (`kit::menu_fill()`) are the same colour in dark; light keeps its near-white.
- **Floating over a chart is below what is lifted.** A bar or in-place editor that belongs to the chart
  (drawing toolbar, text editor, point prompt, favorites bar) uses `kit::CHART_FLOAT_ORDER`, never
  `Order::Foreground`: that is the layer of menus, popovers, dialogs and sheets, where the latest shown
  wins, so the bar would cover a sheet that was already open. A dialog of your own (`egui::Window`) sets
  `Order::Foreground`.
- **The showing tab is part of the bar under it.** The strip is `theme::tab_strip()`, darker than the
  surface in dark and light, the showing tab `theme::chrome()` like the bar below, with curved feet. A
  hairline runs under the strip and round the showing tab, never between it and the bar
  (`paint_outline`; the panel has no separator of its own).
- **Idle tabs recede.** A tab that is neither showing nor under the pointer writes its title, layout name
  and price in `theme::tab_idle_text()`, lays the strip's colour half over its logo and shows its up and
  down colours at 90%; the showing tab and a hovered one are at full strength, and the change takes
  0.12 s. `tab_idle_text` is at least 4.5:1 against `tab_strip` in both themes (a test checks it), so
  dimming never costs legibility; keep it that way when you change either colour.
- **Native window controls.** Secondary windows (Settings, Alerts) keep the platform title bar and
  close / minimise / zoom. Only tab windows draw their own strip (`ui::window::chrome`). Never draw an
  in-window title bar, gear-and-title header or close button in a window that has one. On Windows,
  egui-winit turns a title bar dark only once the window exists, and on some systems the bar keeps
  the old colour until the next activation (white on light when Windows is light and the app dark).
  The `title_bars` plugin that `native_bridge::install` adds redraws it, in every window: a new
  window needs no call of its own.
- **Finished.** Design ships complete: every state (empty, loading, error, hover, disabled, long text) is designed, spacing and alignment are exact, and you have looked at it in a picture before pushing.
- **Busy states.** Use `kit::loading::LoadingIndicator` throughout. Square size below 20 gives
  three candles, 20 adds wicks, 28 adds `theme::UP`/ `DOWN`; smaller sizes use
  `text_secondary()`. Use `.color(c)` for a single colour and `.paint_at(ui, rect)` for a
  given rect. It repaints itself. Use 10–16 pt inline, `kit::loading::message` (40 pt) for
  an empty pane and 48 pt above progress-toast text.

- **Lists that scroll say so.** A scrolling list in a sheet keeps its bar in view (`kit::scroll::keep_bars_visible` around the `ScrollArea`) and fades the edge that has more past it (`kit::scroll::Beyond::of` from the area's offset, content and viewport, then `fade_edges`), so a cut list never looks finished. The update sheet is the reference.
- **Sheets with steps.** A sheet that walks through pages keeps one fixed size so it does not jump, scrolls its body under faded edges and shows where the person is with a strip of one capsule per step (green when done, gray when passed, a sliding plate for the current one). The Setup Assistant is the reference ([Setup assistant](../setup-assistant.md#page-anatomy)).
- **Folding rows.** A group that opens and closes is a `kit::disclosure::row` (bare chevron, title, date or detail, notes at the right; gray; hover plate and focus ring inset from the card's corners), with its body under it inside a `CollapsingState`. Return and Space toggle it; give the state a stable id and key it by what it is about, not by its label. The update sheet is the reference.
- **A switch with options.** A setting that is a switch and has choices of its own is a `kit::folding_toggle_card`: bare icon, title, a line of detail (what is chosen, once it is on), the switch and a chevron, with the options under a hairline while it is on and open. A click on the header opens it, turning it on first if it is off. A button that sits on a line with a segmented control is `kit::sheet_button_beside_segments`, the control's height. The price alert editor's "Sound alert" is the reference.
- **Localization.** Use `tr!` for text and stable `egui::Id`s independent of labels. Allow
  wrapping or icon fallback and check `DEGENVIEW_LOCALE=en-XA`. See [Localization](../localization.md).

- **One scale of text.** Page title `kit::size::TITLE2 + 3`, section heading `HEADLINE` bold, body
  `BODY`, hints `CAPTION` in `text_secondary`. Sizes only from `kit::size`.

## Panels, menus, buttons, links and dialogs

- **One top bar per tab.** Every tab kind (chart, Portfolio, Pine Studio) opens with `ui::kit::bar`: 44 pt (`kit::bar::HEIGHT`) on `theme::chrome()`, flat buttons, hairline separators, labels falling back to icons. Build a new tab's controls as items of that bar ([Workspace toolbar](../workspace-toolbar.md)); never a second header style.
- **Docked panels.** Only egui's separator (`theme::border()`). Never `Frame::stroke` or painted edge lines. `show_separator_line(false)` only when deliberately replacing the separator.
- **Outlined controls.** Segmented controls, tab bars and pull-down pickers share one look from
  `kit::outline`: a dark well with a hairline border (`RADIUS` 8), the chosen segment on a flat lighter
  plate in bold type, a thin divider between unselected neighbours, `HEIGHT` 24 in a form row (level with fields and
  buttons), `TALL_HEIGHT` 28 in a header row. Never paint your own
  track or plate; a header control that sits beside them (an account chip, a venue pill) uses
  `outline::paint_track` and `outline::TALL_HEIGHT`/`RADIUS`, so a row of them shares one edge.
- **Menus.** `kit::menu_row`, `menu_item`, `menu_heading`, `menu_separator`, `menu_submenu` inside `kit::menu_popup` or `kit::context_popup`, after `kit::menu_scope`. Never bare egui buttons, radios, checkboxes or menu buttons. `ui.close()` for actions that dismiss; toggles keep it open. A popup that holds controls (a field, a picker) closes only on a click outside it: egui's own default closes it on any click, so never use `egui::Popup::menu` bare for one. A popup that may sit in a dialog or holds a field is shown with `kit::show_popup`: Esc then closes it alone, and closing it from its trigger keeps what was typed.
- **Menu sizing.** Fit to the longest row, never wider: `kit::fitted_menu` / `fitted_menu_rows` for button menus, `fitted_context_menu` for right-clicks, `menu_fit` / `menu_fit_rows` inside popups. Helpers measure dynamic menus only while open. Test fixed-width menus against `kit::menu_width_for_rows` (see `menu_widths_fit_their_rows` in `watchlist/sidebar/tests.rs`). Never guess widths with `set_min_width` or `set_width`. Check visually that the longest label ends one row inset from the edge.
- **Buttons are neutral, never blue.** No blue accent in fills, borders, labels or outlines. Use `kit::sheet_button` (`prominent`), `kit::push_button`, footer Primary, or `theme::card_fill` / `card_border` with `text_primary`. Large sheet actions: `kit::large_prominent_button`; destructive: `kit::destructive_sheet_button`. Accent colours are for data and state, not controls. Compare new buttons with neighbouring sheets; existing accent buttons are not all audited.
- **Buttons inside a row.** Their ids come from `kit::child_button_id(row_id, button)`, never `row_id.with(index_or_enum)`: that is the id egui gives the row's tooltip, and a debug build panics when it opens.
- **Links are gray.** Underlined `theme::text_secondary()` for hyperlinks and link-like text, never blue. Add no decorative accent use; do not change selection/focus colours unless asked.
- **Dialogs.** `kit::confirm`, `kit::alert` or `kit::notice` through `ui::kit::dialog::show`; never custom modal frames or stacked full-width buttons. Layout: tinted title badge, message, close button, bottom-right Cancel/action. `Dialog::destructive` for destructive actions (red, Cancel focused), `cautious` when Enter must not approve, `body` for extra content, `leading` for a third left-side button. Tint only the badge, never blue. Large forms go in `ui::kit::sheet`. Verify in `gallery_of_the_dialogs`.
- **Esc under a sheet.** A press while a sheet or dialog is up is its own. Whatever lies under one
  (the charts, their drawings, a chart mode such as Select portion) reads Esc with
  `kit::focus::escape_uncovered`, never with `key_pressed`, so a new sheet needs nothing of its own
  for this. A cancel that only works while the button is held (a drag) may read the key itself.
- **Ids in a sheet are per window.** All windows draw with one egui context, which keys widget state (scroll positions among it) by id alone, so the same sheet open in two windows must not share ids. `kit::sheet::modal` and `kit::dialog::show` handle it; a bare `egui::Modal` takes `kit::sheet::window_id(ctx, id)`. A text field's cursor and undo history need nothing at the field, whatever its id: `kit::window_text` (installed once on the context) keeps each window's own.
- **Text fields are `kit::TextEdit`**, never `egui::TextEdit` or `ui.text_edit_singleline`: it repairs egui's glyph list, without which deleting a word panics on Arabic, Hindi, Tamil and other text ([Localization](../localization.md)). A test enforces it.

## Pages have no bar and no Save button

No footer bar, Save or Apply under a Settings page. Inputs save as entered; other actions sit in the
content they act on.

- `kit::Autosave` with `kit::field`'s response: `watch(&response, secret)`, then `due(ctx)`
  and save. Plain fields save when typing pauses (700 ms) or the field is left; secrets (key, token)
  only on leaving, so half a key is never stored. Choices (switch, segment, picked provider) save at
  once with `touch()`.
- A value that cannot be saved yet (half a key pair, invalid URL) is not saved; say why inline under
  the field with `status_message` (its model is `settings::card::StatusMessage`), never behind a
  button.
- Test, Remove and similar buttons go in the card of their target, under its fields; "Add ..." under
  the list it adds to. Results/failures: a `status_message` line beside or under them.
- A secondary view (the Pine theme editor) leaves via its own back button in the header; reset
  actions live in a menu beside the name, not a bar.

## Kit helpers

`ui/kit/` holds one file per widget family; every widget is re-exported from `kit`, so call
`kit::push_button`, not `kit::button::push_button`. Reach for these before drawing your own:

| Family (file) | Helpers |
| --- | --- |
| Text (`text`) | `text`, `galley` (one line, cut mid-word), `galley_words` (cut at a word), `galley_rows` (wrapped, up to n lines), `digits`, `paragraph`, `size::*`, `REGULAR`…`BOLD` |
| Palette (`palette`) | `Tone`, `primary`, `hairline`, `window`, `control`, `GREEN`/`ORANGE`/`RED`; byte alphas with `theme::with_alpha_byte`, opacities with `theme::with_alpha` |
| Favorite star (`star`) | `star_button` (a target of its own on a menu row or chip, made after it), `paint_star` |
| Figure rows (`figure_row`) | `figure_row` with a `FigureRow`: a name at the left, its value at the right end (order totals and fees, a field title and its hint). A name too long for what is left wraps and the value keeps its line; the value wraps (at its spaces) only if it would break a word of the name, and goes under the name rather than split a number. Never pair a label with a `right_to_left` value by hand: a longer language squeezes or overlaps it |
| Pills (`pill`) | `title_pill` (a notice beside a chart's name), `status_badge`, `paint_status_badge`, `paint_chip`, `paint_count`, `value_chip`, `tile_chip_starred` |
| Market logos (`ticker_icon`) | `ticker_icon`, `chart_icon`, `cached_logo` (the icon cache's logo in a circle, asking for it when missing), `round_image`, `monogram_with`, `source_badge` |
| Outlined look (`outline`) | the one look of segmented controls, tab bars and pickers: `paint_track`, `paint_plate`, `paint_divider`, `HEIGHT`, `RADIUS` |
| Tabs (`tab_bar`) | `tab_bar`, `tab_bar_slim`, `tab_bar_regular`, `tab_bar_fitting` (shrinks to the width on offer), `tab_bar_tight` (five short choices in one row: shrinks into its well instead of overflowing) |
| Menus (`menu/`) | see Menus above, plus `menu_picker` (outlined pull-down) |
| Buttons (`button`) | `push_button`, `sheet_button`, `footer_button`, `large_button`, `large_prominent_button`, `neutral_button` (32 pt: a near-white / near-black plate for a window's main action, or a quiet fill; `busy`), `tinted_button`, `cta_button`, `destructive_sheet_button`, `destructive_button` (red text), `open_button` (opens a URL), `hover_button` |
| Text fields (`text_edit`) | `TextEdit`: every text field. Right-click opens Cut, Copy, Paste, Select All; a field with a context menu of its own says `own_context_menu`. That menu is not an egui popup, so ask `focus::any_menu_open`, not `Popup::is_any_open` |
| Fields (`field`) | `field` (labelled, with a reveal eye for secrets), `search_field`, `plain_field`, `input_frame`, `field_frame`, `FIELD_HEIGHT`; saving as typed: `Autosave` (`autosave`) |
| Form controls (`form`) | `switch`, `paint_switch`, `segmented`, `segments` (per-choice tooltip and disabled, focus ring), `stepper`, `color_well`; by path `ruler` (a dial of sliding ticks) |
| Cards (`card`) | `card_frame`, `CARD_RADIUS`, `paint_card_badge`, `paint_well`, `divider` (hairline across), `panel_divider` (a docked panel's separator line) |
| Steps (`steps`) | `steps` (a card of numbered steps, each a neutral disc joined to the next by a hairline, with an optional detail line, ending in a button that opens a page), `Step`, `Opens`: how to get a key or an account |
| Promises (`promise`) | `promises` (icon and a few words each, in a row or one under the other where the words need it) |
| Pages (`page`) | `empty_state`, `footer_bar`, `notice_card` |
| Dialogs (`confirm`) | `confirm`, `alert`, `notice` over `kit::dialog` |
| Modal focus (`focus`) | `start_on` (the opening focus of a dialog or sheet, repeated through egui's sizing pass), `paint_ring`; a sheet's focusable buttons: `sheet_button_focusable`, and `note_modal` with `default_enter` (Return presses a sheet's main button only while nothing has the focus, nobody was typing and no popup is open) |
| Times (`time_text`, by path) | `date_text`, `clock_time`, `clock_time_seconds` (a table's hh:mm:ss cell), `relative_time` |

## Sidebar and page layout

Use the `settings/window.rs` helpers, not hand-built pages:

| Need | Use |
| --- | --- |
| A page with header and scrolling body (no footer) | `page_shell` (header is `page_header`: picture, title, one-line description) |
| A titled group inside a page | `section` |
| A card of rows | `card`, separated by `kit::divider`, one row as `row` |
| A card for one setting (icon, title, hint, control right) | `settings_card::card` / `card_reserving` |
| A status pill | `kit::status_badge`; a status line `status_message` |

Sidebar: `SIDEBAR_WIDTH` wide on `theme::background()`, `theme::separator()` its only edge. Rows 30
points: bare icon, title, `selected_tint` when open, faint tint on hover. Pages must work at the
window's minimum size; Pine Studio page tests read `WINDOW_SIZE` and `SIDEBAR_WIDTH`, so change them
together.

## Checking it

Before shipping, look at the page in both themes at default and narrowest window size: a gallery test
or window screenshot (recipe in the gallery tests in `ui/`). Compare card edges and icon alignment
with a neighbouring Settings page, not memory.
