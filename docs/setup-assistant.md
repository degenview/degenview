# Setup Assistant

A sheet that walks a person through the keys, accounts and permissions that unlock more of the app:
Alpaca, Oanda, Tiingo, dxFeed, CoinMarketCap, MetaTrader 5, SEC EDGAR, iCloud Sync and the TradingView import. Each page says why the thing is asked for, what it gives and whether it is free, and takes
the key right there. Nothing is required: every step can be skipped and every page can be reached
again.

Code: `model::setup` (the rules, pure), `host::setup` (state, the survey, the sheet's life),
`ui::setup` (the pages and their words), `host::settings::forms` and `ui::settings::forms` (the
forms Settings and the assistant share).

## When it opens

The assistant has three occasions (`model::setup::Occasion`). They decide the headline and which
steps are listed.

| Occasion | Opens when | Lists |
| --- | --- | --- |
| `First` | At launch, when this computer has been shown none of the steps this build has | Every available step |
| `New` | At launch, when steps were added since the person last went through it | Only the steps not seen yet |
| `Opened` | By hand: Help ▸ Setup Assistant… or Settings ▸ About ▸ Open… | Every available step |

A `New` plan with one step is that step alone, with no welcome, progress strip or summary: one
question, not a tour. On `First` a single step keeps its frame.

### The launch rule

`model::setup::on_launch(seen, available, done)` returns a plan, or `None` when there is nothing to
ask. A step is worth opening for when it is **available, unseen and not done**. If every unseen step
is already done (a key can come from an environment variable), nothing opens. If any is not, the
assistant opens: `First` when `seen` holds none of the names this build knows, else `New` with the
unseen steps (done or not, so the person sees the whole picture of what is new).

The TradingView step is an action, not a setting, so it is never done: it is worth opening for
whenever it is available and unseen.

### What "seen" is

The `setup.seen` setting (`host::setup::SEEN_KEY`) is a JSON array of step keys. It is local to this
computer and is in the never-sync list of `sync::record::policy`: a key or an account belongs to one
computer, so a step shown on one Mac says nothing about another.

- `model::setup::Seen` keeps its strings as text, so a key written by a newer build survives an
  older build saving the list again. Only the names this build knows count for `knows_none()`.
- Every step of a plan is marked seen on the first frame the sheet is on screen
  (`Session::mark`), not when the person reaches it. Closing it by any means (Esc, Set Up Later,
  Done) therefore never asks again. A hand-opened sheet marks its steps once its survey has answered
  and the list is on screen.
- A value that cannot be read is replaced, not kept: it only decides what to ask, and keeping it
  would ask about everything on every launch.
- Opening the TradingView import by hand (File ▸ Import from TradingView, the toolbar, the new-tab
  page) calls `SetupAssistant::step_aside(TradingView)`: the step counts as seen and an open
  assistant goes away. One still waiting to appear decides again, when a window is calm, whether
  anything is left to ask.

## Steps and their keys

`StepKey::ORDER` is the order the assistant shows. TradingView stays last: it brings a whole account
over, which is best done once the rest is ready.

| Step | Key (saved) | Settings page | Available | Done when |
| --- | --- | --- | --- | --- |
| Alpaca | `alpaca` | Alpaca | Everywhere | A key is saved, or Alpaca's environment variables are set |
| Oanda | `oanda` | Oanda | Everywhere | Same, for Oanda |
| Tiingo | `tiingo` | Tiingo | Everywhere | Same, for Tiingo |
| dxFeed | `dxfeed` | dxFeed | Everywhere | The switch is on, and an account has its address and token |
| CoinMarketCap | `coinmarketcap` | CoinMarketCap | Everywhere | Same, for CoinMarketCap |
| MetaTrader 5 | `metatrader` | MetaTrader 5 | Only where a terminal is running (Windows) | Reading is on |
| Trade from MetaTrader 5 charts | `metatrader-trading` | MetaTrader 5 | Only where a terminal is running (Windows) | Reading and trading are on |
| SEC EDGAR | `sec-edgar` | SEC EDGAR | Everywhere | A contact address is saved, or the environment gives one |
| iCloud Sync | `icloud-sync` | iCloud Sync | Only builds with iCloud Sync (`platform::has_icloud_sync`) | The switch is on and no consent prompt waits |
| TradingView | `tradingview` | none | Only when the TradingView app is on this computer (`tradingview::installed`: its data folder exists; nothing in it is read) | Never (an action) |

**The keys are stable. Never rename one and never reuse one**, even for a step that is removed: an
old string in someone's `setup.seen` would mark a new step as seen. `StepKey::parse` reads them
back; a string it does not know was written by a newer build and is kept.

**Retired keys:** `ai`, the AI Assistant step, `bitpanda`, the Bitpanda data key step, and
`twelvedata`, the Twelve Data key step. All were removed before release. Lists written by
development builds may still hold them; they read as unknown, never count as a step seen and are
kept like any other name. Pine Studio and Settings ▸ AI Assistant carry their own setup. Bitpanda's
and Twelve Data's keys are set up in Settings only, by choice: do not add a step for either again.

## What is done: the survey and the live probes

Two things answer "is this set up", for two different moments.

**The survey** (`host::setup::Survey::look`) runs once on a worker (`work_queue::SNAPSHOTS`) when
the app starts and when the assistant is opened by hand. It may block: it asks the Keychain and reads the store, and checks that TradingView's data folder exists
(`tradingview::installed`, one metadata check: no file opened, no folder listed, because antivirus
software flags an app that reads another app's cache at launch; the data is read only after the
person chooses to import). It returns which steps are available, which are done and which of those
come from the environment (`from_env`).

**`done_now`** runs on every frame while the sheet is open and answers from what the app already
knows. Nothing in it waits on the Keychain, the database or the network, so a key saved on the page
on screen turns its progress capsule green on the next frame.

| Step | Survey (worker) | `done_now` (frame) | Environment fallback |
| --- | --- | --- | --- |
| Alpaca, Oanda, Tiingo, CoinMarketCap | `api_keys::sample_key(source)`, which may ask the Keychain | `api_keys::key_stamp(source)`, an atomic | `api_keys::from_environment(source)`; the step is in `from_env` and stays done |
| dxFeed | The `dxfeed` setting | `FormInputs::dxfeed`, the settings as the forms read them | none |
| SEC EDGAR | The `sec.contact` setting | `FormInputs::sec_contact`, the saved address as the forms read it | `fundamentals::contact_in_environment()` |
| iCloud Sync | `store.sync_enabled()` and no pending prompt | `store.sync_enabled()` kept in a `ChangeCached` until the database changes, and `SyncView::prompt` | none |
| TradingView | `tradingview::installed()`: the data folder exists, nothing read (decides availability, not done) | never done | none |

A key the app has not been asked about yet counts as not saved in `done_now`; the survey asked, and a key saved or used since is known.

An unconfigured step that was passed is "skipped"; one not reached yet is "not set up". The sheet
tells them apart with the steps visited in this run (`ui::setup::visited`).

## States and the calm frame

`host::setup::SetupAssistant` is a `Clone` handle every window shares; the focused window draws it.

```text
Looking (a worker reads the machine) -> Waiting (there is something to ask) -> Open -> Idle
```

- `poll()` runs once per frame in `DegenViewApp::logic`. When the launch look answers it reads
  `setup.seen` again (the import may have been opened by hand meanwhile) and moves to `Waiting` or
  `Idle`.
- `Waiting` becomes `Open` only on a **calm frame** in the focused window (`calm`): no modal layer
  was drawn last frame, no popup or menu is open, no text field wants the keyboard, nothing is
  being dragged and no pointer button is down. Otherwise it waits for a later frame. On the way it
  reads `setup.seen` once more.
- `open(ctx)` opens by hand: it shows the welcome at once while a fresh survey runs (a
  `LoadingIndicator` in place of the list, and Get Started is disabled). A launch look still
  running becomes this one's. Calling it while open does nothing.
- `show(ctx)` draws the sheet and returns `Some(Outcome::ImportTradingView)` when the person chose
  what to import. The sheet is gone by then, and the app opens the import over the focused chart tab
  (`AppAction::ChooseTradingViewImport`, then `import_tradingview(Start::Choose)`).

### Draw order

`app/window.rs` draws the assistant **before** the restart prompt, the session-save error and the
MCP questions, so those appear above it. The assistant is drawn only in the focused window. When it
is opened from Settings, the focused tab window is raised, so the sheet is not hidden behind the
Settings window.

## Shared forms

Settings and the assistant edit **one** `SharedForms` (`host::settings::forms`), built in
`app/mod.rs` and cloned into `SettingsHost` and `SetupAssistant`. It holds `KeyForms`
(`ui::settings::forms`: the Alpaca, Oanda, CoinMarketCap, Tiingo, Twelve Data and Bitpanda key forms, the AI form, which
only Settings draws, and the SEC EDGAR form) and the saved values the forms show (`FormInputs`: the
AI prefs and the contact address). A key half-typed in one view is still there in the other.

- `inputs(&store)` reads the saved values: the AI prefs again every second, the contact address only
  after a database write.
- `with(|forms| ...)` hands out the forms to draw. **It never takes the store.**
- `apply(&store, FormAction)` carries out what a form asked for (`SetSecContact`, `Ai(...)`) and
  puts a failure on the form it came from. Both views send `FormAction`s; neither saves on its own.

**Lock order:** the assistant's state, then the store, then the forms. Settings: the store, then the
forms. Because `with` never takes the store, a view drawing under the store's lock (Settings does)
can draw a form. The assistant draws under its own state's lock and under neither of the others.

## Page anatomy

One sheet (`kit::sheet::show_escapable`), a fixed size so it does not jump between pages: width
`(window - 32)` within 460 and 620 points, height `(window - 32)` within 300 and 640. It must fit
the 620 x 420 minimum window. Under 560 points the pictures get shorter, and under 440 they go.

```text
header   moving picture (welcome, TradingView)  |  progress strip (steps)
body     scrolls, with faded edges; the scroll position resets on a page change
footer   hairline and buttons
```

A page arrives with a 0.18 s fade and a 12 point slide in the direction of travel.

- **Welcome** (`welcome_page`): a moving picture, a headline per occasion ("Welcome to DegenView",
  "Something New to Set Up", "Setup Assistant"), one list of every step (the provider's line mark
  in a hairline square, or a bare icon; name,
  a cost chip or a green "Set up" badge; a row opens its step) and the promises: about two minutes,
  where keys are kept (`platform::keys_stay_hint`) and that everything can be changed in Settings.
- **Step page** (`step_page`), top to bottom:
  1. the logo, title and subtitle: a provider's line mark (`Icon::AlpacaMark`, `OandaMark`,
     `TiingoMark`, `CoinMarketCapMark`, `SecEdgarMark`, the same marks as Settings' sidebar), drawn
     large and bare in a 56 point rounded square with a faint fill and a hairline. iCloud Sync keeps
     its Settings art;
  2. neutral **cost chips** ("Free account", "Free, no account") and a green "Set up" badge once done;
  3. **why** the key is needed. SEC EDGAR says here that the SEC does not check the address, so a
     made-up one works too;
  4. **What you get**, a card of two or three rows with a bare check icon;
  5. **how to get it** (`api_keys::how_to`, drawn with `kit::steps`): numbered steps and a button
     that opens the page they start on. It comes before the form, so the person reads where the key
     comes from before being asked for it. Settings keeps the form first. Oanda's first step says
     where its API is available (the US, Canada, the UK, Australia, Singapore and Japan; not the
     EU or OANDA Global Markets, practice accounts included) and points to Tiingo otherwise, so the
     person knows before signing up. SEC EDGAR has none: there is nothing to get;
  6. **the Settings page's own form piece**, drawn from the shared forms (`api_keys::credentials`,
     `dxfeed::body`, `sec_edgar::contact_section`, `sync::setup`). The link to get a key is the button under the
     steps, so the form has no "Get API Key" of its own.
- **TradingView step**: the import welcome's moving picture, a card of the three kinds that come
  over with no counts (nothing has been read), a line saying the data is read only when the person
  chooses to import, and the promises. Its main button, Choose What to Import, ends the assistant
  and returns the outcome; the import then reads, behind its own waiting page.
- **Summary** (`finish_page`): a green check, "You're All Set" and one row per step: Set up,
  Skipped or (for the import) Not now. A row that is not set up can be clicked. Under the headline,
  `platform::setup_again_hint` says where to come back to it.
- **Progress strip** (`progress`): a caption ("Step 3 of 9", "2 set up") and one 6 point capsule
  per step. Set up is green, passed is gray, and a plate slides to the step on show. A hovered
  capsule grows and says what became of its step; a click opens the step. It is absent on the
  welcome and on a single-step plan.

### Footer

Leading button at the start, then the trailing ones from the outer edge in. When a language writes
the labels too long for one row, the footer takes two.

| Page | Leading | Trailing |
| --- | --- | --- |
| Welcome | Set Up Later (Close when opened by hand) | Get Started |
| Step, not set up | Set Up Later | Skip, Back |
| Step, set up | Set Up Later | Continue (the main button, eased in), Back |
| TradingView step | Back | Choose What to Import, Not Now |
| Single new step | none | Not Now, or Done once it is set up |
| Summary | Back | Done |

Next skips steps that are already set up; Back never skips, it returns to what the person just saw.

### Keyboard

- Esc closes the sheet. A click beside it does nothing: it can open unasked, and a stray click must
  not lose it.
- No button has the focus until the keyboard moves it there.
- Return presses the page's main button through `kit::focus::default_enter`, and only when nothing
  has the focus, nobody was typing, no popup is open and the sheet was on top the frame before. A
  sheet nobody asked for also waits 0.4 s, so a key pressed for something else does not choose.

## Ways back in

- **macOS:** Help ▸ Setup Assistant… (`NativeCommand::OpenSetupAssistant`, selector
  `openSetupAssistant:`), listed first in the Help menu.
- **Everywhere:** Settings ▸ About, the Setup Assistant row with an Open… button
  (`SettingsAction::OpenSetupAssistant`, then `AppAction::OpenSetupAssistant`).

Both reach `SetupAssistant::open`, so the occasion is `Opened`.

## Tests and the gallery

- `model::setup`: the keys are stable, `Seen` keeps names it does not know, `on_launch` for a first
  run, everything done, everything seen, a new undone step and a new step already done; plan
  navigation.
- `host::setup`: shown once and marked seen when on screen; a new step reopens with only that step;
  Esc and Set Up Later never re-ask; a done step is skipped forward and reachable with Back; it
  waits behind another modal or a typing field; `open` lists every step; `step_aside`; the import
  outcome; an address typed in the assistant reaches the store and the Settings forms.
- `ui::setup`: every button asks for what it says, Return and Esc, and every page fits its sheet in
  the pseudo-locale (`en-XA`) at 1200 x 800, 620 x 420 and 500 x 420 without a cut label,
  untranslated text or overlapping footer buttons.

The gallery writes a picture of every page, in both themes, by hand:

```sh
DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib gallery_of_the_setup_assistant -- --ignored
```

All pictures take a long while. Narrow them with comma-separated filters
(`ui/setup/gallery_tests.rs`):

| Variable | Narrows to | Example |
| --- | --- | --- |
| `DEGENVIEW_GALLERY_ONLY` | Pictures by name (`welcome-first`, `step-tiingo`, `step-alpaca-set-up`, `finish-partly`, ...) | `welcome-first,step-tiingo` |
| `DEGENVIEW_GALLERY_THEMES` | `dark` or `light` | `dark` |
| `DEGENVIEW_GALLERY_SIZES` | `1200x800` or `620x420` (the larger pages are drawn at both) | `620x420` |

Files are named `setup-<picture>-<size>-<theme>`. Look at them before shipping a change to a page.

## Adding a step

When a feature needs a key, an account or a permission before it works, add a step **in the same
change**.

1. **Add a `StepKey`** in `model/setup/step.rs`: the variant, its place in `ORDER` (TradingView
   stays last), and a `key()` string that was **never used before**, in this repository's history
   or in a removed step. Add it to the key test. Say in `is_action` whether it is something to do
   rather than to configure.
2. **Survey and probes** (`host/setup/survey.rs`): decide when it is available (`available`), and
   how it is known to be done, twice. The survey may block, on a worker. `done_now` must be
   frame-safe: an atomic, a cached answer or a value the frame already read. An environment
   variable that makes the feature work counts as done, and goes in `from_env`.
3. **Copy** in `ui/setup/words.rs`: the title and subtitle, the cost chips, **why** it is needed,
   and **what the user gets**. Say whether it is free, and say it plainly. Keep the sentences short.
4. **The form.** Expose the Settings page's form as `pub(in crate::ui)` pieces and draw them in
   `step_page::form`. Never a copy: a key typed in the assistant must be the key Settings shows. If
   the form holds state or needs saved values, put them in `KeyForms` and `FormInputs`, and let
   `SharedForms::apply` do the saving through a `FormAction`.
5. **Tests and gallery.** Extend the `model::setup`, `host::setup` and `ui::setup` tests: the step
   in `ALL`, so `every_page` draws it in the pseudo-locale and the gallery, set up and not.
6. **Translations.** Every new `tr!` string goes in `assets/locales/*.po`
   ([Localization](localization.md)); a string that names a Mac goes in `ICLOUD_MESSAGES`.
7. **Changelog.** A step people will notice gets its own `changes/<slug>.json` entry; while the
   assistant itself is unreleased, edit `changes/setup-assistant.json` instead.

An existing person who has not set the step up will see the assistant once, as "Something New to
Set Up", with only that step. A person whose `setup.seen` is empty sees `First`. Someone who has
already set the step up (or whose environment does) sees nothing. Keep that in mind when the step is
about something many people already have.

Other docs that go with a step: the Settings page's own doc, and the user documentation site
(see [AGENTS.md](../AGENTS.md#user-documentation)).
