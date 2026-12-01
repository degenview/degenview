fixed: Pine scripts that put a collection inside another collection (`array<array<float>>`, `array[]`) or use a reserved word as a name (`range`, `text`, `struct`, ...) now report the compile error TradingView reports, instead of running.
fixed: A decimal Pine history offset such as `close[1.5]` now reads the same bar as on TradingView (`close[1]`) instead of giving no value.
