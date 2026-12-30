//! FOREX.com's login and how its market names are written as ids.

/// The FOREX.com username, password and AppKey, as one login. The AppKey is issued by StoneX to
/// each customer who asks for API access. How the login is stored is the keychain's business
/// (`service::keychain::api_keys`); its `Debug` leaves the password and the AppKey out.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct ForexComCredentials {
    pub username: String,
    pub password: String,
    pub app_key: String,
}

impl ForexComCredentials {
    /// Without the spaces and line breaks a paste brings. A password may hold spaces of its own,
    /// so only its line breaks are cut.
    pub fn trimmed(&self) -> Self {
        Self {
            username: self.username.trim().to_owned(),
            password: self.password.trim_matches(['\r', '\n']).to_owned(),
            app_key: self.app_key.trim().to_owned(),
        }
    }

    pub fn is_complete(&self) -> bool {
        !self.username.trim().is_empty()
            && !self.password.is_empty()
            && !self.app_key.trim().is_empty()
    }
}

impl std::fmt::Debug for ForexComCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForexComCredentials")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// The id of the market FOREX.com names `name`: capitals, each run of anything but letters and
/// digits written as one `_` (`EUR/USD` is `EUR_USD`, `Germany 40` is `GERMANY_40`). An id holds
/// no `/`, space or bracket, which formulas and watchlist text read as their own.
pub fn market_id(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_market_name_is_filed_without_the_characters_a_formula_reads() {
        for (name, id) in [
            ("EUR/USD", "EUR_USD"),
            ("Germany 40", "GERMANY_40"),
            ("US SP 500", "US_SP_500"),
            (" XAU/USD ", "XAU_USD"),
            ("EUR_USD", "EUR_USD"),
        ] {
            assert_eq!(market_id(name), id, "{name}");
        }
    }

    #[test]
    fn a_login_keeps_its_secrets_out_of_debug_text() {
        let login = ForexComCredentials {
            username: "DA000001".into(),
            password: "hunter22".into(),
            app_key: "key-123".into(),
        };
        let text = format!("{login:?}");
        assert!(
            !text.contains("hunter22") && !text.contains("key-123"),
            "{text}"
        );
    }
}
