# Liquidation Heatmap Pools (community Pine v6 script)

A community-contributed script for DegenView. Pine v6, one file, no external libraries. It is not bundled with the app.

## What it does
- Estimates where leveraged positions would be liquidated. Each candle spawns long/short positions from volume x close, spread over 3/5/10/25/50/100x pools. A level fades with time and is cleared when price touches it.
- Draws hatch columns (blue thin, amber medium, red thick), a right-hand profile, cumulative curves, Up/Down key lines and a table.
- Optional real layer: Hyperliquid open positions you push into four text-box inputs (inD1..inD4, 480 characters each). Real clusters show as a second profile lane plus dashed lines. A "Real data age" row turns orange after 2 h and red after 6 h, so stale data is never mistaken for fresh data.

## Honest limits
- The model is an estimate from candles and volume, not exchange data. In one 8-hour test on OKX liquidations it showed modest skill for where long liquidations cluster. That is not proof of anything else, and it does not prove that anyone hunts these levels.
- Pine cannot call web APIs. The real layer only refreshes when something pushes the inputs (I do it hourly through the DegenView MCP update_pine_instance call).
- Hyperliquid is one venue, about 50% of its own BTC open interest and a small slice of global open interest.

## Files
liquidation_heatmap_pools.pine (v11.2), market_cap.pine (side script: price x supply), annotated-guide.png (annotated screenshot of the chart).

![Annotated guide](annotated-guide.png)
