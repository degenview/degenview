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

/// The most recent reading behind a "Latest" chart.
#[derive(Clone, Debug, PartialEq)]
pub struct LatestReading {
    pub value: f64,
    pub classification: Classification,
    /// Altcoin Season only: the yearly extremes with their dates, and the altcoin market cap.
    pub yearly_high: Option<(f64, String)>,
    pub yearly_low: Option<(f64, String)>,
    pub altcoin_market_cap: Option<f64>,
    /// Fear & Greed only: the last ~90 daily readings, oldest first, as (epoch ms, value).
    pub history: Vec<(i64, f64)>,
}

impl LatestReading {
    /// The reading `days` before the newest history point (the closest one at or before it).
    pub fn days_ago(&self, days: i64) -> Option<(i64, f64)> {
        let newest = self.history.last()?.0;
        let target = newest - days * 86_400_000;
        self.history
            .iter()
            .rev()
            .find(|(time, _)| *time <= target + 43_200_000)
            .copied()
    }

    /// The (low, high) readings over the trailing `days` of history, with their timestamps.
    pub fn range(&self, days: i64) -> Option<((i64, f64), (i64, f64))> {
        let newest = self.history.last()?.0;
        let window = self
            .history
            .iter()
            .filter(|(time, _)| *time >= newest - days * 86_400_000);
        let low = window.clone().min_by(|a, b| a.1.total_cmp(&b.1))?;
        let high = window.max_by(|a, b| a.1.total_cmp(&b.1))?;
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
        let reading = LatestReading {
            value: 50.0,
            classification: Classification::Neutral,
            yearly_high: None,
            yearly_low: None,
            altcoin_market_cap: None,
            history: (0..40).map(|i| (i * day, i as f64)).collect(),
        };
        assert_eq!(reading.days_ago(1), Some((38 * day, 38.0)));
        assert_eq!(reading.days_ago(30), Some((9 * day, 9.0)));
        assert_eq!(reading.days_ago(90), None);
        assert_eq!(
            reading.range(7).map(|(low, high)| (low.1, high.1)),
            Some((32.0, 39.0))
        );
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
