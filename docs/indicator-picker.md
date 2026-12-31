# Indicator picker, catalog and bundled indicators

The picker modal that adds an indicator to a chart and opens a script in Pine Studio, the one
catalog every add-indicator surface draws from, the Pine indicators that ship inside the app, and the
rules for adding one.

## One picker, two hosts

`ui::indicator_picker` draws the modal and keeps its search, selection and section. What choosing an
entry means belongs to a `Host` (`host.rs`): the words, the sidebar rows, a card's badge and button,
what activation does, a card's right-click menu, footer buttons and the empty state. The shared module
imports neither `ui::chart` nor `pine_studio`; add what differs to `Host`, not a flag to the picker.

| Host | Lists | Choosing an entry |
| --- | --- | --- |
| `ui::chart::indicator_host` | native built-ins, bundled indicators, saved indicators and strategies | adds it to the focused chart |
| `pine_studio::library::picker` | saved scripts (libraries too, newest first), then bundled indicators | opens it in the editor |

## On a chart

The toolbar's **Indicators** pill (left of the timeframe selector, `ToolbarAction::OpenIndicators`)
opens the picker, owned by `ChartWorkspace::indicator_picker` and shown beside
the symbol picker. It adds to the **focused** chart (`ChartWorkspace::indicator_target` names it;
a portfolio card is not a target) through `apply_indicator_action`, so undo is one step.

- **Sidebar**: Yours (Favorites, Recents, My scripts, Open Pine Studio), Built-in
  (Overlays, Separate pane), Library (Discover, All indicators), Families. Counts sit on the right.
  Searching lists matches across every section (`sections::search_blocks`) and ignores the sidebar.
  Discover is a fixed "Popular" row and the rest in a seeded order (the Shuffle button bumps the
  seed, so a shuffle is repeatable and needs no random source). `sections` is pure and tested.
- **Cards** show a generated chart (`preview.rs`): fixed synthetic bars, natives computed on the spot,
  each bundled script run once in the background on first open (`host::pine::batch`, on the work
  queue) and cached; a saved script, or one whose run failed, gets a glyph. Never run a script on
  the UI thread.
- **Detail panel** (dropped below 900pt of window): preview, description, author and license, a
  neutral "Add to chart" (never the accent colour), Favorite. A native indicator already on the
  chart offers "Remove from chart"; a script or bundled one "Add another copy".
- **Keys**: ↑/↓ move a row, ←/→ a card (left to the search field while it holds text), Return adds
  and closes, Shift-Return adds and stays open, F stars the selected one (only when the search
  field is not focused), Esc or the Done button (bottom right) closes. Return never removes. The keys are taken before the search
  field is drawn (`read_keys`), like the chart-type menu's.
- **Availability** (`availability`) follows what the market gives an indicator to work from
  (`DataSource::indicator_feed`), against what the indicator needs (`BuiltIn::works_on`):

  | `IndicatorFeed` | Markets | Takes |
  | --- | --- | --- |
  | `Bars` | everything with candles | every built-in, and Pine scripts (`DataSource::takes_scripts`) |
  | `Values` | prediction markets: one probability per bar | EMA and Bollinger Bands |
  | `Nothing` | CoinMarketCap gauges, portfolio cards, no focused chart | nothing |

  A blocked entry is dimmed with the reason shown, and Return does nothing. The toolbar's Indicators
  button is disabled only where nothing is taken; the chart's settings have the Indicators and
  Scripts pages where there is something to put on them, and list no built-in the market has too
  little for. A new built-in says what it needs in `BuiltIn::needs`, never which providers it is for.
- **On a prediction market** the indicators read the chart's own choice: the one its candles, price
  tag, values line and MCP candles are of. That is the first one ticked or, while it has no
  history, the first other choice that has some. The other lines of a chart of several choices, the leading one the header's change names included, have none. The price scale
  fits the lines and not the indicators, as on every chart, so bands that pass 0 or 100% (two
  deviations of a jump to 99% can) leave the plot rather than stretch the axis.
- **A chart keeps its indicators across a market that takes fewer.** Built-ins and scripts are the
  chart's, not the market's: those the market gives too little for wait
  (`workspace::chart::studies`), neither drawn, run nor listed, and are back with their settings on
  the next market they work on. Those that do work are the chart's as anywhere: what is changed on a
  prediction market stays changed on the next one. Sessions, saved layouts and iCloud Sync hold them
  all meanwhile, and a script saved in Pine Studio reaches those that wait. "Remove indicators"
  removes only what shows.
- **A bundled indicator's source is the app's.** A chart stores a copy with its inputs and style, and
  takes the shipped source again each time it is loaded (`PineInstance::take_bundled`), as it does
  for a saved script, so a change to a bundled script reaches the charts that have it. Neither counts
  as a layout change.

## In Pine Studio

The bar's script button (⌃⌘S / Ctrl+B) opens it with the open script badged "In editor", and selected
if the section lists it. It is the only place to list, open, rename or delete scripts.

- **Sidebar**: Yours (Favorites, Recents, My scripts, Indicators, Strategies, Libraries), Built-in
  (Overlays, Separate pane: the bundled ones), Library (Discover, All scripts), Families. No native
  built-ins: they have no source to edit.
- Search also reads script sources (`catalog::Depth::Sources`), ranked after name and alias matches.
  Saved scripts come before bundled ones, so typing "rsi" and Return opens yours.
- A **bundled** indicator is read only, so choosing it saves an editable copy in the Scripts folder
  and opens that ("Edit a copy"). A copy whose source is still the bundled one is opened again
  instead of making another ("Open your copy").
- A card's right-click menu is the script's actions (`library::script_actions`); the footer has New
  Script and the community scripts link; an empty library shows `library::empty_library::short`.
- The picker is drawn before the toolbar and editor so it gets arrows, Return and Esc first, and it
  closes if a sheet or prompt comes up.

## Where it opens

A picker opens on the sidebar section last clicked there, kept per `PickerPlace`
(`indicatorPicker.chartSection`, `indicatorPicker.editorSection`; this computer only). Before a click,
charts start on Discover and Pine Studio on My scripts. Every chart tab shares the chart one.

## Favorites and Recents

One list each for every chart tab and Pine Studio (`store/indicator_picker.rs`).

- **Favorites** of built-in and bundled indicators are `native:ema` / `bundled:macd` strings in the
  `indicatorPicker.favorites` setting (portable, last writer wins, see `sync::record::policy`); a key
  this build no longer knows is dropped on load. Not verified against real CloudKit.
- A saved script's star is the script's own (`LocalScript::is_favorite`) and travels with it.
  `ScriptStore::save` and `rename` keep the star on disk, so a store that has been open for a while
  cannot undo one set elsewhere. Earlier builds put `script:<id>` in the setting;
  `Store::adopt_script_favorites` moves those at startup and after a sync.
- **Recents** (`indicatorPicker.recents`, newest first, 24, this computer only) records what a person
  used: adding to a chart (picker, chart settings, Pine Studio's "Add to Chart") and opening a script
  in Pine Studio. MCP calls, refused adds and the script reopened at startup do not count. The picker
  reads the list when it opens, so cards do not move under the pointer.

Pictures: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib -- --ignored indicator_picker::tests::gallery
pine_studio::tests::the_picker_gallery` (a minute or two: it gives the preview worker time to finish).

## The catalog

`model::indicators::catalog` is pure data and search. A `CatalogEntry` is one row: a native built-in
(`BuiltIn`), a bundled Pine indicator (`model::pine::bundled`) or a saved script. Its `EntryKey`
(`Native`, `Bundled`, `Script`) is the stable identity that tells one row from another;
`EntryKey::stored`/`parse` is the text the favorites and recents keep.

`search` is case-insensitive and ignores surrounding spaces. A title that starts with the query comes
first, then a title or alias that contains it, each group in catalog order. Surfaces that group rows
into sections (the picker's sections) partition stably afterwards, so the rank survives inside a
section.

The chart header's "+" menu (`ui::add_indicator_menu`) is gone: the toolbar's Indicators button opens
the picker for the focused chart, and nothing else adds an indicator from a card. The picker lists the
native built-ins not yet applied, the bundled indicators and the saved scripts; a chart that takes
no scripts (prediction market, gauge) lists the saved scripts' place empty and blocks the bundled
rows. A bundled row's tooltip is its family and summary, and it shows "On chart"
when the chart already has an instance (a bundled indicator can be added again). A pick is an
`Action` (`Add`, `AddScript`, `AddBundled`) that `ChartWorkspace::apply_indicator_action` applies as
one undo step; it refuses to add what the chart's market gives too little for (which is never on it
to take off), so any surface can call it, as the MCP tools and Pine Studio's "Add to Chart" do through
`apply_indicator`, `insert_script` and `add_script_on_focused`. Replacing a chart's market with one
that takes fewer puts the others aside (above); it removes nothing.

Families (`Family`: Trend, Momentum, Volatility, Volume & Flow, Structure) are what an indicator
measures. Every family must have at least one entry (a test checks it). Natives get their family,
summary and aliases in `CatalogEntry::native`.

**Placement is a promise.** A native built-in is drawn by the chart inside the price plot (volume as a
band under the candles, the others over the candles) and never has a pane of its own: anything that
needs a pane and a scale of its own is a bundled Pine indicator. Volume is the one native the
catalog still lists under "Separate pane", for want of a third placement for a band. RSI was a native one drawn as a band
of the price plot while the catalog called it "Separate pane"; it is now the bundled `rsi`. The
favorite `native:rsi` that was stored then is read as `bundled:rsi` (`EntryKey::parse`), and a layout
that kept RSI as the `show_rsi` flag of its built-in indicators gets the bundled RSI when the chart
opens (`Chart::adopt_legacy_rsi`, hidden if its eye was off); the flag is still written, always
false, so an older build can read the row. A test draws every bundled indicator and checks that its
pane count matches its `overlay` flag.

## Bundled indicators

`model/pine/bundled/mod.rs` lists 21 Pine indicators, each a `.pine` file in `model/pine/bundled/`
included with `include_str!`. They are not the demo scripts (`pine_studio::library::demo`, which are copied
once into the user's library and then belong to the user): a bundled indicator is always available
and is never written to the Scripts folder.

Adding one to a chart makes an ordinary Pine instance (own pane or overlay, inputs, styles,
visibility, undo, persistence, the MCP Pine tools). Its script id is `builtin:<id>`
(`indicators::script_id`). The instance stores the source it was added with, like every script, so
a later release that changes a bundled script does not change charts that already have it.

Rules for a bundled indicator:

- Original work written from the published definition of the study, under the app's license. Do not
  paste code from TradingView, a community script or another project. Vela (Apache-2.0) was read for
  names and default lengths only.
- It compiles with **zero diagnostics, warnings included**, and draws something on the test bars. Both
  are tests in `model::pine::bundled`; the overlay flag in the table must agree with the script's
  `indicator(overlay = ...)`.
- An `id` is stable for ever: favorites and instances on saved charts refer to it. Never rename or
  reuse one.
- If a `ta.*` it needs is missing from the engine, write it out in the script. Do not extend the
  engine for a bundled indicator.
- `author` and `license` are shown in the picker's detail panel. They exist so a differently
  licensed pack can sit beside these later.

## Not bundled: LuxAlgo's Library scripts

LuxAlgo publishes its Pine indicators under CC BY-NC-SA 4.0. That cannot go into a GPL-3.0-only
program (the license forbids added restrictions, and share-alike needs the same Creative Commons
license), their Terms of Service forbid crawling and storing site material without written
permission, and there is no bulk source API. LuxAlgo's license page asks to be emailed
(partners@luxalgo.com) about redistribution or embedding. Until that is settled none is included.
