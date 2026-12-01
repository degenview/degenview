new: Pine scripts can use a `for` or `while` loop as a value (`x = for ...`), as on TradingView.
fixed: A Pine `if`, loop or function whose last line gives no value now gives `na`, as on TradingView, instead of the value of an earlier line.
fixed: A Pine script with a value alone on a line inside a block compiles, as on TradingView, instead of reporting an invalid statement.
