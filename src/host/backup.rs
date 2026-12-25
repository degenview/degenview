use crate::service::{
    notify::Notify,
    system::file_dialog,
    work_queue::{Pending, SNAPSHOTS},
};
use crate::store::backup::{Error, Passphrase};
use crate::store::{
    SharedStore,
    backup::{self, Review},
};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub(crate) enum Command {
    Choose,
    Export(Passphrase),
    Review(PathBuf, Passphrase),
    Restore(Box<Review>),
    Restart,
}

#[derive(Default)]
pub(crate) enum Page {
    #[default]
    Start,
    Export,
    Unlock(PathBuf),
    Review(Box<Review>),
    Working,
    Saved(PathBuf),
    Failed(Error),
}

#[derive(Default)]
pub(crate) struct View {
    pub open: bool,
    pub page: Page,
    pub secret: Passphrase,
    pub repeat: Passphrase,
    command: Option<Command>,
}

impl View {
    pub fn submit(&mut self, command: Command) {
        self.command = Some(command);
        self.page = Page::Working;
        self.secret = Passphrase::default();
        self.repeat = Passphrase::default();
    }

    pub fn needs_root(&self) -> bool {
        !self.open || self.command.is_some()
    }

    pub fn cancel(&mut self) {
        let open = self.open;
        *self = Self {
            open,
            ..Self::default()
        };
    }
}

enum Outcome {
    Chosen(Option<PathBuf>),
    Exported(Option<PathBuf>),
    Review(Box<Review>),
    Restored(std::fs::File),
}

pub(crate) enum Completion {
    Restart,
    Updated,
}

#[derive(Default)]
pub(crate) struct Host {
    pub view: Arc<Mutex<View>>,
    frozen: Arc<AtomicBool>,
    job: Option<Pending<Result<Outcome, Error>>>,
    replacing: bool,
    // Keep queued old-process writers out until the app has restarted.
    restart_lease: Option<std::fs::File>,
}

impl Host {
    pub fn freeze_flag(&self) -> Arc<AtomicBool> {
        self.frozen.clone()
    }

    pub fn frozen(&self) -> bool {
        self.frozen.load(Ordering::Acquire)
    }

    pub fn take_request(&self) -> Option<Command> {
        lock(&self.view).command.take()
    }

    pub fn failed(&mut self, error: Error) {
        lock(&self.view).page = Page::Failed(error);
    }

    pub fn start(&mut self, ctx: &egui::Context, store: SharedStore, command: Command) {
        let ctx = ctx.clone();
        let notify = Notify::new(move || ctx.request_repaint_of(egui::ViewportId::ROOT));
        self.replacing = matches!(command, Command::Restore(_));
        self.frozen.store(true, Ordering::Release);
        self.job = Some(SNAPSHOTS.start(Some(notify), move || {
            let directory = crate::paths::data_dir().ok_or(Error::Content)?;
            use crate::i18n::tr;
            match command {
                Command::Choose => Ok(Outcome::Chosen(file_dialog::choose_backup(tr!(
                    "Choose a backup"
                )))),
                Command::Export(passphrase) => {
                    let now = crate::clock::now_ms();
                    let offset = crate::service::system::timezone::local_utc_offset_secs(now);
                    let date = crate::format::timestamp_with_offset(now, offset);
                    let date = date.split_whitespace().next().unwrap_or(&date);
                    let name = format!("DegenView-{date}.dgvbackup");
                    let path = file_dialog::save_backup(tr!("Save encrypted backup"), &name);
                    if let Some(path) = &path {
                        backup::export(&directory, &store, path, &passphrase)?;
                    }
                    Ok(Outcome::Exported(path))
                }
                Command::Review(path, passphrase) => {
                    let mut review = backup::review(&directory, &store, path, passphrase)?;
                    review.missing_credentials = review
                        .sources()
                        .into_iter()
                        .filter(|source| {
                            crate::service::keychain::api_keys::sample_key(*source)
                                .is_some_and(|stamp| stamp.configured != Some(true))
                        })
                        .collect();
                    Ok(Outcome::Review(Box::new(review)))
                }
                Command::Restore(review) => {
                    backup::restore(&directory, &store, *review).map(Outcome::Restored)
                }
                Command::Restart => unreachable!(),
            }
        }));
    }

    pub fn poll(&mut self) -> Option<Completion> {
        let replacing = self.replacing;
        let result = self.job.as_mut()?.poll_or(|| {
            if replacing {
                Err(Error::Recovery(
                    crate::paths::data_dir().unwrap_or_default(),
                ))
            } else {
                Err(Error::Content)
            }
        })?;
        self.job = None;

        let fatal = replacing && matches!(result, Err(Error::Recovery(_)));
        let page = match result {
            Ok(Outcome::Chosen(Some(input))) => Page::Unlock(input),
            Ok(Outcome::Chosen(None) | Outcome::Exported(None)) => Page::Start,
            Ok(Outcome::Exported(Some(path))) => Page::Saved(path),
            Ok(Outcome::Review(review)) => Page::Review(review),
            Ok(Outcome::Restored(lease)) => {
                self.restart_lease = Some(lease);
                return Some(Completion::Restart);
            }
            Err(error) => Page::Failed(error),
        };
        if !fatal {
            self.frozen.store(false, Ordering::Release);
        }
        lock(&self.view).page = page;
        Some(Completion::Updated)
    }
}
