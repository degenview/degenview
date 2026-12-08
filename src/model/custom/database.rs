//! A database being set up: where it is and what to ask it, as typed.

use super::web::{self, Asked, FormProblem, Secret};
use degenview_data::database::{DatabaseSettings, Engine};
use degenview_data::rest::MIN_EVERY_SECS;

const POSTGRES_PORT: u16 = 5432;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum EngineKind {
    #[default]
    Sqlite,
    Postgres,
}

impl EngineKind {
    pub const ALL: [Self; 2] = [Self::Sqlite, Self::Postgres];
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatabaseForm {
    pub engine: EngineKind,
    /// A SQLite file.
    pub path: String,
    pub host: String,
    pub port: String,
    pub database: String,
    pub user: String,
    pub signs_in: bool,
    /// Typed now; empty keeps what is stored.
    pub password: Secret,
    /// No encryption to another computer.
    pub allow_plain: bool,
    pub query: String,
    pub every_secs: String,
    /// Where the first run starts, as an ISO 8601 date or time.
    pub from: String,
}

impl Default for DatabaseForm {
    fn default() -> Self {
        Self {
            engine: EngineKind::Sqlite,
            path: String::new(),
            host: String::new(),
            port: POSTGRES_PORT.to_string(),
            database: String::new(),
            user: String::new(),
            signs_in: true,
            password: Secret::default(),
            allow_plain: false,
            query: String::new(),
            every_secs: "60".to_owned(),
            from: String::new(),
        }
    }
}

impl DatabaseForm {
    pub fn of(settings: &DatabaseSettings) -> Self {
        let mut form = Self {
            query: settings.query.clone(),
            every_secs: settings.every_secs.to_string(),
            from: settings.from_ms.map(web::time_text).unwrap_or_default(),
            ..Self::default()
        };
        match &settings.engine {
            Engine::Sqlite { path } => form.path.clone_from(path),
            Engine::Postgres {
                host,
                port,
                database,
                user,
                password,
                allow_plain,
            } => {
                form.engine = EngineKind::Postgres;
                form.host.clone_from(host);
                form.port = port.to_string();
                form.database.clone_from(database);
                form.user.clone_from(user);
                form.signs_in = *password;
                form.allow_plain = *allow_plain;
            }
        }
        form
    }

    /// As [`Self::of`], from a file someone may have written for another purpose: what weakens
    /// the connection is not taken from it.
    pub fn from_file(settings: &DatabaseSettings) -> Self {
        Self {
            allow_plain: false,
            ..Self::of(settings)
        }
    }

    pub fn settings(&self) -> Result<Asked, FormProblem> {
        let every_secs = match self.every_secs.trim().parse::<u64>() {
            Ok(seconds) if seconds >= MIN_EVERY_SECS => seconds,
            _ => return Err(FormProblem::Every),
        };
        let engine = match self.engine {
            EngineKind::Sqlite => Engine::Sqlite {
                path: self.path.trim().to_owned(),
            },
            EngineKind::Postgres => Engine::Postgres {
                host: self.host.trim().to_owned(),
                port: self
                    .port
                    .trim()
                    .parse()
                    .ok()
                    .filter(|port| *port != 0)
                    .ok_or(FormProblem::Port)?,
                database: self.database.trim().to_owned(),
                user: self.user.trim().to_owned(),
                password: self.signs_in,
                allow_plain: self.allow_plain,
            },
        };
        let settings = DatabaseSettings {
            engine,
            query: self.query.trim().to_owned(),
            every_secs,
            from_ms: web::start(&self.from)?,
        };
        settings.validate().map_err(FormProblem::Database)?;
        Ok(Asked::Database(settings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_data::database::DatabaseError;

    #[test]
    fn a_form_reads_back_as_the_database_it_was_made_from() {
        let mut form = DatabaseForm {
            path: "/data/prices.db".to_owned(),
            query: "SELECT at, price FROM p".to_owned(),
            from: "2024-03-05".to_owned(),
            ..DatabaseForm::default()
        };
        for engine in EngineKind::ALL {
            form.engine = engine;
            form.host = "db.test".to_owned();
            form.database = "markets".to_owned();
            form.user = "reader".to_owned();
            let Ok(Asked::Database(settings)) = form.settings() else {
                panic!("{engine:?}: {:?}", form.settings());
            };
            assert_eq!(
                DatabaseForm::of(&settings).settings(),
                Ok(Asked::Database(settings)),
                "{engine:?}"
            );
        }
    }

    #[test]
    fn what_is_wrong_is_said_and_a_file_does_not_bring_a_plain_connection() {
        let mut form = DatabaseForm {
            engine: EngineKind::Postgres,
            host: "db.test".to_owned(),
            database: "markets".to_owned(),
            user: "reader".to_owned(),
            allow_plain: true,
            query: "DROP TABLE p".to_owned(),
            password: Secret("s3cret".to_owned()),
            ..DatabaseForm::default()
        };
        assert!(!format!("{form:?}").contains("s3cret"));
        assert_eq!(
            form.settings(),
            Err(FormProblem::Database(DatabaseError::NotASelect))
        );
        form.query = "SELECT 1".to_owned();
        form.port = "0".to_owned();
        assert_eq!(form.settings(), Err(FormProblem::Port));
        form.port = "6543".to_owned();
        let Ok(Asked::Database(settings)) = form.settings() else {
            panic!("{:?}", form.settings());
        };
        assert!(!settings.encrypts());
        assert!(!DatabaseForm::from_file(&settings).allow_plain);
    }
}
