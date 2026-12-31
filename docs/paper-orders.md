# Paper orders: sizes, exits and the lines on the chart

How an order on the paper account is sized, how its take profits and stop losses work, and how the
order sheet and the chart share one draft. The order sheet itself, which every venue uses, is in
[Live trading](broker-trading.md).

## Where things are

| Part | File |
| --- | --- |
| Exit levels on an order, their fitting to a new size | `model/paper/exits.rs` |
| Arming, moving and pairing exits | `model/paper/engine.rs` (`arm_exits`, `set_order_exit`, `protect_position`) |
| Ways to type a size | `trading/sizing.rs` |
| Ways to type an exit, levels, protected size, reward / risk | `trading/exits.rs` |
| The draft and its working out | `trading/draft.rs` (`TradeDraft::resolve`) |
| The size field, the Exits section, the converting field | `ui/trade/order_sheet/{size,exits}.rs`, `ui/trade/convert_field.rs` |
| Lines, handles and zones on the chart | `ui/paper/chart_exits.rs` |
| The draft as the chart draws it, and drags back into it | `ui/trade/order_sheet/chart_draft.rs` |

## Exits belong to the order until it fills

`PaperOrder.exits` holds the levels of an entry order, each a quantity with a take profit, a stop
loss or both. When the entry fills, `arm_exits` turns every level into its own pair of orders; the
two of a pair cancel each other, other levels are left alone. An order that waits (a limit, a stop,
a market order before the open) is saved with its levels, so they survive a restart.

* Together the levels never close more than the order. Changing the order's size keeps each level's
  share (`fit_levels`); a part left open stays open.
* An exit must lie on its own side of the price the order names, and an order cannot be moved past
  its own exits.
* `protect_position` gives an open position an exit it does not have. Where the opposite exit stands
  alone the two become a pair.

The MCP tools still take one take profit and one stop loss, which become one level for the whole
order.

## Typing sizes and exits

The order is always sent in units and prices (`size_text`, `ExitEntry::price_text`). What is typed in
another way is kept beside them and worked out again every frame, against the account and the price as
they are then: a size of 9 % of the balance changes its units as the price moves.

| Size | Comes to |
| --- | --- |
| Units | itself |
| Margin | value ÷ leverage |
| % of balance | that margin as a part of the balance |
| Risk | what is lost when every stop loss is hit |
| Risk, % of balance | that loss as a part of the balance |

* Sizes round down to the market's increment, and the figures beside the field are the ones of the
  rounded size.
* A size by risk needs stops that cover the whole order. Until then there is no size, and the field
  says why. While it is used, a stop cannot be typed as an amount (the two would define each other):
  switching to it turns such a stop into a price, and levels into percentages.
* Balance is the account's balance, not its equity or what is available.
* Ticks are offered only where the market's tick is known (`trading::price::is_tick`).
* Commission and slippage are not part of the risk.

A venue offers this by answering `TradingBackend::sizing`. Only paper does: an order of real money
would change its own size between the check and the send. Brokers keep units and the spend switch.

## On the chart

The draft is drawn on the focused chart while the order sheet is open on paper and "Show trading on
charts" is on; never during a replay and never in a snapshot. TP and SL handles at its pill set an
exit: a click puts it one percent away, a drag puts it where it is let go, and the sheet follows as it
moves. An order that waits shows its exits as lines of their own; it and an open position show the
handles of a missing exit while the pointer is at their pill. Those are sent when the drag ends.
Escape puts any of them back.
