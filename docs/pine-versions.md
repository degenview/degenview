# Pine Script versions

DegenView runs Pine Script v5 and v6 with one compiler and one runtime. v6 is what new scripts are
written in. A v5 script runs as v5: nothing is converted behind the author's back.

## Detection

`language::annotation` (in `degenview-pine`) reads `//@version=N` as TradingView does: a comment on a line of its
own, anywhere in the script, blanks allowed around its parts, nothing after the number, the first
one counts. `05` is 5.

| Source | Result |
| --- | --- |
| `//@version=5`, `//@version=6` | That version |
| No annotation, or a malformed one | TradingView reads version 1, which DegenView does not run: `PINE0001` |
| `//@version=4` and older, `7` and newer | Not supported: `PINE0002` |

Editor tools use `LanguageVersion::of_source`, which assumes v6 while the annotation is missing or
half typed. The version is part of the program, so it follows the text: changing the annotation
recompiles with the other rules, and caches keyed by the source hash (`COMPILER_VERSION` for what
the compiler itself changed) never mix the two. Scripts of different versions run side by side. An
imported library keeps its own version, and the runtime switches rules while its code runs.

## Architecture

A difference is stated once in `crates/pine/src/language/` and applied in one of three places. Nothing else
compares version numbers without a reason written beside it.

| File | Holds | Read by |
| --- | --- | --- |
| `rules.rs` | `Rules`: one field per behaviour that differs | checks, and the runtime where a value differs |
| `availability.rs` | Names and parameters one version has and the other lacks | `check/language_rules.rs`, editor completion and signature help |
| `lower.rs` | `Sites` the type checker found, written into the syntax tree once | the interpreter, which then treats every program alike |
| `convert.rs` | Convert to v6 | Pine Studio |

The version also reaches the lexer (v5 line wrapping, `once`, multiline strings).

## What differs

**TV** = measured on TradingView (2026-12-10, through its compiler and runtime). **Docs** = only
TradingView's manual or migration guide says it, not measured.

### Language

| Behaviour | v5 | v6 | Source |
| --- | --- | --- | --- |
| `bool` with nothing to give | `na` | `false` | TV |
| Comparison with `na` | `na` | `false` | TV |
| `== na` | allowed, gives `na` | `CE10187` | TV |
| `na()`, `nz()`, `fixnan()` of a bool | allowed | compile error | TV |
| Number where a bool is wanted | cast, with a warning (`na` stays `na`, 0 is false) | compile error | TV |
| `and` / `or` | both operands always run | right side only when needed | TV |
| `const int / const int` | int, cut toward zero | float | TV |
| `for` end | read once | read before every pass | TV |
| `array.get/set/insert/remove` with a negative index | error | counts from the end | TV |
| `timeframe.period` | `"D"`, `"W"`, `"M"` | `"1D"`, `"1W"`, `"1M"` | TV |
| `object.field[n]` | the field's past values | `CE10290` | TV |
| History of a literal or built-in constant | allowed | `CE10167` | TV |
| The same argument twice | warning, the first counts | `CE10072` | TV |
| `na` for a style, location or size argument | allowed | `CE10123` / `CE10139` | TV |
| `linewidth < 1` | warning | `CE10040` | TV |
| Integer text size | error, `size.*` only | allowed | TV |
| `plot(offset = series)` | warning | error | TV |
| `request.*()` with series symbols, or in a local scope | needs `dynamic_requests = true` | on unless `dynamic_requests = false` | TV |
| Variable reassigned at script level | keeps its qualifier | a `var` becomes series | TV |
| Wrapped line indented by a multiple of four | syntax error | allowed | TV |
| `once`, `"""` strings, `export const` | not available | available | Docs |

### Built-ins

| Behaviour | v5 | v6 | Source |
| --- | --- | --- | --- |
| Names in `availability::SINCE_V6` (`bid`, `ask`, `ta.rci`, footprints, …) | undeclared (`CE10272`) | available | TV (sample), reference manuals |
| `PARAMETERS_SINCE_V6` (`plot(linestyle=)`, `text_formatting`, `input.*(active=)`, …) | `CE10120` | available | Reference manuals |
| `when` on order functions | works, deprecation warning | removed | TV |
| `transp` on plot functions, `fill`, `bgcolor` | works on constant opaque colours, ignored on colours worked out at run time | removed | TV |
| `color.red`, `color.teal`, `color.yellow` | `#FF5252`, `#00897B`, `#FFEB3B` | `#F23645`, `#089981`, `#FDD835` | TV |
| `label.new()` default text colour | black | white | Docs |

`request.*()` calls keep their own state per symbol and timeframe, so one call in a loop reads each
series it names.

### Strategies

| Behaviour | v5 | v6 | Source |
| --- | --- | --- | --- |
| Default `margin_long` / `margin_short` | 0 (unlimited) | 100 | TV |
| Order beyond the funds | filled | refused whole, at the signal bar's close or at the fill price; commission not counted | TV |
| Margin call | none at margin 0 | checked at the open and the bar's adverse extreme; closes four times the shortfall | TV |
| `percent_of_equity` size | equity × pct / (price × (1 + commission)), price = signal close or order price | same | TV (v6) |
| `strategy.exit` with `limit` and `profit` (or `stop` and `loss`) | the price | the level reached first; a distance of 0 counts | TV |
| More than 9000 trades | runtime error `PINE4045` | oldest trimmed: `strategy.closedtrades` still counts them, their fields read `na`, `first_index` says where the rest begin | TV; the number is the manual's |

Margin and sizing apply to v5 scripts that ask for margin, too.

The account the probes ran on stopped at 3000 trades, in both versions. The manual says 9000 and
names no other figure (outside Deep Backtesting), so DegenView uses 9000.

## Convert to v6

File ▸ Convert to v6… (v5 scripts only) shows what needs a look, then replaces the text in one undo
step. `language::convert` edits the script's own text from its syntax tree and the types, so comments
and layout stay. The result is compiled as v6, and what still does not compile is listed.

It rewrites what TradingView's converter rewrites (measured through its endpoint, 2026-12-10): the
version, `int()` around integer divisions, `bool()` around numbers used as bools, `nz()` of bools,
`na` bools to `false`, literal history, duplicate arguments, `transp`, `linewidth`, and `when` into
an `if`. Two differences on purpose:

- Duplicate arguments: the first is kept, which is the one v5 ran. TradingView's converter keeps the
  last.
- TradingView also reformats (single quotes, `by 1` on loops). DegenView does not.

It does not promise the same results. Behaviour it cannot rewrite is reported by line: the margin
default, `strategy.exit` level pairs, lazy `and`/`or` around stateful calls, a loop end changed by
its body, `timeframe.period` comparisons, colour shades and label text colour.

## Known gaps

- v5 passes a reassigned value to a `simple` parameter and keeps the value it first had. DegenView
  accepts the call and does not latch the value.
- Series values where TradingView wants `simple` (such as `ta.ema` lengths) are not refused.
- Order quantities are not truncated to the symbol's smallest contract. TradingView trades whole
  shares of a stock.
- Fill prices are not rounded to the tick as TradingView's are.
- The strategy report keeps every trade past 9000.
- TradingView's limit on unique `request.*()` calls is not enforced.
- Not measured: `cash_per_order` sizing with margin.
- Trailing stops are not supported in either version.

## Testing

`crates/pine/src/tests/versions.rs` compiles and runs the same behaviour under both versions, including
backtests and the converter (a converted script must trade as the original). The corpus
(`--features corpus`) holds v6 scripts.

To check a behaviour on TradingView: write the smallest script, end it with `runtime.error()` naming
the values (in a strategy, on a fixed `bar_index`), add it to a chart and read the error. Run it once
with each `//@version`. A compile error is read the same way.

## Adding a version

1. A variant of `LanguageVersion`, and `LATEST` if new scripts should use it.
2. Its `Rules`; a new difference gets a new field, set for every version.
3. Its names and parameters in `availability` (an ordered comparison, `version >= V6`, keeps working).
4. What `lower` must write, if the types decide it.
5. Tests in `tests/versions.rs`, and the tables above.
