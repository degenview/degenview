# Localization

How the interface is shown in more than one language. The runtime is `src/i18n/`, a leaf module like
`format.rs` and `platform.rs`: every layer may import it and it imports none of them.

The pieces are the standard ones, so a translator's tools and a new engineer's expectations work:

| Need | Standard used |
| --- | --- |
| Catalogs | GNU gettext `.po` files and a `.pot` template (`ferrocat-po` reads and writes them; GNU `msgfmt` is the judge of validity) |
| Plural forms | the catalog's own `Plural-Forms` header, tested against CLDR (`icu_plurals`) |
| Language tags and fallback | BCP 47 and CLDR's fallback chain (`icu_locale_core`, `icu_locale`) |
| The system's languages | `sys-locale` |
| Dates and times | CLDR patterns through `icu_datetime` |

**State.** The runtime, the language setting and Settings ▸ Appearance ▸ Language exist, and the
shared date helpers (`ui::kit::time_text`, `i18n::datetime`, Settings ▸ Appearance) are translated.
**Spanish (Spain)** (`assets/locales/es.po`, tag `es`) was the first translation, **Simplified
Chinese** (`assets/locales/zh.po`, tag `zh`) the second and **German** (`assets/locales/de.po`, tag
`de`) the third, followed by **Russian** (`ru`) and **Hindi** (`assets/locales/hi.po`, tag `hi`) and **Polish** (`assets/locales/pl.po`, tag `pl`), and **Traditional Chinese** (`assets/locales/zh-Hant.po`, tag `zh-Hant`), so the language card shows in release builds too; it hides itself whenever only one
language is offered. The rest of the
interface is still English literals; moving it over, directory by directory, is the next step.

## Writing text

User-facing text is written in English where it is used, through one of three macros that return it in
the language in use. The English text is the key of the catalogs (gettext's `msgid`).

| Write | Returns | For |
| --- | --- | --- |
| `tr!("Save")` | `&'static str` | A label. Goes wherever a literal went. |
| `tr!("{symbol} crossed {price}", symbol = s, price = p)` | `String` | A sentence with values, put in by name. |
| `tr_n!(count, "{count} alert", "{count} alerts")` | `String` | A counted message: the plural form the language uses for `count`. `{count}` is passed for you. |
| `tr_c!("month abbreviation", "Jan")` | `&'static str` | English that translates differently in different places (the same word as a verb and as a noun). The context is the first argument (`msgctxt`). |
| `tr_noop!("Image hosting")` | `i18n::Marked` | Text in a `static` or `const` table (a registry of providers), where a macro cannot run. The text is in the catalogs; read it with `.text()` where it is drawn. |

The compiler checks each message (`i18n::check`, a `const` block in the macros), so a mistake is a
build error at the call:

- The text is a **plain string literal**: not a `const`, a `format!` or a `concat!`.
- Every `{name}` in the text is passed as `name = value`, and every value passed is in the text (a
  counted message may leave `{count}` out of one form). A message with no values has no braces.
- No leading or trailing space in the text, and not empty.

Rules that need a person:

- **Never build a sentence from pieces.** `format!("{} {}", tr!("Delete"), name)` cannot be
  translated: another language puts the words in another order. Write one message with the value in it.
- Never `if count == 1 { "item" } else { "items" }`; that is `tr_n!`.
- **A run of items is `i18n::join_list`, not `join(", ")`.** CLDR's "and" list pattern (`icu_list`)
  writes `a, b, and c` in English, `a, b y c` in Spanish and `a、b和c` in Chinese. Pass the result to
  `tr!` as a value when the list sits in a sentence; end a truncated list with its own item
  (`tr!("{count} more")`) so the "and" lands before it. Two measurements side by side (a count of bars
  and a duration) are not a list: separate them with ` · `.
- **One message, one meaning.** Reuse a text only for the same meaning; use `tr_c!` when two places
  need different translations of the same English (a test fails on a text written both counted and
  plain).
- **A table of text is marked, not translated where it is written.** A `static` registry (the snapshot
  providers) holds `tr_noop!` values and the code that draws it calls `.text()`. A field typed `Marked`
  cannot be drawn by mistake: it is not a `&str`.
- **A record of what happened is data, not a sentence.** The paper journal stores the English sentence
  (for exports and MCP) and a `PaperNote` (what happened); the table writes the sentence from the note in
  the language in use. A line written before notes existed has none and shows its sentence.
- **Do not keep the text.** The language can change under a running process (the alert agent follows
  Settings, a test sets one with `with_locale`), so a `&'static str` or `String` from a macro
  belongs to the frame being drawn. A cache that must survive a
  frame is made again when `i18n::revision()` changes. (A `const` or `static` cannot hold one: the
  macros are not `const`.)
- Do not translate what is not interface text: symbols, tickers, Pine source and its errors, log
  lines, MCP tool descriptions, market and provider data, file formats, keys of saved data, and
  names the person gave (a layout, a watchlist, a script), including the example ones in a picture.
- Wording that depends on the platform (`platform.rs`) is one whole message per platform
  (`if cfg!(windows) { tr!(…) } else { tr!(…) }`), never a platform word put into a sentence: another
  language writes the sentence its own way and inflects the word. A text that needs the platform's
  name gets a function there that returns the whole sentence ("Secret not found in your Keychain",
  "Show in Finder"). Where a longer text holds one, split it into sentences and join them with `i18n::join_sentences`, which
  writes the space the language wants (none after Chinese 。).
- **Only a Mac is called a Mac.** A message that names a Mac or the Keychain is worded in
  `platform.rs`, beside what Windows and Linux say instead. The exceptions are what only iCloud Sync
  can show, and `only_a_mac_is_called_a_mac` (`src/i18n/tests.rs`) lists them.
- **A status line keeps no text.** A `StatusMessage` that says the same thing whatever happened, such
  as `StatusMessage::saved_securely()`, is stored as how to write it and written when drawn, so a
  language chosen after the save reaches it. `StatusMessage::ok`/`error` with text keep that text as
  written at the event; use `Words::Written` for a fixed message that can outlive a language change.

The words for the market types (a listing's name, a candle length's description, Oanda's environments,
the liquidation size filters) are functions of `model::labels`, not methods of the types: those are
the pure market types, which import no `i18n`.

A widget's `egui::Id` must not be made from translated text: the id would change with the language.
Make it from the enum variant or a fixed name. `kit::field` takes that name as `id_salt`, apart from the
title it shows; focus and a revealed secret live under it.

Widths are measured from the words, never tuned to English. A column that holds a tag or a status
badge is sized with `grid::tags_width` / `grid::badges_width`; a button a row keeps room for, with
`kit::push_button_width` / `sheet_button_width`; a row of parts that may not fit side by side flows
them by their measured widths (the About footer, `footer_rows`).

### Dates and times

Call `i18n::datetime` (`date`, `month_day`, `month_day_time`, `weekday_month_day`, `month_year`,
`weekday_name`, `weekday_short`, …); never a `MONTHS` table of your own and never a `tr!` that puts a
month name in a sentence. The language's own order, names and separators come from CLDR.

- English output is what it always was (`Oct 9, 2026`, `Oct 9, 14:03`, `Monday, October 9`), except
  Settings ▸ About, which wrote the build date day first (`11 Oct 2026`) and now writes it like every
  other date (`Oct 11, 2026`).
- Dates are **Gregorian in every language** (the formatters are built with `-u-ca-gregory`, in one
  place). The model, Pine and the pickers' grids count Gregorian days, and ICU would otherwise write a
  Persian or Thai date in its own calendar ("Bahman 1404") over a Gregorian grid. A language's own
  calendar is decided with the first language that has one, because the grids and the date parser
  have to follow.
- Times are on a 24-hour clock in every language, as a trading app shows them. `month_day_clock` is the
  one place that follows the language's own clock (the alert drawer). Charts follow their own setting
  (`MomentFormat`, see [Charts](agent-guides/charts.md)), which offers a 12-hour clock.
- ICU writes U+202F before "PM"; it is turned into a plain space, because fonts rarely have it.
- Weekday initials are CLDR's narrow stand-alone names (`M`, `一`, `सो`), never the first letter of a
  longer name.
- Relative time ("5 min. ago") stays `tr_n!` messages: ICU4X has no stable formatter for it.

### Units of large numbers

Volumes, turnover, market caps and other large figures are written by `i18n::number::abbreviate`,
never with a table of their own: it picks the unit, takes the caller's decimals and moves a figure
that rounds up into the next unit (999,999 is `1M`). A message that names an amount takes it as a
placeholder (`{amount} and up`) filled from the same code, never written into the translation.
English counts in thousands, `K`, `M`, `B`, `T`; Simplified Chinese in myriads, `万`, `亿`, `万亿`,
and Traditional `萬`, `億`, `萬億`, as Chinese market apps write them. A Latin unit may stand a space
apart; a Chinese one sits against the figure (`2268.00万`). Each place keeps its own precision and
only swaps the unit. Pine's `format.volume` is script semantics and does not follow the interface.

## Languages

`i18n/locale.rs` has one table, `LANGUAGES`. `English` is the source. `Pseudo` (`en-XA`) is a tool:
accented, about 40% longer and in brackets, so text that was never put through `tr!` shows without
brackets, a label that is cut shows its missing `]`, and a fixed width that is too small shows at once.
It is offered in the language picker of debug builds only.

- **Look at a screen in it:** `DEGENVIEW_LOCALE=en-XA cargo run`, or pick it in Settings ▸ Appearance
  (debug builds). `DEGENVIEW_LOCALE` names the language for one run over the saved choice and the
  system's; use it for screenshots too.
- **Text must not be cut.** A label that does not fit wraps (`kit::paragraph`) or makes its row
  taller, or, in a miniature, shrinks to fit (`kit::galley_fitted`); `kit::galley` cuts with an
  ellipsis and is for chrome that has a real width limit. `render_tests::Screen::truncated_text`
  reports the text a frame shows cut with an ellipsis, and a page's pseudo-locale test asserts it is
  empty.
- **In a test:** `i18n::with_locale(Locale::PSEUDO, || …)` sets the language for the test's own
  thread, so tests running beside it are not affected. Never call `i18n::set` in a test: it changes the
  language of every thread.

### Choosing the language

`DEGENVIEW_LOCALE` (a tag, which may name any language, the pseudo-locale included) over the saved
choice (`Preference::Fixed`) over the system's first language the app offers (`Locale::negotiate`:
exact tag, then CLDR's fallback chain, so `es-MX` gets Spanish and `zh-Hant-TW` gets Traditional
Chinese) over English. "Offered" is `Locale::selectable()`, the languages the picker lists: natural
languages, plus the pseudo-locale in debug builds. Resolution takes that list as an input, so a choice
the picker cannot show (a pseudo-locale saved by a debug build and read by a release build, whose
picker is hidden) is kept in the store and not applied, and the system's languages cannot select it
either. The choice is the `language` setting (`"system"` or a tag), local to the Mac: it is not in
`sync::record::policy`, so another Mac is not moved. `host::language` reads it at startup and saves a
change from Settings (`host::language::save`); the language in the app does not change while it runs,
because kept text, the native menus and every open window would each switch at a moment of their own.
Picking a language raises a modal, "Restart to change the language?" (`ask_to_restart` in
`ui/settings/window.rs`; nothing is asked when the pick is the language already in use). Restart Now
sends `SettingsAction::Restart` → `AppAction::Restart`: the app quits through the same question as ⌘Q
and `service::update::install::relaunch_running_app` reopens it. Later keeps the choice saved. A quit
that is called off cancels the reopen. `app/tabs.rs` still repaints every window when
`i18n::revision()` changes, which only the alert agent and tests cause.

The system's languages come from `service::system::language`, which asks `sys-locale`.

## Catalogs

One gettext file per language, `assets/locales/<tag>.po`, compiled in (`LANGUAGES`).
`assets/locales/messages.pot` is the template: every message of the source, untranslated, with the
files that write it. A test fails when the template lacks a message the source writes or lists one it no
longer does, and names them. That is the whole contract: the order, the header and the `#:` references
are informational (`msgmerge` and translation platforms refresh them), so moving a message to another
file or releasing a version does not fail it. Rewrite the file with

```bash
UPDATE_POT=1 cargo test --lib i18n::tests::the_template_lists
```

```po
msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"
"Language: es\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

msgid "Save"
msgstr "Guardar"

msgctxt "month"
msgid "May"
msgstr "mayo"

msgid "{count} alert"
msgid_plural "{count} alerts"
msgstr[0] "{count} alerta"
msgstr[1] "{count} alertas"
```

- A message is found by its English text (`msgid`) and its context (`msgctxt`); a counted one by its
  singular, with one `msgstr[i]` per form of the header's `Plural-Forms`.
- A catalog may be laid out any way GNU gettext accepts (entries with or without blank lines, comments,
  wrapped strings, CRLF): an entry starts at its `msgctxt` or `msgid`, as in gettext's grammar. The
  loader reads valid catalogs; deciding that one is valid is `msgfmt`'s, which
  `the_catalogs_and_layouts_are_valid_gettext` runs on every shipped file and on each layout the tests
  use (it needs gettext's tools, which CI's Linux image has).
- A message the catalog lacks, leaves empty, or marks `fuzzy` shows in English. Every shipped
  catalog translates every message, so a change that adds or rewords one translates it in all of them.
- Bring a catalog up to date with the source: `msgmerge -U assets/locales/es.po
  assets/locales/messages.pot` (a translation platform such as Weblate does it by itself).
- `every_catalog_matches_the_messages_in_the_source` fails on a message that is no longer in the
  source (stale), a message the catalog gives no translation for, a `{name}` the source does not
  pass, a text that uses other values than its English, and a message counted in one place and not
  in the other. A catalog whose `Plural-Forms` disagrees with CLDR for its language is caught by
  `the_plural_formulas_translators_write_agree_with_cldr`, once the language's formula is in it.

### Adding a language

Agents: the procedure, the quality bar (context-specific wording, glossary, consistency pass) and the
verification are in [Translation](agent-guides/translation.md). The steps for the code:

1. Add a row to `LANGUAGES` (`tag`, `native_name`, `Kind::Natural`, `counting`, and its
   `include_str!` of the catalog). `counting` is how it abbreviates large numbers: Japanese and
   Korean count in myriads too, and need their own units in `i18n/number.rs`. Plural rules and date patterns come from the catalog's header and CLDR; no code per
   language.
2. `msginit` or the translation platform makes `assets/locales/<tag>.po` from `messages.pot`. Its
   `Plural-Forms` is the standard GNU one for the language. Translate every message before adding the
   row: the tests fail on a shipped catalog with a gap.
3. Add the language's formula to `the_plural_formulas_translators_write_agree_with_cldr`.
4. **Fonts.** Latin, Cyrillic, Greek and Devanagari need nothing. Text of any other script that a
   person or a script writes already draws with the system's font (`ui::theme::han_fallback`, then
   `ui::theme::system_fallback`). A catalog in such a script may still want its font installed at
   start in `ui::theme::base_fonts`, as Chinese has, to choose the face and not to depend on what
   the machine has.
5. Draw Settings and a chart screen in the language and in the pseudo-locale at the smallest window
   size, in both themes, and look at the pictures.
6. Add the language to the packaging that names languages (below) once those carry translations.

### Packaging that names languages

Spanish, Simplified and Traditional Chinese, German, Russian, Hindi and Polish are listed in each of these (the macOS bundle, the Windows installer,
the Flatpak metainfo and desktop entry); a language added later is added to each, as follows:

- **macOS bundle** (`tools/bundle.sh` writes both `Info.plist` files). Add `CFBundleDevelopmentRegion`
  (`en`) and `CFBundleLocalizations` (`en` plus each tag) to the app's and to the alert agent's
  `Info.plist`. Without the list macOS treats the app as English-only: it keeps the standard strings
  it draws itself (the Services and Window menus' own items, the open and save panels, the
  notification permission prompt, the Dock's menu) in English whatever the system language. The
  menu items the app titles (`native_bridge.rs`) and the notification text follow the app's own
  setting either way. `NSLocale.preferredLanguages`, which `service::system::language` reads, is the
  user's list whatever the bundle declares, so it needs no change. Check the `.app` in `System
  Settings ▸ Language & Region ▸ Applications` and the Dock menu in the new language.
- **Windows installer** (`packaging/windows/degenview.iss`). It has no `[Languages]` section, so
  Inno Setup's wizard is English. Add `Name: "en"; MessagesFile: "compiler:Default.isl"` first, then
  `Name: "<tag>"; MessagesFile: "compiler:Languages\<Name>.isl"` for each, and the wizard follows the
  system language. A language Inno Setup ships no `.isl` for needs one added under `packaging/windows/`:
`ChineseSimplified.isl` is a translation of Inno's own `Default.isl` (every key, the `%1` and
`[name]` values unchanged; UTF-8, `LanguageID=$0804`, code page 936), referenced from the script by its
bare file name. `ChineseTraditional.isl` is the same for Traditional Chinese (`LanguageID=$0404`, code page
950, language name `zh_Hant`). Compile it with the pinned Inno Setup and run the setup with `/LANG=zh` (or
`/LANG=zh_Hant`) to see it.
  The installer's own `[CustomMessages]` and the shortcut names (`[Icons]`) are English text to
  translate there. The app inside does not read the installer's choice; it follows the setting.
- **Flatpak metainfo** (`packaging/flatpak/es.nico.degenview.metainfo.xml`). Add the translated
  `<summary>` and `<description>` as repeated elements with `xml:lang="<tag>"` after the untagged
  English ones, and the same for `Name` / `Comment` in `es.nico.degenview.desktop` (`Comment[es]=…`).
  Release notes in `<release>` stay English unless they are written per language. Flathub's linter
  reads these; run `flatpak run org.freedesktop.appstream-glib validate` on the file and check that
  the sandbox passes the locale (`LANG`) the app's language reader looks at (`docs/flatpak.md`).
- **Docs and the README** have their own languages; see "Not done yet".

### Spanish

`assets/locales/es.po` is written for Spain: informal *tú*, infinitives on buttons and menu items,
Spain's vocabulary (*ordenador*, *Ajustes*, *pulsar*), and sentence case like the English. It is
tagged `es`, not `es-ES`, so every other Spanish region (`es-MX` → `es-419` → `es`) gets it through
CLDR's fallback chain instead of English. Trading terms Spanish-speaking traders say in English
(Long, Short, Stop, Take profit, Webhook, Pine, Footprint) stay English; the vocabulary for the rest
(Gráfico, Lista de seguimiento, Cartera, Tenencias, Posición, Repetición, Diario, …) is kept by reading
the catalog, so a new message uses the word the neighbouring ones do. Numbers keep the shared format
(see "Not done yet").

### Simplified Chinese

`assets/locales/zh.po` is written for mainland China in the register of a Mac or trading app:
informal 你, bare verbs on buttons and menu items, full-width punctuation, one space between Han
characters and Latin letters, digits or `{values}` as Apple writes them, and no 请. The catalog has one
plural form (`nplurals=1`; counts take a measure word such as 个 or 根). CLDR makes Simplified the
default script of Chinese, so the tag is `zh` and `zh-CN`, `zh-SG`, `zh-Hans` and `zh-Hans-CN` reach it
through the fallback chain, while `zh-TW`, `zh-HK`, `zh-MO` and `zh-Hant` reach the Traditional
catalog (below). The macOS bundle lists it as `zh-Hans`, which is Apple's name for it.
Traders say
Long, Short, Stop and Take profit in Chinese (做多, 做空, 止损, 止盈), so unlike Spanish they are
translated; Webhook, VWAP, TPO, Pine and MCP stay in English. Vocabulary is kept by reading the
catalog.

The font is the system's, found and read by `ui::theme::cjk` only when the language in use is
Chinese (Hiragino Sans GB on macOS, Microsoft YaHei on Windows, and on Linux the first font of
fontconfig's ranking (`fc-match -s`) that declares zh-cn, or another Chinese language, because each
distribution puts Noto Sans CJK, WenQuanYi or Droid under another name and the best match for
`:lang=zh-cn` can be a font with no Han characters; inside the Flatpak sandbox the ranking lists the
host's fonts under `/run/host/fonts`, which the app can read. Checked with the real Flatpak build on
Fedora (Noto Sans CJK) and Kali (Droid Sans Fallback only)). A machine with none of them shows the
missing-glyph box for every Han character; no font for the catalog is bundled because one with its
characters is megabytes.

**Han, kana and Hangul under any interface language.** A watchlist or script name, a label, a note
or a Japanese or Korean market is written in whatever language its author used, so these characters
draw whatever the interface is. `ui::theme::han_fallback` is an egui `FontProvider`, installed with
the fonts: egui asks it once for each character no installed font has, and it takes the first face
that has the character from the machine's fonts (`cjk::faces_for`), reads that file once for the
whole run and appends it to the fallback chain, on Inter's baseline like the Chinese interface's
font. Nothing is read until such a character is drawn; the first one costs a read of the file (20 MB
and more) and, on Linux, a run of `fc-match`. Which regional form draws a Han character is the
system's: the first of the system's languages (`service::system::language`) that is Chinese,
Japanese or Korean (Traditional for `zh-Hant`, `zh-TW`, `zh-HK`, `zh-MO` and Cantonese; Simplified
when none is). Kana ask for the Japanese faces first and Hangul for the Korean ones. The faces are
Hiragino Sans GB, Heiti TC, Hiragino Sans (Kaku Gothic) and Apple SD Gothic Neo with Arial Unicode
as the last resort on macOS; Microsoft YaHei, JhengHei, Yu Gothic and Malgun Gothic on Windows;
fontconfig's pick for `zh-cn`, `zh-tw`, `ja` and `ko` on Linux. A face serves only the characters it
has, so a missing Korean font does not leave Hangul in a Chinese font's boxes. Checked on macOS
only (a test draws Han, kana and Hangul through egui); the Windows file names and the Linux
fontconfig path are not yet looked at on a real machine. A string that mixes scripts takes each
character from the first face found for it, so which regional form its Han characters take can
depend on which script was drawn first.

The language picker lists each language by its own name whatever language is in use, so `简体中文` must
draw in an English interface, which reads no Chinese font. Its four characters are bundled as a 4 KB
subset of Noto Sans SC (`assets/fonts`), after the system's font in the chain. A test draws every
language's own name with the app's fonts.

egui centres each font's line box in the line and a Chinese font's line gap is large, so its
characters sit about 0.23 em above Inter's; the font is shifted by the difference of the two
fonts' own `ascent - height / 2` (read from their tables, `cjk::baseline_offset`), whichever Chinese
font the machine has. Han characters a person types or a provider sends (a watchlist name, a
Chinese market) draw in any interface language through the fallback above.

### Traditional Chinese

`assets/locales/zh-Hant.po` is written for Taiwan, the written standard that `zh-Hant` stands for
(`zh-TW`, `zh-HK`, `zh-MO` and `zh-Hant-*` reach it through CLDR's fallback chain; Hong Kong and Macau
readers get Taiwan's vocabulary, there is no `zh-HK` file). It has the Simplified catalog's register
(informal 你, bare verbs on buttons and menu items, one space between Han characters and Latin letters,
digits or `{values}`, one plural form) and differs in four things:

- **Punctuation.** Quotes are corner brackets 「…」 (and 『…』 inside them), never “ ”.
- **Characters.** The Ministry of Education's forms, chosen by the word and not converted one to one
  (發/髮, 後/后, 乾/幹, 裡, 著, 曆/歷, 麵…).
- **Vocabulary is Taiwan's**, as Apple's Traditional Chinese (Taiwan) macOS and Taiwan brokers write it:
  設定, 儲存, 搜尋, 資料, 檔案, 軟體, 預設, 伺服器, 使用者, 訊息, 網路, 視窗, 說明, 選單, 登入, 偵錯, 效能;
  the macOS menu bar is 檔案, 編輯, 顯示方式, 視窗, 說明, 結束.
- **The trade's terms.** Long, Short, Stop loss and Take profit are 做多, 做空, 停損 and 停利; Buy and
  Sell 買進 and 賣出; an order is 委託單 (the order book 委託簿) and a position 部位; Candles are K 線
  and Bars 美國線; Watchlist is 自選清單, Timeframe 週期, Holdings 持倉, Liquidations 強制平倉 and
  Fibonacci 費波那契. Webhook, VWAP, TPO, Pine and MCP stay in English, as in the Simplified catalog.

It was made from `zh.po`, entry by entry: each message was read against its English and its call site and
rewritten by a model under a shared glossary (the terms above are its core), then checked by
`msgfmt`, the placeholder tests and a search for characters only Simplified writes. No native speaker
has read it; ask for one before a release candidate. The Windows installer has its own message file
(`ChineseTraditional.isl`, language id `$0404`, which like the other Windows installers addresses the
reader with 您), the macOS bundle lists `zh-Hant` and the Flatpak entries have `zh_TW`. The system's
font draws it (`ui::theme::cjk` asks for the Traditional faces: Heiti TC on macOS, Microsoft JhengHei
on Windows, fontconfig's `zh-tw` pick on Linux), and the six characters of the two Chinese names in the
language picker are in the bundled subset.

### German

`assets/locales/de.po` is standard German, tagged `de` so `de-AT` and `de-CH` reach it through CLDR's
fallback chain. It addresses the reader with *du*, writes infinitives on buttons and menu items
("Chart hinzufügen") and the du imperative in hints and empty states, uses „…“ quotes and a space
before an ellipsis that follows a whole word. German traders' English stays English (Chart,
Watchlist, Long, Short, Stop-Loss, Take-Profit, Order, Trade, Broker, Replay, Webhook); the macOS
menu bar takes Apple's names (Ablage, Darstellung, Im Dock ablegen). Vocabulary is kept by reading
the catalog (Alarm, Zeiteinheit, Kerze, Balken, Preisskala, Haltepunkt, Handelsplatz). A noun keeps
its capital inside a sentence, which is why a name put into one goes through `i18n::in_sentence`
instead of `to_lowercase`. It was looked at in real windows on Linux (Fedora, GNOME), macOS (menu
bar and window) and Windows 11 on ARM64 (language switch and restart, settings pages, installer),
and has had no native speaker's review.

### Hindi

`assets/locales/hi.po` is standard Hindi of India, tagged `hi` (`hi-IN` reaches it; `hi-Latn`, romanised
Hindi, follows CLDR to English). It addresses the reader with आप, writes the polite imperative on buttons
and hints, ends full sentences with the danda, and keeps Western digits. Words traders and software users
say in English are written in Devanagari (चार्ट, वॉचलिस्ट, लॉन्ग, शॉर्ट, स्टॉप लॉस); names,
abbreviations and formats stay in Latin. The macOS menu bar takes Apple's Hindi names (फ़ाइल, संपादन,
दृश्य, विंडो, सहायता). Plural form 0 covers both 0 and 1 (`plural=(n > 1)`). It has had no native
speaker's review.

Devanagari needs text shaping (the vowel sign ि is drawn before its consonant, a virama joins
consonants), which egui does with `harfrust`; `devanagari_is_shaped_not_set_letter_by_letter` checks it.
The font is the bundled Noto Sans Devanagari (`assets/fonts`), in every interface language, so a name
typed in Hindi draws too. Text cut to a length by `char` may end inside a syllable. Hindi input methods
are unchecked.

### Polish

`assets/locales/pl.po` is standard Polish, tagged `pl` (`pl-PL` reaches it). It was first drafted with a local
language model (Bielik 11B) by a contributor and then corrected by hand: entries the draft left half in
English were rewritten. It keeps tickers, provider names and product names
such as Pine in English. Plural forms follow CLDR (`plural=(n==1 ? 0 : n%10>=2 &&
n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2)`). Holdings is *Aktywa* everywhere (*Pozycje* is reserved for Positions), and Buy and Sell are the nouns *Kupno* and *Sprzedaż* in both the order form and the transaction lists. The Windows installer uses Inno Setup's own Polish file.
It has had no native speaker's review and no pass over screens.

**Every other script.** `ui::theme::system_fallback` is the second provider: egui's own system font
lookup (`egui_system_font_provider`: CoreText, DirectWrite, fontconfig), moved onto Inter's baseline.
It draws Arabic, Hebrew, Thai, the Indic scripts and whatever else an installed font covers. Nothing
is bundled, so a machine with no font for a script (some Linux installs) shows boxes. The installed
fonts are listed once, on a thread of their own.

**Text fields.** egui's cursor code takes a row's glyphs for its characters, and its layout makes
more glyphs than characters for right-to-left text and for two-part vowel signs (Tamil, Bengali,
Devanagari among others): deleting a word at the end of such a field panicked. `ui::kit::TextEdit`
repairs the glyph list, so every field is made with it, never with `egui::TextEdit`; a test keeps it
so. Drop it once egui fixes [egui#8576](https://github.com/emilk/egui/issues/8576).

## Not done yet

- **Right-to-left languages.** Arabic, Hebrew and Persian draw with the system's font, and each word
  is shaped right, but egui has no bidirectional algorithm: the words of a phrase stand in the order
  typed (left to right), the caret and selection in such text are drawn in the wrong places, and
  layouts are not mirrored. An interface catalog in these languages waits on that. Upstream:
  [egui#8576](https://github.com/emilk/egui/issues/8576) (caret),
  [egui#8818](https://github.com/emilk/egui/pull/8818) (visual order).
- **IME.** Pinyin composition on macOS works in the symbol search (a plain `TextEdit`) and in the Pine
  editor: the preedit is drawn underlined and the committed text arrives. Windows, Linux and the other
  input methods (Japanese, Korean) are unchecked.
- **Numbers.** Prices and chart axes keep one format (`format.rs`, `model/chart/price_format.rs`);
  decimal and thousands separators (`icu_decimal`) are a decision to make with the first language that
  differs.
- **First day of the week.** The date pickers start on Monday. CLDR knows each region's first day
  (`icu_calendar`'s week information); the pickers' grids need to take it.
- **The macOS menu bar and notifications** are converted (`native_bridge.rs` retitles the menus when
  `i18n::revision()` changes; the alert agent reads the language setting through
  `host::language::Follower`). What is left in them:
  - Items AppKit adds by itself (the Window menu's list of windows, Help's search field, Services'
    entries) are in the system's language, not the app's, until the bundle declares its languages
    (see "Packaging that names languages").
  - The language on a machine whose system language changes while the app or the agent runs is read
    again only at the next start; the alert agent follows a choice made in Settings within a couple of seconds.
  - A delivery failure is stored as English text in the alert history (`delivery.error`): it is
    written once, by whichever process tried, and not translated.
- **The language of the AI assistant** and of the docs site (its own repository).
- **A bare-literal lint** like the layering test's debt lists, once most of the interface is converted:
  it would fail a literal in a widget call outside a list of files that still have them.
