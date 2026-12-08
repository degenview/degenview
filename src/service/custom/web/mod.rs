//! Asking a web API: sends what [`degenview_data::rest::Pull`] says to, and hands what comes back
//! to the source's series. Every request goes to the server the settings name, which the pull sees
//! to; nothing here follows a redirect on its own.

use super::import::{Gate, ImportError, Imported, Writer};
use crate::service::net::agent::FollowingAgent;
use degenview_data::ingest::{Ingest, Span};
use degenview_data::rest::{Answer, Method, Pull, Request, RestSettings};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{Observation, ObservationStore, SymbolCode, SymbolDefinition};
use std::borrow::Cow;
use std::sync::LazyLock;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);
/// The most one answer may hold.
const MAX_ANSWER_BYTES: u64 = 32 << 20;
const SAMPLE_LINES: usize = 8;
const SAMPLE_LINE_CHARS: usize = 200;

static AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| {
        config
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
    })
});

struct Response {
    status: u16,
    location: Option<String>,
    retry_after: Option<String>,
    link: Option<String>,
    /// Empty unless the status is one of success.
    body: Vec<u8>,
}

fn send(request: &Request) -> Result<Response, ImportError> {
    let network = |error: ureq::Error| match error {
        ureq::Error::BodyExceedsLimit(limit) => ImportError::TooLarge(limit),
        error => ImportError::Network(error.to_string()),
    };
    let agent = AGENT.get_for(&request.url);
    let body = request.body.as_deref().unwrap_or_default();
    let sent = match request.method {
        Method::Get => {
            let mut call = agent.get(&request.url);
            for (name, value) in &request.headers {
                call = call.header(name, value);
            }
            call.call()
        }
        Method::Post | Method::Put => {
            let mut call = if request.method == Method::Post {
                agent.post(&request.url)
            } else {
                agent.put(&request.url)
            };
            for (name, value) in &request.headers {
                call = call.header(name, value);
            }
            call.send(body)
        }
    };
    let mut response = sent.map_err(network)?;
    let status = response.status().as_u16();
    let header = |name: &str| {
        let values: Vec<&str> = response
            .headers()
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        (!values.is_empty()).then(|| values.join(", "))
    };
    let (location, retry_after, link) = (header("location"), header("retry-after"), header("link"));
    let body = if (200..300).contains(&status) {
        response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER_BYTES)
            .read_to_vec()
            .map_err(network)?
    } else {
        Vec::new()
    };
    Ok(Response {
        status,
        location,
        retry_after,
        link,
        body,
    })
}

/// The body without the secret, should the server have repeated it.
fn clean<'a>(settings: &RestSettings, secret: Option<&str>, body: &'a [u8]) -> Cow<'a, [u8]> {
    match (secret, std::str::from_utf8(body)) {
        (Some(_), Ok(text)) => Cow::Owned(settings.redact(text, secret).into_bytes()),
        _ => Cow::Borrowed(body),
    }
}

/// Sends the requests of `pull`. `each` takes every answer's body, [`clean`]ed, and says how many
/// rows it held and of what times; `enough` ends the pull after one answer, to see what a server
/// says.
fn answers(
    pull: &mut Pull,
    settings: &RestSettings,
    secret: Option<&str>,
    gate: &Gate,
    enough: bool,
    mut each: impl FnMut(&[u8]) -> Result<(u64, Span), ImportError>,
) -> Result<(), ImportError> {
    let hidden = |error: ImportError| match error {
        ImportError::Network(text) => ImportError::Network(settings.redact(&text, secret)),
        other => other,
    };
    loop {
        if gate.is_closed() {
            return Err(ImportError::Stopped);
        }
        let response = send(&pull.request(secret)?).map_err(hidden)?;
        let answer = pull.answer(
            response.status,
            response.location.as_deref(),
            response.retry_after.as_deref(),
        )?;
        if answer == Answer::Moved {
            continue;
        }
        // The server's own next-page link is read as it was sent; nothing else sees that.
        let (rows, times) = each(&clean(settings, secret, &response.body))?;
        let link = response.link.as_deref();
        if enough || !pull.advance(&response.body, rows, times, link)? {
            return Ok(());
        }
    }
}

/// The first answer, for proposing how to read it.
pub fn sample(settings: &RestSettings, secret: Option<&str>) -> Result<Vec<u8>, ImportError> {
    let mut pull = Pull::new(settings, None, crate::clock::now_ms())?;
    let mut body = Vec::new();
    answers(
        &mut pull,
        settings,
        secret,
        &Gate::default(),
        true,
        |bytes| {
            body = bytes.to_vec();
            Ok((0, None))
        },
    )?;
    Ok(body)
}

pub(super) fn first_lines(body: &[u8]) -> Vec<String> {
    let start = &body[..body.len().min(SAMPLE_LINES * SAMPLE_LINE_CHARS * 4)];
    String::from_utf8_lossy(start)
        .lines()
        .take(SAMPLE_LINES)
        .map(|line| line.chars().take(SAMPLE_LINE_CHARS).collect())
        .collect()
}

/// How far every one of the series has been brought: from there on none of them misses anything.
/// `None` when one of them, a new one say, has not been brought anywhere.
pub(super) fn complete(
    series: &[SymbolDefinition],
    observations: &dyn ObservationStore,
) -> Option<i64> {
    series
        .iter()
        .map(|series| observations.checkpoint(&series.code).ok().flatten())
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min()
}

/// Whether the next read may start past this one. Refused rows are still to be had, so they hold
/// it back for a server that puts them right. Not when the read brought nothing new although rows
/// were readable: holding would only repeat it, and rows past an answer's limit would never be
/// asked for.
pub(super) fn may_move_on(report: &degenview_data::ingest::Report, inserted: u64) -> bool {
    report.rejected == 0 || (inserted == 0 && report.accepted > 0)
}

/// Brings `series`, which `source` feeds, up to date. What arrived before a failure stays, and
/// the next pull starts where this one is sure to have everything.
pub fn pull(
    source: &SourceDefinition,
    series: &[SymbolDefinition],
    observations: &dyn ObservationStore,
    secret: Option<&str>,
    gate: &Gate,
) -> Result<Imported, ImportError> {
    let Connector::Rest { request, format } = &source.connector else {
        return Err(ImportError::NotAFile);
    };
    let mut ingest = Ingest::new(format, &source.mapping, &source.aliases, series)?;
    let mut writer = Writer::new(series, observations, gate);
    let mut shown = Vec::new();
    let mut pull = Pull::new(
        request,
        complete(series, observations),
        crate::clock::now_ms(),
    )?;
    let outcome = answers(&mut pull, request, secret, gate, false, |body| {
        let before = ingest.report().rows;
        let mut sink = |code: &SymbolCode, batch: &[Observation]| writer.write(code, batch);
        ingest.push(body, crate::clock::now_ms(), &mut sink)??;
        let times = ingest.end_document(crate::clock::now_ms(), &mut sink)??;
        shown = first_lines(body);
        Ok((ingest.report().rows - before, times))
    });
    if let Some(up_to) = pull.complete_up_to()
        && may_move_on(ingest.report(), writer.inserted())
    {
        writer.mark(series, up_to)?;
    }
    outcome?;
    super::import::trim(series, observations, gate)?;
    let mut imported = writer.imported(ingest.report());
    imported.sample = shown;
    Ok(imported)
}

#[cfg(test)]
mod tests;
