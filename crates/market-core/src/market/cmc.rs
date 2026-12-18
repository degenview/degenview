//! CoinMarketCap's charts: the dashboard keys a chart's symbol holds, their titles and the reading
//! a "Latest" chart draws.

pub const ALTCOIN_HISTORICAL: &str = "cmc.altcoin_season_historical";
pub const ALTCOIN_LATEST: &str = "cmc.altcoin_season_latest";
pub const FEAR_GREED_HISTORICAL: &str = "cmc.fear_and_greed_historical";
pub const FEAR_GREED_LATEST: &str = "cmc.fear_and_greed_latest";

/// The chart types offered by the CoinMarketCap tab.
pub const CHART_TYPES: [(&str, &str); 4] = [
    (ALTCOIN_HISTORICAL, "Altcoin Season History"),
    (ALTCOIN_LATEST, "Altcoin Season Index"),
    (FEAR_GREED_HISTORICAL, "Fear & Greed History"),
    (FEAR_GREED_LATEST, "Fear & Greed Index"),
];

/// The chart title for a CMC chart key; unknown keys read as themselves.
pub fn title(symbol: &str) -> &str {
    CHART_TYPES
        .iter()
        .find(|(key, _)| *key == symbol)
        .map_or(symbol, |(_, title)| title)
}

/// Whether `symbol` is one of the "Latest" gauge charts, which draw a reading instead of a series.
pub fn is_latest(symbol: &str) -> bool {
    matches!(symbol, ALTCOIN_LATEST | FEAR_GREED_LATEST)
}

/// What a reading is called. A value rather than the provider's English word, so the card can name
/// it in the interface language.
#[derive(Clone, Debug, PartialEq)]
pub enum Classification {
    ExtremeFear,
    Fear,
    Neutral,
    Greed,
    ExtremeGreed,
    BitcoinSeason,
    AltcoinSeason,
    /// A word CoinMarketCap added that this version does not know, shown as it came.
    Unlisted(String),
}

impl Classification {
    /// Bitcoin Season up to 25, Altcoin Season from 75.
    pub fn of_season_index(index: f64) -> Self {
        if index <= 25.0 {
            Self::BitcoinSeason
        } else if index >= 75.0 {
            Self::AltcoinSeason
        } else {
            Self::Neutral
        }
    }

    /// Reads Fear & Greed's `value_classification`, whose capitals vary.
    pub fn from_fear_greed(word: &str) -> Self {
        match word.to_ascii_lowercase().as_str() {
            "extreme fear" => Self::ExtremeFear,
            "fear" => Self::Fear,
            "neutral" => Self::Neutral,
            "greed" => Self::Greed,
            "extreme greed" => Self::ExtremeGreed,
            _ => Self::Unlisted(word.to_owned()),
        }
    }
}

const DAY_MS: i64 = 86_400_000;

/// The most recent reading behind a "Latest" chart.
#[derive(Clone, Debug, PartialEq)]
pub struct LatestReading {
    pub value: f64,
    /// When CoinMarketCap took the reading (epoch ms). Every "days ago" is counted from its date:
    /// the history trails it, ending the day before until CoinMarketCap adds today's point.
    pub taken_ms: i64,
    pub classification: Classification,
    /// Altcoin Season only: the yearly extremes with their dates, and the altcoin market cap.
    pub yearly_high: Option<(f64, String)>,
    pub yearly_low: Option<(f64, String)>,
    pub altcoin_market_cap: Option<f64>,
    /// Fear & Greed only: the last ~90 daily readings, oldest first, as (epoch ms, value).
    pub history: Vec<(i64, f64)>,
}

impl LatestReading {
    /// The start of the day `days` before the reading's own (UTC), where the daily history is stamped.
    fn day_before(&self, days: i64) -> i64 {
        self.taken_ms.div_euclid(DAY_MS) * DAY_MS - days * DAY_MS
    }

    /// The history point of the day `days` before the reading's (the closest one at or before it).
    /// `days_ago(1)` is yesterday even when the history has not caught up with today.
    pub fn days_ago(&self, days: i64) -> Option<(i64, f64)> {
        let target = self.day_before(days);
        self.history
            .iter()
            .rev()
            .find(|(time, _)| *time <= target + DAY_MS / 2)
            .copied()
    }

    /// The history of the last `days` days before the reading's own, oldest first: `days` points
    /// when the history is whole (today's, if CoinMarketCap has added it, makes one more).
    pub fn window(&self, days: i64) -> &[(i64, f64)] {
        let from = self.day_before(days);
        let start = self.history.partition_point(|(time, _)| *time < from);
        &self.history[start..]
    }

    /// The (low, high) readings over the last `days` days of history, with their timestamps.
    pub fn range(&self, days: i64) -> Option<((i64, f64), (i64, f64))> {
        let window = self.window(days);
        let low = window.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
        let high = window.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((*low, *high))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_words_become_classifications() {
        for (word, classification) in [
            ("Extreme fear", Classification::ExtremeFear),
            ("Extreme Greed", Classification::ExtremeGreed),
            ("greed", Classification::Greed),
            ("Panic", Classification::Unlisted("Panic".to_owned())),
        ] {
            assert_eq!(Classification::from_fear_greed(word), classification);
        }
    }

    #[test]
    fn history_lookbacks_and_range() {
        let day = 86_400_000;
        // Forty daily points, days 0 to 39; the reading is today's (day 40), which has none yet.
        let reading = LatestReading {
            value: 50.0,
            taken_ms: 40 * day + 9 * 3_600_000,
            classification: Classification::Neutral,
            yearly_high: None,
            yearly_low: None,
            altcoin_market_cap: None,
            history: (0..40).map(|i| (i * day, i as f64)).collect(),
        };
        // Counted from the reading's date: yesterday is the newest point, not the one before it
        // (CoinMarketCap's own "Yesterday", "Last Week" and "Last Month").
        assert_eq!(reading.days_ago(1), Some((39 * day, 39.0)));
        assert_eq!(reading.days_ago(7), Some((33 * day, 33.0)));
        assert_eq!(reading.days_ago(30), Some((10 * day, 10.0)));
        assert_eq!(reading.days_ago(90), None);
        let seven: Vec<f64> = reading.window(7).iter().map(|(_, value)| *value).collect();
        assert_eq!(seven, [33.0, 34.0, 35.0, 36.0, 37.0, 38.0, 39.0]);
        assert_eq!(
            reading.range(7).map(|(low, high)| (low.1, high.1)),
            Some((33.0, 39.0))
        );
        assert!(reading.window(0).is_empty());
        assert_eq!(reading.window(365).len(), 40, "all it has");
    }

    #[test]
    fn a_history_that_already_holds_today_does_not_move_the_comparisons() {
        let day = 86_400_000;
        let reading = LatestReading {
            value: 50.0,
            taken_ms: 40 * day + 9 * 3_600_000,
            classification: Classification::Neutral,
            yearly_high: None,
            yearly_low: None,
            altcoin_market_cap: None,
            history: (0..=40).map(|i| (i * day, i as f64)).collect(),
        };
        assert_eq!(reading.days_ago(1), Some((39 * day, 39.0)));
        assert_eq!(reading.window(7).len(), 8, "today's point comes on top");
    }

    #[test]
    fn a_season_index_names_the_season_it_is_in() {
        assert_eq!(
            Classification::of_season_index(80.0),
            Classification::AltcoinSeason
        );
        assert_eq!(
            Classification::of_season_index(25.0),
            Classification::BitcoinSeason
        );
        assert_eq!(
            Classification::of_season_index(60.0),
            Classification::Neutral
        );
    }
}
