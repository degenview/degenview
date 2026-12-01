new: Pine scripts can use a `for` or `while` loop as a value (`x = for ...`), as on TradingView.
fixed: A Pine `if`, loop or function whose last line gives no value now gives `na`, as on TradingView, instead of the value of an earlier line.
fixed: Pine `map.put` now gives the key's previous value, and `matrix.remove_row` and `matrix.remove_col` the removed elements, as on TradingView, instead of nothing.
fixed: A Pine script with a value alone on a line inside a block compiles, as on TradingView, instead of reporting an invalid statement.
