//! The per-chart state a saved layout restores. Lives in `model/` (not `workspace/mod.rs`) so the
//! `SavedView` model can reference it without depending on the workspace.

use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::chart::viewport::SavedViewport;
use crate::model::drawings::market::MarketDrawings;
use crate::model::overlay::OverlayList;
use crate::model::pine::bundled;
use crate::model::pine::instance::PineInstance;
use crate::model::portfolio::card::PortfolioCard;
use crate::model::{ChartAppearance, IndicatorConfig};
use degenview_market_core::DataSource;
use degenview_market_core::market::session::SessionMode;
use serde::{Deserialize, Serialize};

/// `true` when `value` is `true`: used to serialize `price_autoscale` only when turned off.
fn is_true(value: &bool) -> bool {
    *value
}

/// The default for `price_autoscale`: autoscale is on.
fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PersistedChart {
    pub id: u64,
    pub symbol: String,
    pub source: DataSource,
    /// The chart's own timeframe, set while the layout's timeframes are unlinked; `None` follows
    /// the layout's. Left out of the row then, as older builds write it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeframe: Option<degenview_market_core::Timeframe>,
    /// The log switch of builds before the four scale modes. Still written (it is
    /// `scale_mode == Logarithmic`) so such a build opens the layout a newer one saved; read only
    /// when `scale_mode` is missing, i.e. a row an older build wrote.
    #[serde(default)]
    pub log_scale: bool,
    /// The price-scale mode; `None` in a row written before the modes existed.
    #[serde(default)]
    pub scale_mode: Option<PriceScaleMode>,
    /// Whether prices grow downward on the price scale. Written only when set, so a chart that
    /// never inverted its scale saves the row it always did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scale_inverted: bool,
    /// Whether the price axis automatically fits the data to the screen (TradingView's "Auto").
    /// Defaults to `true`; written only when turned off, so an old row without the key opens
    /// autoscale on.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub price_autoscale: bool,
    pub y_zoom: f64,
    pub indicators: IndicatorConfig,
    #[serde(default)]
    pub appearance: ChartAppearance,
    /// Everything drawn on the chart, per market, decoded one by one: a drawing this version
    /// cannot read is kept, not fatal to the chart. A drawing that names no market is dropped.
    #[serde(default)]
    pub drawings: MarketDrawings,
    /// The Pine scripts applied to the chart, in order; old rows decode as none.
    #[serde(default)]
    pub pine_instances: Vec<PineInstance>,
    /// The scroll-zoom candle count at save time; old rows decode as `0` (auto).
    #[serde(default)]
    pub candle_count: i64,
    /// Where the chart was scrolled and a price range placed by hand; old rows decode as the
    /// newest bars on autoscale.
    #[serde(default)]
    pub viewport: SavedViewport,
    /// An optional title shown instead of the provider id (prediction events and DEX pairs).
    #[serde(default)]
    pub title: Option<String>,
    /// Prediction markets: the choices drawn together as lines; empty for a single market.
    #[serde(default)]
    pub pm_series: Vec<degenview_market_core::PmSeries>,
    /// Provider artwork retained so a chart added to a watchlist keeps its image.
    #[serde(default)]
    pub image_url: Option<String>,
    /// A portfolio card (`symbol` is its key and `source` a placeholder); `None` for a market.
    #[serde(default)]
    pub card: Option<PortfolioCard>,
    /// Markets compared on this chart, in visual order. Left out of the row while empty, so a
    /// layout that uses none is byte-for-byte what an older build writes and syncs.
    #[serde(default, skip_serializing_if = "OverlayList::is_empty")]
    pub overlays: OverlayList,
    /// The hours an intraday stock chart shows. Left out of the row while they are the regular
    /// session's, as older builds write it.
    #[serde(default, skip_serializing_if = "SessionMode::is_regular")]
    pub session: SessionMode,
    /// The indicator legend's rows are folded away. Left out of the row while they are not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legend_collapsed: bool,
}

impl PersistedChart {
    /// The chart's price-scale mode: the explicit one, else what the old log switch meant.
    pub fn price_scale_mode(&self) -> PriceScaleMode {
        self.scale_mode
            .unwrap_or_else(|| PriceScaleMode::from_log_flag(self.log_scale))
    }

    /// The indicators and scripts a chart opened from this row has (waiting, on a source that takes
    /// none), with what older builds wrote brought up to date: an RSI kept as a flag of the
    /// built-in indicators (drawn as a band of the price plot) as the bundled RSI, hidden if
    /// its eye was off. A chart that already has the bundled one (another build wrote the flag
    /// back) keeps just that.
    pub fn opened_studies(&self) -> (IndicatorConfig, Vec<PineInstance>) {
        let mut indicators = self.indicators;
        let mut scripts = self.pine_instances.clone();
        if let Some(hidden) = indicators.take_legacy_rsi()
            && let Some(rsi) = bundled::find("rsi")
        {
            let script_id = bundled::script_id(rsi);
            if !scripts
                .iter()
                .any(|instance| instance.script_id.as_deref() == Some(script_id.as_str()))
            {
                let id = scripts
                    .iter()
                    .map(|instance| instance.id)
                    .max()
                    .unwrap_or(0)
                    + 1;
                let mut instance =
                    PineInstance::new(id, Some(script_id), rsi.name.text(), rsi.source);
                instance.visible = !hidden;
                scripts.push(instance);
            }
        }
        (indicators, scripts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart() -> PersistedChart {
        PersistedChart {
            session: Default::default(),
            timeframe: None,
            id: 1,
            symbol: "BTCUSDT".into(),
            source: DataSource::Binance,
            log_scale: false,
            scale_mode: None,
            scale_inverted: false,
            price_autoscale: true,
            y_zoom: 1.0,
            indicators: IndicatorConfig::default(),
            appearance: ChartAppearance::default(),
            drawings: MarketDrawings::default(),
            pine_instances: Vec::new(),
            candle_count: 0,
            viewport: SavedViewport::default(),
            title: None,
            pm_series: Vec::new(),
            image_url: None,
            card: None,
            overlays: Default::default(),
            legend_collapsed: false,
        }
    }

    #[test]
    fn a_card_chart_round_trips_and_an_old_row_has_none() {
        use crate::model::portfolio::card::{CardKind, PortfolioCard};
        let mut saved = chart();
        saved.card = Some(PortfolioCard::new(CardKind::Allocation, Some(2)));
        let encoded = serde_json::to_string(&saved).unwrap();
        let decoded: PersistedChart = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, saved);

        let mut row = serde_json::to_value(chart()).unwrap();
        row.as_object_mut().unwrap().remove("card");
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.card, None);
    }

    #[test]
    fn an_inverted_scale_is_saved_only_when_set_and_an_old_row_is_upright() {
        let upright = serde_json::to_value(chart()).unwrap();
        assert!(
            upright.get("scale_inverted").is_none(),
            "a chart that never inverted its scale saves the row it always did"
        );
        let mut saved = chart();
        saved.scale_inverted = true;
        let row = serde_json::to_value(&saved).unwrap();
        assert_eq!(row["scale_inverted"], true);
        let decoded: PersistedChart = serde_json::from_value(row).unwrap();
        assert!(decoded.scale_inverted);
        let restored: PersistedChart = serde_json::from_value(upright).unwrap();
        assert!(!restored.scale_inverted);
    }

    #[test]
    fn price_autoscale_round_trips_and_is_written_only_when_off() {
        // On (the default) is written out explicitly on a round trip...
        let mut saved = chart();
        saved.price_autoscale = true;
        let encoded = serde_json::to_string(&saved).unwrap();
        let decoded: PersistedChart = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.price_autoscale);
        // ...but the row omits the key only when it matches the default? No: `is_true` skips
        // serialisation when `true`, so an on chart omits the key, and an off chart keeps it.
        let row = serde_json::to_value(&saved).unwrap();
        assert!(
            row.get("price_autoscale").is_none(),
            "autoscale on omits the key"
        );

        let mut off = chart();
        off.price_autoscale = false;
        let row = serde_json::to_value(&off).unwrap();
        assert_eq!(row["price_autoscale"], false);
        let decoded: PersistedChart = serde_json::from_value(row).unwrap();
        assert!(!decoded.price_autoscale);
    }

    #[test]
    fn a_row_without_price_autoscale_opens_autoscale_on() {
        let mut row = serde_json::to_value(chart()).unwrap();
        row.as_object_mut().unwrap().remove("price_autoscale");
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert!(restored.price_autoscale);
    }

    fn row_with(log_scale: Option<bool>, scale_mode: Option<&str>) -> PersistedChart {
        let mut row = serde_json::to_value(chart()).unwrap();
        let object = row.as_object_mut().unwrap();
        object.remove("log_scale");
        object.remove("scale_mode");
        if let Some(log) = log_scale {
            object.insert("log_scale".into(), log.into());
        }
        if let Some(mode) = scale_mode {
            object.insert("scale_mode".into(), mode.into());
        }
        serde_json::from_value(row).unwrap()
    }

    #[test]
    fn a_row_from_before_the_scale_modes_keeps_the_log_switch_it_had() {
        assert_eq!(
            row_with(Some(true), None).price_scale_mode(),
            PriceScaleMode::Logarithmic
        );
        assert_eq!(
            row_with(Some(false), None).price_scale_mode(),
            PriceScaleMode::Regular
        );
        // Neither key at all, or a row with only a mode, still opens.
        assert_eq!(
            row_with(None, None).price_scale_mode(),
            PriceScaleMode::Regular
        );
        assert_eq!(
            row_with(None, Some("percent")).price_scale_mode(),
            PriceScaleMode::Percent
        );
    }

    #[test]
    fn an_explicit_mode_wins_over_the_old_switch_and_an_unknown_one_is_regular() {
        assert_eq!(
            row_with(Some(true), Some("indexed_to_100")).price_scale_mode(),
            PriceScaleMode::IndexedTo100
        );
        assert_eq!(
            row_with(Some(false), Some("logarithmic")).price_scale_mode(),
            PriceScaleMode::Logarithmic
        );
        // A newer build's mode this one does not know opens as Regular, never failing the row.
        assert_eq!(
            row_with(Some(true), Some("inverted_percent")).price_scale_mode(),
            PriceScaleMode::Regular
        );
    }

    #[test]
    fn a_saved_chart_writes_the_mode_and_the_switch_an_older_build_reads() {
        let mut saved = chart();
        saved.scale_mode = Some(PriceScaleMode::Logarithmic);
        saved.log_scale = true;
        let json = serde_json::to_value(&saved).unwrap();
        assert_eq!(json["scale_mode"], "logarithmic");
        assert_eq!(json["log_scale"], true);
        let back: PersistedChart = serde_json::from_value(json).unwrap();
        assert_eq!(back, saved);
    }

    #[test]
    fn a_scrolled_chart_keeps_its_place_and_an_old_row_follows_the_newest_bar() {
        use crate::model::chart::viewport::PriceRange;
        let mut saved = chart();
        saved.viewport = SavedViewport {
            margin_folded: true,
            right_offset: -12.5,
            price_range: Some(PriceRange::new(60_000.0, 70_000.0)),
        };
        let decoded: PersistedChart =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(decoded, saved);

        let mut row = serde_json::to_value(chart()).unwrap();
        row.as_object_mut().unwrap().remove("viewport");
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.viewport, SavedViewport::default());
    }

    fn anchors() -> Vec<crate::model::Anchor> {
        (0..7)
            .map(|index| crate::model::Anchor {
                time_ms: index * 60_000,
                price: 100.0 + index as f64 * 3.5,
            })
            .collect()
    }

    /// One drawing of every tool, as a chart would save them.
    fn every_drawing() -> Vec<crate::model::Drawing> {
        use crate::model::{Drawing, Placement, Tool};
        let anchors = anchors();
        Tool::GROUPED
            .iter()
            .enumerate()
            .map(|(index, tool)| {
                let count = match tool.spec().placement {
                    Placement::Points(count) => usize::from(count),
                    Placement::Single => 1,
                    _ => 3,
                };
                let mut drawing = Drawing::sample(
                    *tool,
                    index as u64 + 1,
                    &anchors[..count],
                    tool.default_style(),
                )
                .expect("builds");
                drawing.set_text("note");
                drawing
            })
            .chain([
                {
                    let mut locked = Drawing::build(
                        Tool::TrendLine,
                        90,
                        &anchors[..2],
                        Tool::TrendLine.default_style(),
                    )
                    .expect("builds");
                    locked.set_locked(true);
                    locked
                },
                {
                    let mut hidden = Drawing::build(
                        Tool::FibRetracement,
                        91,
                        &anchors[1..3],
                        Tool::FibRetracement.default_style(),
                    )
                    .expect("builds");
                    hidden.set_hidden(true);
                    hidden.set_visibility(
                        crate::model::Visibility::ALL
                            .with_row(crate::model::VisibilityRow::Weeks, false),
                    );
                    hidden
                },
            ])
            .collect()
    }

    const BTC: &str = "BINANCE:BTCUSDT";

    #[test]
    fn drawings_saved_before_they_had_a_market_are_dropped_not_given_one() {
        let mut row = serde_json::to_value(chart()).unwrap();
        row["drawings"] = serde_json::json!([
            {"TrendLine": {"id": 1, "a": {"time_ms": 0, "price": 1.0}, "b": {"time_ms": 60000, "price": 2.0}, "locked": false}}
        ]);
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.drawings.count(), 0);
    }

    #[test]
    fn every_drawing_survives_a_save_and_reopen() {
        let mut saved = chart();
        saved.drawings.put(BTC, every_drawing());
        assert!(saved.drawings.count() > 16);
        let restored: PersistedChart =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);
        // Locked, hidden and per-timeframe visibility came back as saved.
        assert!(restored.drawings.all().any(crate::model::Drawing::locked));
        assert!(restored.drawings.all().any(crate::model::Drawing::hidden));
    }

    #[test]
    fn a_row_saved_by_a_version_without_drawing_styles_still_opens() {
        // The exact drawings the previous version wrote, in a chart row.
        let mut row = serde_json::to_value(chart()).unwrap();
        row["drawings"] = serde_json::json!([
            {"TrendLine": {"market": BTC, "id": 1, "a": {"time_ms": 0, "price": 1.0}, "b": {"time_ms": 60000, "price": 2.0}, "locked": false}},
            {"Brush": {"market": BTC, "id": 2, "points": [{"time_ms": 0, "price": 1.0}, {"time_ms": 1000, "price": 1.5}], "width": 2.0, "locked": true}},
            {"Ruler": {"market": BTC, "id": 3, "a": {"time_ms": 0, "price": 1.0}, "b": {"time_ms": 60000, "price": 2.0}}}
        ]);
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.drawings.count(), 3);
        assert!(restored.drawings.get(BTC)[1].locked());
        assert!(
            restored
                .drawings
                .all()
                .all(|d| !d.hidden() && d.visibility().is_all())
        );
        // And a chart row with no drawings field at all reads as none.
        let mut bare = serde_json::to_value(chart()).unwrap();
        bare.as_object_mut().unwrap().remove("drawings");
        let none: PersistedChart = serde_json::from_value(bare).unwrap();
        assert_eq!(none.drawings.count(), 0);
    }

    #[test]
    fn a_drawing_this_version_cannot_read_neither_costs_the_chart_nor_is_lost() {
        let mut row = serde_json::to_value(chart()).unwrap();
        let future = serde_json::json!({"Shape": {"id": 8, "market": BTC, "geometry": {"hologram": {"depth": 3}}}});
        let mut known = serde_json::to_value(&every_drawing()[0]).unwrap();
        known
            .as_object_mut()
            .and_then(|variant| variant.values_mut().next())
            .and_then(serde_json::Value::as_object_mut)
            .unwrap()
            .insert("market".into(), BTC.into());
        row["drawings"] = serde_json::json!([known.clone(), future.clone(), "garbage"]);
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        // The chart opens with the drawing it can read; the unreadable one rides along untouched,
        // and what names no market is gone.
        assert_eq!(restored.drawings.count(), 2);
        assert!(restored.drawings.get(BTC)[0].tool().is_some());
        assert!(restored.drawings.get(BTC)[1].tool().is_none());
        let resaved = serde_json::to_value(&restored).unwrap();
        assert_eq!(resaved["drawings"][1], future);
        assert_eq!(resaved["drawings"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn invalid_geometry_is_kept_but_never_reaches_the_renderer() {
        let mut row = serde_json::to_value(chart()).unwrap();
        // A path with no points and a rectangle whose price is not a number.
        row["drawings"] = serde_json::json!([
            {"Shape": {"id": 1, "market": BTC, "geometry": {"path": {"points": []}}}},
            {"Shape": {"id": 2, "market": BTC, "geometry": {"rectangle": {"a": {"time_ms": 0, "price": null}, "b": {"time_ms": 1, "price": 2.0}}}}}
        ]);
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.drawings.count(), 2);
        assert!(restored.drawings.all().all(|d| d.tool().is_none()));
    }

    #[test]
    fn old_chart_without_appearance_uses_swift_defaults() {
        let mut row = serde_json::to_value(chart()).unwrap();
        row.as_object_mut().unwrap().remove("appearance");
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.appearance, ChartAppearance::default());
    }

    #[test]
    fn the_chart_type_and_its_settings_survive_a_save() {
        use crate::model::chart::kind::{ChartType, SizeMethod};
        let mut saved = chart();
        saved.appearance.style.chart_type = ChartType::Renko;
        saved.appearance.style.renko.size.method = SizeMethod::Traditional;
        saved.appearance.style.renko.size.amount = 10.0;
        saved.appearance.style.candles.up_body = Some([9, 8, 7, 255]);
        let restored: PersistedChart =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);
        assert_eq!(restored.appearance.style.renko.size.amount, 10.0);
        // Switching away and back finds Renko as it was left.
        let mut style = restored.appearance.style;
        style.chart_type = ChartType::Candles;
        style.chart_type = ChartType::Renko;
        assert_eq!(style.renko.size.amount, 10.0);
    }

    #[test]
    fn an_old_appearance_without_a_style_reads_as_plain_candles() {
        let old: ChartAppearance =
            serde_json::from_str(r#"{"bullish":[1,2,3],"bearish":[4,5,6],"axis_decimals":2}"#)
                .unwrap();
        assert_eq!(old.bullish, Some([1, 2, 3]));
        assert_eq!(old.style, crate::model::ChartStyle::default());
        assert_eq!(old.style.chart_type, crate::model::ChartType::Candles);
    }

    #[test]
    fn an_old_appearance_counts_the_zeros_of_a_tiny_price() {
        let old: ChartAppearance =
            serde_json::from_str(r#"{"bullish":[1,2,3],"bearish":[4,5,6],"axis_decimals":2}"#)
                .unwrap();
        assert_eq!(old.axis_small_prices, crate::model::SmallPrices::ZeroCount);
        assert_eq!(old.price_format().decimals, Some(2));
    }

    #[test]
    fn how_a_tiny_price_reads_survives_a_round_trip() {
        let appearance = ChartAppearance {
            axis_small_prices: crate::model::SmallPrices::Decimals,
            ..ChartAppearance::default()
        };
        let json = serde_json::to_string(&appearance).unwrap();
        assert!(json.contains(r#""axis_small_prices":"decimals""#), "{json}");
        let back: ChartAppearance = serde_json::from_str(&json).unwrap();
        assert_eq!(back, appearance);
    }

    #[test]
    fn overlays_round_trip_and_an_old_row_has_none() {
        use crate::model::overlay::OverlayList;
        use degenview_market_core::InstrumentId;
        let mut saved = chart();
        let main = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        saved.overlays.add(
            &main,
            InstrumentId::new(DataSource::Binance, "ETHUSDT"),
            None,
        );
        let decoded: PersistedChart =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(decoded, saved);

        let mut row = serde_json::to_value(chart()).unwrap();
        row.as_object_mut().unwrap().remove("overlays");
        let restored: PersistedChart = serde_json::from_value(row).unwrap();
        assert_eq!(restored.overlays, OverlayList::new());
    }

    #[test]
    fn a_chart_without_overlays_writes_exactly_what_an_older_build_wrote() {
        // No `overlays` key at all, so an older build re-saving the layout changes nothing and
        // sync sees no difference.
        let row = serde_json::to_value(chart()).unwrap();
        assert!(!row.as_object().unwrap().contains_key("overlays"));
    }
}
