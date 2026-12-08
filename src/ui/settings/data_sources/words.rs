//! What the Data Sources page says about states, kinds, formats and what is wrong.

use crate::i18n::tr;
use crate::model::custom::{Problem, Role};
use crate::ui::kit::Tone;
use degenview_data::decode::Format;
use degenview_data::mapping::{MappingError, RowError};
use degenview_data::time::{TimeError, TimeFormat};
use degenview_data_core::{
    Classification, ConnectionState, DataKind, DefinitionError, ObservationError, SessionCalendar,
    SourceStatus,
};

pub fn state(status: &SourceStatus) -> (&'static str, Tone) {
    match status.state {
        ConnectionState::Disconnected if status.last_success_ms.is_some() => {
            (tr!("Imported"), Tone::Neutral)
        }
        ConnectionState::Disconnected => (tr!("Not read yet"), Tone::Neutral),
        ConnectionState::Connecting => (tr!("Connecting"), Tone::Neutral),
        ConnectionState::Connected => (tr!("Watching"), Tone::Good),
        ConnectionState::Synchronizing => (tr!("Reading"), Tone::Neutral),
        ConnectionState::Backfilling => (tr!("Loading history"), Tone::Neutral),
        ConnectionState::Reconnecting => (tr!("Reconnecting"), Tone::Warning),
        ConnectionState::Stale => (tr!("Stale"), Tone::Warning),
        ConnectionState::RateLimited => (tr!("Rate limited"), Tone::Warning),
        ConnectionState::AuthenticationFailed => (tr!("Sign-in failed"), Tone::Bad),
        ConnectionState::ConfigurationInvalid => (tr!("Check the setup"), Tone::Warning),
        ConnectionState::Error => (tr!("Failed"), Tone::Bad),
        ConnectionState::Disabled => (tr!("Off"), Tone::Neutral),
    }
}

pub fn kind(kind: DataKind) -> &'static str {
    match kind {
        DataKind::Candles => tr!("Candles"),
        DataKind::Trades => tr!("Trades"),
        DataKind::Ticks => tr!("Prices"),
        DataKind::Quotes => tr!("Bid and ask"),
        DataKind::Values => tr!("Other numbers"),
    }
}

pub fn class(class: Classification) -> &'static str {
    match class {
        Classification::Price => tr!("Price"),
        Classification::Index => tr!("Index"),
        Classification::Rate => tr!("Rate"),
        Classification::Volume => tr!("Volume"),
        Classification::Sentiment => tr!("Sentiment"),
        Classification::Economic => tr!("Economic"),
        Classification::OnChain => tr!("On-chain"),
        Classification::Portfolio => tr!("Portfolio"),
        Classification::Other => tr!("Other"),
    }
}

pub fn calendar(calendar: SessionCalendar) -> &'static str {
    match calendar {
        SessionCalendar::Continuous => tr!("Around the clock"),
        SessionCalendar::UsEquities => tr!("US stock sessions"),
        SessionCalendar::Forex => tr!("Currency market week"),
        SessionCalendar::Futures => tr!("Futures day"),
    }
}

pub fn role(role: Role) -> &'static str {
    match role {
        Role::Open => tr!("Open"),
        Role::High => tr!("High"),
        Role::Low => tr!("Low"),
        Role::Close => tr!("Close"),
        Role::Volume => tr!("Volume"),
        Role::Price => tr!("Price"),
        Role::Size => tr!("Size"),
        Role::Bid => tr!("Bid"),
        Role::Ask => tr!("Ask"),
        Role::BidSize => tr!("Bid size"),
        Role::AskSize => tr!("Ask size"),
    }
}

pub fn time_format(format: &TimeFormat) -> &'static str {
    match format {
        TimeFormat::UnixSeconds => tr!("Unix seconds"),
        TimeFormat::UnixMillis => tr!("Unix milliseconds"),
        TimeFormat::UnixMicros => tr!("Unix microseconds"),
        TimeFormat::UnixNanos => tr!("Unix nanoseconds"),
        TimeFormat::Iso8601 => "ISO 8601",
        TimeFormat::Pattern { .. } => tr!("Custom pattern"),
    }
}

pub fn format(format: &Format) -> String {
    match format {
        Format::Csv { delimiter, .. } => match delimiter {
            ',' => tr!("CSV, comma-separated").to_owned(),
            ';' => tr!("CSV, semicolon-separated").to_owned(),
            '\t' => tr!("Tab-separated text").to_owned(),
            delimiter => tr!("CSV, separated by {delimiter}", delimiter = delimiter),
        },
        Format::Json { .. } => "JSON".to_owned(),
        Format::Ndjson => "JSON Lines".to_owned(),
    }
}

pub fn problem(problem: &Problem) -> String {
    match problem {
        Problem::NoTime => tr!("Choose the column with the time.").to_owned(),
        Problem::NoColumn(missing) => {
            tr!("Choose the column for {role}.", role = role(*missing))
        }
        Problem::NoQuoteSide => tr!("Choose a column for the bid or the ask.").to_owned(),
        Problem::NoValueColumns => tr!("Choose at least one column of numbers.").to_owned(),
        Problem::NoResolution => tr!("Choose the length of one candle.").to_owned(),
        Problem::Mapping(error) => mapping(error),
        Problem::Definition(error) => definition(error),
        Problem::Scale => tr!("The multiplier must be a number other than zero.").to_owned(),
        Problem::Decimals => tr!("Decimal places must be a whole number.").to_owned(),
        Problem::Lag => tr!("The delay must be a whole number of days.").to_owned(),
        Problem::Every => tr!("The interval must be a whole number of minutes.").to_owned(),
        Problem::Keep => tr!("The days to keep must be a whole number.").to_owned(),
        Problem::Code { .. } => {
            tr!("A symbol is up to 32 letters, digits and underscores.").to_owned()
        }
        Problem::CodeTaken { .. } => tr!("Another series already has this symbol.").to_owned(),
        Problem::SeriesCount => {
            tr!("The series column must name between 1 and 100 series.").to_owned()
        }
    }
}

fn mapping(error: &MappingError) -> String {
    match error {
        MappingError::Time(error) => time(error).to_owned(),
        MappingError::NoResolution => tr!("Choose the length of one candle.").to_owned(),
        MappingError::Scale => tr!("The multiplier must be a number other than zero.").to_owned(),
        // The page offers only what fits, so these are not expected.
        MappingError::Kind | MappingError::NoPublicationColumn | MappingError::UnknownField(_) => {
            error.to_string()
        }
    }
}

fn definition(error: &DefinitionError) -> String {
    match error {
        DefinitionError::Zone(_) => {
            tr!("Unknown time zone. Use a name such as America/New_York.").to_owned()
        }
        DefinitionError::BadTick => {
            tr!("The smallest price step must be a positive number.").to_owned()
        }
        DefinitionError::TooManyDecimals => tr!("That is too many decimal places.").to_owned(),
        other => other.to_string(),
    }
}

fn time(error: &TimeError) -> &'static str {
    match error {
        TimeError::Missing => tr!("no time"),
        TimeError::Unreadable => tr!("the time is not in the chosen format"),
        TimeError::UnknownZone(_) => tr!("Unknown time zone. Use a name such as America/New_York."),
        TimeError::Ambiguous(_) => tr!("the clock change makes this time unclear"),
        TimeError::OutOfRange => tr!("the time is out of range"),
    }
}

/// Why a row was refused.
pub fn row(error: &RowError) -> String {
    match error {
        RowError::Unreadable => tr!("the line could not be read").to_owned(),
        RowError::Time { error, .. } => time(error).to_owned(),
        RowError::Missing { column } => tr!("{column} is empty", column = column),
        RowError::NotANumber { column } => tr!("{column} is not a number", column = column),
        RowError::Invalid(error) => invalid(error),
    }
}

fn invalid(error: &ObservationError) -> String {
    tr!("the values contradict each other ({error})", error = error)
}
