fixed: A Pine `var x = for ...` (or `while`) now runs only until its first full pass, as on TradingView.
fixed: A Pine bool with no value (from an `if` or loop, past history, a new array, a missing map key or an unset field) is now `false`, as on TradingView, instead of `na`.
fixed: Pine `ta.change` of a bool now says whether it changed, instead of always giving `na`.
