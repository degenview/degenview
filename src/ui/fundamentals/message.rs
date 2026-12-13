//! What the service's errors say to a person.

use crate::i18n::tr;
use crate::ui::fundamentals::date;
use degenview_fundamentals::{CompanyFacts, CompanyFilings, Error, NoCompany};

/// That the figures shown stop short of the company's newest report: how far they reach, when
/// any period is known, and which report they lack.
pub fn behind(facts: &CompanyFacts, filings: &CompanyFilings) -> Option<String> {
    let report = facts.missing_report(filings)?;
    let filed = date(report.filed);
    Some(match facts.newest_period() {
        Some(reached) => tr!(
            "The SEC's figures reach {reached}. The {form} filed {date} is not in them yet.",
            reached = date(reached),
            form = report.form,
            date = filed
        ),
        None => tr!(
            "The SEC's figures do not include the {form} filed {date} yet.",
            form = report.form,
            date = filed
        ),
    })
}

pub fn error(error: &Error) -> String {
    match error {
        Error::MissingCredentials(provider) => tr!(
            "Sign in with {provider} or add your keys in Settings to load corporate events.",
            provider = provider
        ),
        Error::MissingContact => {
            tr!("Add your email under Settings ▸ SEC EDGAR to load earnings and filings.")
                .to_owned()
        }
        Error::NoCompany(reason) => no_company(*reason).to_owned(),
        Error::Unauthorized(provider) => tr!(
            "{provider} did not accept the saved sign-in or keys.",
            provider = provider
        ),
        Error::Forbidden(provider) => tr!(
            "Your {provider} plan does not include this data.",
            provider = provider
        ),
        Error::RateLimited { provider, .. } => tr!(
            "{provider} is limiting requests. Trying again shortly.",
            provider = provider
        ),
        Error::Status { provider, status } => tr!(
            "{provider} answered with an error ({status}). Trying again shortly.",
            provider = provider,
            status = status
        ),
        Error::Network { provider, .. } => tr!(
            "{provider} could not be reached. Trying again shortly.",
            provider = provider
        ),
        Error::Malformed { provider, .. } => tr!(
            "{provider} sent an answer DegenView cannot read.",
            provider = provider
        ),
        Error::Cache(detail) => tr!("Could not use the local cache: {detail}", detail = detail),
    }
}

fn no_company(reason: NoCompany) -> &'static str {
    match reason {
        NoCompany::NotListed => tr!("The SEC lists no company under this ticker."),
        NoCompany::NameMismatch => {
            tr!("The SEC lists this ticker under another company's name, so no filings are shown.")
        }
        NoCompany::TickerNotClaimed => {
            tr!("The company the SEC lists no longer claims this ticker, so no filings are shown.")
        }
    }
}
