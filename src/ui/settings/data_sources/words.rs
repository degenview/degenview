//! What the Data Sources page says about states, kinds, formats and what is wrong.

use crate::i18n::tr;
use crate::model::custom::{
    AuthKind, DxFeedProblem, FormProblem, MAX_DXFEED_DAYS, MAX_DXFEED_SYMBOLS,
    MAX_METATRADER_SYMBOLS, MetaTraderProblem, PageKind, Problem, Role,
};
use crate::ui::kit::Tone;
use degenview_data::database::DatabaseError;
use degenview_data::decode::Format;
use degenview_data::mapping::{MappingError, RowError};
use degenview_data::metatrader::TerminalError;
use degenview_data::rest::RestError;
use degenview_data::time::{TimeError, TimeFormat};
use degenview_data_core::{
    Classification, ConnectionState, DataKind, DefinitionError, ObservationError, SessionCalendar,
    SourceStatus,
};

pub fn auth(kind: AuthKind) -> &'static str {
    match kind {
        AuthKind::None => tr!("None"),
        AuthKind::Bearer => tr!("Bearer token"),
        AuthKind::Header => tr!("Key in a header"),
        AuthKind::Query => tr!("Key in the address"),
        AuthKind::Basic => tr!("User and password"),
        AuthKind::Message => tr!("Key in a message"),
    }
}

pub fn pages(kind: PageKind) -> &'static str {
    match kind {
        PageKind::None => tr!("One answer holds all"),
        PageKind::Page => tr!("Page numbers"),
        PageKind::Offset => tr!("Row offset"),
        PageKind::Cursor => tr!("Cursor in the answer"),
        PageKind::NextUrl => tr!("Next address in the answer"),
        PageKind::LinkHeader => tr!("Link header"),
        PageKind::Window => tr!("Time windows"),
    }
}

/// What is wrong with the dxFeed sheet's form.
pub fn dxfeed(problem: &DxFeedProblem) -> String {
    match problem {
        DxFeedProblem::NoSymbols => tr!("Type at least one symbol, such as SPY.").to_owned(),
        DxFeedProblem::TooManySymbols => tr!(
            "Use at most {count} symbols in one source.",
            count = MAX_DXFEED_SYMBOLS
        ),
        DxFeedProblem::Symbol(symbol) => tr!(
            "{symbol} cannot be used as a dxFeed symbol here: letters, digits and / . : ^ - only, up to 24 of them.",
            symbol = symbol
        ),
        DxFeedProblem::Twice(symbol) => tr!(
            "{symbol} and another symbol would be the same series.",
            symbol = symbol
        ),
        DxFeedProblem::Days => tr!(
            "Type the days of history as a whole number from 1 to {max}.",
            max = MAX_DXFEED_DAYS
        ),
        DxFeedProblem::Request(error) => rest(error),
        DxFeedProblem::NoToken => tr!("Type the token for your dxFeed account.").to_owned(),
    }
}

pub fn form(problem: &FormProblem, stream: bool) -> String {
    match problem {
        FormProblem::Database(error) => database(error),
        FormProblem::Port => tr!("The port must be a number from 1 to 65535.").to_owned(),
        FormProblem::Request(RestError::Address) if stream => {
            tr!("Type an address that starts with wss://.").to_owned()
        }
        FormProblem::Request(RestError::PlainHttp) if stream => {
            tr!("This address is not encrypted. Use wss, or allow plain connections.").to_owned()
        }
        FormProblem::Request(error) => rest(error),
        FormProblem::History(error) => tr!("The history: {error}", error = rest(error)),
        FormProblem::Silence => tr!("Type the seconds of silence as a whole number.").to_owned(),
        FormProblem::HeartbeatEvery => {
            tr!("Type the seconds between heartbeats as a whole number.").to_owned()
        }
        FormProblem::SecretPlace => tr!(
            "Write {placeholder} in the message where the key goes.",
            placeholder = "{secret}"
        ),
        FormProblem::Every => tr!("Check at most every 5 seconds: type a whole number.").to_owned(),
        FormProblem::From => tr!("Type the start as a date, such as 2024-01-31.").to_owned(),
        FormProblem::FirstPage => tr!("The first page must be a whole number.").to_owned(),
        FormProblem::Window => tr!("The window must be a whole number of minutes.").to_owned(),
        FormProblem::Pointer => {
            tr!("Say where it is as a JSON Pointer, such as /meta/next.").to_owned()
        }
        FormProblem::AuthName => {
            tr!("Type the name of the header or parameter, or the user name.").to_owned()
        }
    }
}

/// What is wrong with a database's setup or with what its query gives.
pub fn database(error: &DatabaseError) -> String {
    match error {
        DatabaseError::NoPath => tr!("Choose the database file.").to_owned(),
        DatabaseError::NoPassword => tr!("Type the key or password.").to_owned(),
        DatabaseError::Host => tr!("Type the server's name, such as db.example.com.").to_owned(),
        DatabaseError::Names => tr!("Type the database and the user.").to_owned(),
        DatabaseError::NotASelect => {
            tr!("Write one query that starts with SELECT or WITH.").to_owned()
        }
        DatabaseError::SeveralStatements => {
            tr!("Only one statement can be run: remove what follows the semicolon.").to_owned()
        }
        DatabaseError::QuotedPlaceholder(name) => tr!("Write {name} without quotes.", name = name),
        DatabaseError::DuplicateColumn(name) => tr!(
            "Two columns are named {name}. Give one another name with AS.",
            name = name
        ),
        DatabaseError::TooManyRows => tr!(
            "The query gives too many rows at once. Ask only for rows from {placeholder} on.",
            placeholder = "{since}"
        ),
        DatabaseError::Unordered => {
            tr!("The query gives too many rows at once, and its times do not sort by date. Give them as numbers or ISO 8601 text.")
                .to_owned()
        }
    }
}

/// What is wrong with a request or with the server's answer to it.
pub fn metatrader(problem: &MetaTraderProblem) -> String {
    match problem {
        MetaTraderProblem::NoSymbols => tr!("Select at least one symbol.").to_owned(),
        MetaTraderProblem::TooManySymbols => tr!(
            "Select at most {count} symbols.",
            count = MAX_METATRADER_SYMBOLS
        ),
        MetaTraderProblem::Name(name) => {
            tr!("No series code can be made of {name}.", name = name)
        }
        MetaTraderProblem::Twice(first, second) => tr!(
            "{first} and {second} would be the same series. Select one of them.",
            first = first,
            second = second
        ),
        MetaTraderProblem::NoClock => {
            tr!("Choose your broker's server clock: there is no live price to tell it by.")
                .to_owned()
        }
        MetaTraderProblem::BadClock => {
            tr!("The hours ahead of UTC are written like +3, +5.5 or us:+3.").to_owned()
        }
        MetaTraderProblem::History => tr!("History bars is a number above 0, or empty.").to_owned(),
    }
}

pub fn terminal(error: &TerminalError) -> String {
    match error {
        TerminalError::Unsupported => tr!("MetaTrader 5 can only be read on Windows.").to_owned(),
        TerminalError::NotRunning => tr!("MetaTrader 5 is not running.").to_owned(),
        TerminalError::NotReady => tr!("MetaTrader 5 is running but not answering yet.").to_owned(),
        TerminalError::Several(_) => {
            tr!("More than one MetaTrader 5 is running. Choose one with Edit…").to_owned()
        }
        TerminalError::NotConnected => {
            tr!("MetaTrader 5 is not connected to your broker.").to_owned()
        }
        TerminalError::NoSymbols(names) => tr!(
            "MetaTrader 5 has none of these symbols: {names}",
            names = names.join(", ")
        ),
        TerminalError::Lost(error) => tr!(
            "The connection to MetaTrader 5 was lost: {error}",
            error = error
        ),
        TerminalError::Refused(error) => tr!("MetaTrader 5 says: {error}", error = error),
    }
}

pub fn rest(error: &RestError) -> String {
    match error {
        RestError::Address => tr!("Type a web address that starts with https://.").to_owned(),
        RestError::PlainHttp => {
            tr!("This address is not encrypted. Use https, or allow plain http.").to_owned()
        }
        RestError::CredentialsInAddress => {
            tr!("Take the user and password out of the address and set them below.").to_owned()
        }
        RestError::SecretInAddress(name) => tr!(
            "{name} looks like a secret. Take it out of the address and set it under Sign-in.",
            name = name
        ),
        RestError::SecretHeader(name) => tr!(
            "{name} looks like a secret. Set it under Sign-in instead of as a header.",
            name = name
        ),
        RestError::Header(name) => tr!("The header {name} cannot be sent.", name = name),
        RestError::NoSecret => tr!("Type the key or password.").to_owned(),
        RestError::NoStart => tr!("Time windows need a start date.").to_owned(),
        RestError::OtherOrigin(host) => tr!(
            "The server points to another server ({host}). Nothing was sent there.",
            host = host
        ),
        RestError::Redirects => tr!("The server redirects too many times.").to_owned(),
        RestError::Unauthorized(status) => tr!(
            "The server refused the sign-in (HTTP {status}).",
            status = status
        ),
        RestError::RateLimited { .. } => tr!("The server asks to slow down.").to_owned(),
        RestError::Status(status) => tr!("The server answered HTTP {status}.", status = status),
        RestError::Loops => tr!("The server keeps pointing to the same page.").to_owned(),
        RestError::TooManyPages => {
            tr!("There are too many pages. Start from a later date or use larger pages.").to_owned()
        }
        RestError::NotJson => {
            tr!("The answer is not JSON, which this kind of paging needs.").to_owned()
        }
        RestError::SecretInBody(name) => tr!(
            "{name} looks like a secret. A key cannot be kept in the request body: set it under Sign-in.",
            name = name
        ),
        RestError::SecretInMessage(name) => tr!(
            "{name} looks like a secret. Write {placeholder} in its place and set the key under Sign-in.",
            name = name,
            placeholder = "{secret}"
        ),
        RestError::MessageAuth => tr!("A key in a message is only for streams.").to_owned(),
        RestError::Heartbeat => tr!(
            "The heartbeat needs a message without the key, and a whole number of seconds from 1 to 3600."
        )
        .to_owned(),
    }
}

pub fn state(status: &SourceStatus, web: bool) -> (&'static str, Tone) {
    match status.state {
        ConnectionState::Disconnected if status.last_success_ms.is_some() => {
            (tr!("Imported"), Tone::Neutral)
        }
        ConnectionState::Disconnected => (tr!("Not read yet"), Tone::Neutral),
        ConnectionState::Connecting => (tr!("Connecting"), Tone::Neutral),
        ConnectionState::Connected if web => (tr!("Connected"), Tone::Good),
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
        Format::Parquet => "Parquet".to_owned(),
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
