fixed: A Pine `var x = for ...` (or `while`) now runs only until its first full pass, as on TradingView.
fixed: A Pine bool read from past history, a new array or matrix, a missing map key or an unset field with no value is now `false`, as on TradingView, instead of `na`.
fixed: Pine `ta.change` of a bool now says whether it changed, instead of always giving `na`.
