# Corpus and reports

Original scripts and indicators used by the clean-room MQL5 engine tests. Community scripts are
never committed; set `MQL_CORPUS_DIR=/path/to/scripts` to make the env-gated test
`community_corpus_env_scans_without_panics` parse, check and lower every `.mq5` under that folder
with `Limits::SMALL` (any panic fails the suite).

## Report (2026-12-23)

| Suite | Result |
| --- | --- |
| `corpus/valid/*.mq5` (original) | 4/4 parse + check + lower; indicators run in `tests/corpus_run.rs` |
| MetaEditor compile conformance (48 scripts) | accept/reject, semantic first-error lines and warning lines agree (`tests/conformance.rs`) |
| Stage 3 runtime oracle fixtures | 6/6 test groups pass (`tests/oracle_runtime.rs`) |
| Stage 4 indicator fixtures | EURUSD H1 (200 bars) and GBPUSD H4 (150 bars) original `SmaSample` match MT5; built-in indicator handle fixture matches MT5 for MA/RSI/ATR/StdDev/Momentum/CCI/Bands/MACD/Stochastic/ADX/OBV/Volumes (`tests/indicator.rs`) |
| Stage 5 neutral chart state | 4/4 tests (`tests/chart_objects.rs`) |
| Fuzz/property smoke | parse/check/lower never panics on arbitrary/token-soup/structured mutations (`tests/fuzz.rs`) |
| Stage 7 hardening | 4/4 bounds, memory/instruction limits and deterministic 500-bar indicator run (`tests/hardening.rs`) |

Known gaps and untested behaviours are in `../docs/known-differences.md`. The test suite runs
without MetaTrader; oracle fixtures live under `../oracle/measurements/`.
