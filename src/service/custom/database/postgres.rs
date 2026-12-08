//! A query against a PostgreSQL server, which is only ever asked to read: the transaction is
//! read-only, the statement is prepared (so it is one statement) and then run by the protocol that
//! gives every value as text.
//!
//! The one connection a run makes goes through the app's proxy setting. Beyond this computer it is
//! encrypted and the server's certificate is checked against the system's roots, unless the user
//! allowed a plain connection.

use super::{RUN_LIMIT, Table};
use crate::service::custom::import::{Gate, ImportError};
use crate::service::net::ws;
use degenview_data::database::{self, DatabaseSettings, Engine};
use futures_util::StreamExt;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{ChannelBinding, TlsConnect};
use tokio_postgres::{Client, Connection, NoTls, SimpleQueryMessage};
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::ring};
use tokio_rustls::{TlsConnector, client};

pub(super) fn run(
    settings: &DatabaseSettings,
    sql: &str,
    password: Option<&str>,
    gate: &Gate,
    most: usize,
) -> Result<Table, ImportError> {
    let Engine::Postgres {
        host,
        port,
        database,
        user,
        ..
    } = &settings.engine
    else {
        return Err(ImportError::NotAFile);
    };
    let mut config = tokio_postgres::Config::new();
    config
        .user(user)
        .dbname(database)
        .application_name("DegenView")
        // Never "prefer", which goes on in the clear when the server offers no encryption.
        .ssl_mode(if settings.encrypts() {
            SslMode::Require
        } else {
            SslMode::Disable
        });
    if let Some(password) = password {
        config.password(password);
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let (socket, _) = ws::dial(bare, *port).map_err(ImportError::Network)?;
    socket.set_nonblocking(true)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let work = async {
            let socket = TcpStream::from_std(socket)?;
            if settings.encrypts() {
                let name = ServerName::try_from(bare.to_owned())
                    .map_err(|_| ImportError::Network("not a server name".to_owned()))?;
                let tls = Tls {
                    config: tls_config()?,
                    name,
                };
                let (client, connection) = config.connect_raw(socket, tls).await.map_err(said)?;
                session(client, connection, sql, gate, most).await
            } else {
                let (client, connection) = config.connect_raw(socket, NoTls).await.map_err(said)?;
                session(client, connection, sql, gate, most).await
            }
        };
        tokio::time::timeout(RUN_LIMIT, work)
            .await
            .map_err(|_| ImportError::Network("the database did not answer in time".to_owned()))?
    })
}

/// Runs the query on a connection just made, and ends it.
async fn session<S, T>(
    client: Client,
    connection: Connection<S, T>,
    sql: &str,
    gate: &Gate,
    most: usize,
) -> Result<Table, ImportError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    T: tokio_postgres::tls::TlsStream + Unpin + Send + 'static,
{
    let connection = tokio::spawn(connection);
    let table = ask(&client, sql, gate, most).await;
    // Told goodbye where the answer was read to its end; otherwise cut off, not read out.
    if table.as_ref().is_ok_and(|table| !table.cut) {
        drop(client);
        let _ = connection.await;
    } else {
        connection.abort();
    }
    table
}

async fn ask(client: &Client, sql: &str, gate: &Gate, most: usize) -> Result<Table, ImportError> {
    // The server stops the statement itself a little before this side gives up.
    let timeout = RUN_LIMIT.as_millis().saturating_sub(2_000);
    client
        .batch_execute(&format!(
            "SET statement_timeout = {timeout}; SET DateStyle = 'ISO'; BEGIN READ ONLY"
        ))
        .await
        .map_err(said)?;
    let prepared = client.prepare(sql).await.map_err(said)?;
    let columns: Vec<String> = prepared
        .columns()
        .iter()
        .map(|column| column.name().to_owned())
        .collect();
    database::check_columns(&columns)?;
    let mut table = Table::new(columns);
    let mut messages = std::pin::pin!(client.simple_query_raw(sql).await.map_err(said)?);
    while let Some(message) = messages.next().await {
        if let SimpleQueryMessage::Row(row) = message.map_err(said)? {
            if gate.is_closed() {
                return Err(ImportError::Stopped);
            }
            let values = (0..row.len())
                .map(|index| {
                    row.try_get(index)
                        .map(|text| text.map_or(serde_json::Value::Null, Into::into))
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(said)?;
            if !table.push(values, most) {
                break;
            }
        }
    }
    Ok(table)
}

/// What went wrong, in the server's words where it gave some. They hold no password.
fn said(error: tokio_postgres::Error) -> ImportError {
    if let Some(from_server) = error.as_db_error() {
        let message = from_server.message().to_owned();
        // Class 28: the sign-in was refused.
        return if from_server.code().code().starts_with("28") {
            ImportError::SignIn(message)
        } else {
            ImportError::Query(message)
        };
    }
    let cause = std::error::Error::source(&error).map(ToString::to_string);
    let text = match cause {
        Some(cause) => format!("{error}: {cause}"),
        None => error.to_string(),
    };
    if text.contains("password") {
        ImportError::SignIn(text)
    } else {
        ImportError::Network(text)
    }
}

fn tls_config() -> Result<Arc<ClientConfig>, ImportError> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|error| ImportError::Network(error.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

struct Tls {
    config: Arc<ClientConfig>,
    name: ServerName<'static>,
}

impl TlsConnect<TcpStream> for Tls {
    type Stream = Encrypted;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Encrypted>> + Send>>;

    fn connect(self, stream: TcpStream) -> Self::Future {
        Box::pin(async move {
            TlsConnector::from(self.config)
                .connect(self.name, stream)
                .await
                .map(Encrypted)
        })
    }
}

struct Encrypted(client::TlsStream<TcpStream>);

impl tokio_postgres::tls::TlsStream for Encrypted {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

impl AsyncRead for Encrypted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(context, buffer)
    }
}

impl AsyncWrite for Encrypted {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, buffer)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context)
    }
}
