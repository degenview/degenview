//! Feeds Table view: the bars this chart draws and the values its visible indicators and
//! scripts have on them.
//!
//! Built from the same `bars` the painter, the indicators and Pine read (constructed for a
//! price-based chart type, cut at the replay position), only while a table is open, and only
//! when something it shows has changed.

use super::ChartCard;
use crate::i18n::tr;
use crate::model::chart::kind::ChartType;
use crate::model::chart::table::{Extra, TableFeed, ValueKind, align_right};
use crate::model::pine::instance::VisualOrder;
use crate::model::{IndicatorConfig, IndicatorSeries};
use degenview_market_core::{DataSource, Kline};
use degenview_pine::compiler::program::VisualOutput;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Table view of this chart.
#[derive(Default)]
pub(super) struct TableState {
    /// It is open: its feed is built each frame something changes.
    pub(super) wanted: bool,
    pub(super) feed: Option<Arc<TableFeed>>,
    /// Fingerprint of what `feed` was built from.
    stamp: u64,
}

impl ChartCard {
    /// Whether the workspace has a table open on this chart. Closing it drops the feed.
    pub fn set_table_wanted(&mut self, wanted: bool) {
        self.table.wanted = wanted;
        if !wanted {
            self.table.feed = None;
            self.table.stamp = 0;
        }
    }

    /// What the table shows, as of the last frame.
    pub fn table_feed(&self) -> Option<Arc<TableFeed>> {
        self.table.feed.clone()
    }

    pub(super) fn feed_table(
        &mut self,
        bars: &[Kline],
        chart_type: ChartType,
        line: bool,
        (symbol, source): (&str, DataSource),
        indicators: &IndicatorConfig,
        outputs: &[(Arc<VisualOutput>, VisualOrder, u64)],
    ) {
        if !self.table.wanted {
            return;
        }
        let drawn = indicators.drawn();
        let stamp = stamp(bars, chart_type, &drawn, outputs);
        if stamp == self.table.stamp && self.table.feed.is_some() {
            return;
        }
        let mut extras = Vec::new();
        let series = IndicatorSeries::compute(bars, &drawn);
        if drawn.show_ema {
            extras.push(Extra {
                title: format!("EMA {}", drawn.ema_period),
                kind: ValueKind::Price,
                values: series.ema.clone(),
            });
        }
        if let Some(bands) = &series.bollinger {
            for (title, values) in [
                (tr!("Bollinger upper"), &bands.upper),
                (tr!("Bollinger basis"), &bands.middle),
                (tr!("Bollinger lower"), &bands.lower),
            ] {
                extras.push(Extra {
                    title: title.to_owned(),
                    kind: ValueKind::Price,
                    values: values.clone(),
                });
            }
        }
        if drawn.show_trend_flips {
            extras.push(Extra {
                title: tr!("Supertrend flip").to_owned(),
                kind: ValueKind::Flip,
                values: series
                    .trend_flips
                    .iter()
                    .map(|flip| flip.map(|bullish| if bullish { 1.0 } else { -1.0 }))
                    .collect(),
            });
        }
        // The scripts the chart draws, a column per plot.
        for (output, _, instance_id) in outputs {
            let name = self
                .instances
                .iter()
                .find(|instance| instance.id == *instance_id)
                .map_or(tr!("Script"), |instance| instance.name.as_str());
            for plot in output.plots.iter().filter(|plot| plot.display != 0) {
                let title = match &plot.title {
                    Some(title) if !title.is_empty() => {
                        tr!("{script}: {plot}", script = name, plot = title)
                    }
                    _ => tr!(
                        "{script}: plot {number}",
                        script = name,
                        number = plot.id + 1
                    ),
                };
                extras.push(Extra {
                    title,
                    kind: if output.on_price_scale() || line {
                        ValueKind::Price
                    } else {
                        ValueKind::Plain
                    },
                    values: align_right(&plot.values, bars.len()),
                });
            }
        }
        self.table.stamp = stamp;
        self.table.feed = Some(Arc::new(TableFeed {
            bars_label: crate::model::labels::chart_type(chart_type).to_owned(),
            ohlc: !line,
            volume: self.has_volume(source),
            seconds: self.shows_seconds(),
            timeframe: self.timeframe,
            grid: self.grid(symbol, source),
            bars: bars.to_vec(),
            extras,
        }));
    }
}

/// A fingerprint of what the table shows: the bars' ends, the indicators and each script run.
fn stamp(
    bars: &[Kline],
    chart_type: ChartType,
    indicators: &IndicatorConfig,
    outputs: &[(Arc<VisualOutput>, VisualOrder, u64)],
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bars.len().hash(&mut hasher);
    if let Some(last) = bars.last() {
        last.open_time.hash(&mut hasher);
        for value in [last.open, last.high, last.low, last.close, last.volume] {
            value.to_bits().hash(&mut hasher);
        }
    }
    if let Some(first) = bars.first() {
        first.open_time.hash(&mut hasher);
    }
    std::mem::discriminant(&chart_type).hash(&mut hasher);
    format!("{indicators:?}").hash(&mut hasher);
    for (output, _, id) in outputs {
        id.hash(&mut hasher);
        Arc::as_ptr(output).hash(&mut hasher);
    }
    hasher.finish().max(1)
}
