//! The Studio's side of the profiler: the key a profile has to match, starting a run on the open
//! script and the preview chart's bars, and routing the toolbar, the drawer and the keyboard to the
//! [`Profiler`](super::Profiler).

use std::sync::Arc;

use eframe::egui;

use super::ProfileKey;
use super::ui::Action;
use crate::i18n::tr;
use crate::model::pine::script::{CompileStatus, ScriptLanguage, ScriptType};
use crate::pine_studio::PineStudio;
use crate::pine_studio::commands::Cmd;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::shortcut;

impl From<Action> for Cmd {
    fn from(action: Action) -> Self {
        match action {
            Action::Toggle => Self::ProfilerToggle,
            Action::Run => Self::ProfilerRun,
            Action::Cancel => Self::ProfilerCancel,
            Action::Reveal(line) => Self::RevealLine(line),
        }
    }
}

impl PineStudio {
    /// What a profile of the open script would have to be of to be current, now.
    fn profiler_key(&self) -> Option<ProfileKey> {
        let open = self.open.as_ref()?;
        let run = self
            .preview
            .run_identity(&open.editor.source, crate::clock::now_ms());
        Some(ProfileKey::new(&open.id, &open.editor.source, run))
    }

    /// Once a frame, before anything is drawn: the key is brought up to date (only while the
    /// profiler is on, so an unused profiler hashes nothing), a finished run is read, and a run that
    /// should start by itself does.
    pub(in crate::pine_studio) fn profiler_frame(&mut self, ctx: &egui::Context) {
        if !self.profiler.is_on() {
            self.profiler_now = None;
            return;
        }
        self.profiler_now = self.profiler_key();
        if let Some(key) = &self.profiler_now {
            self.profiler.text_changed(key);
        }
        if self.profiler.poll() {
            ctx.request_repaint();
        }
        if self.profiler.wants_start() && self.open.is_some() {
            self.profiler_start(ctx);
        }
        if let Some(wait) = self.profiler.wants_frames() {
            ctx.request_repaint_after(wait);
        }
    }

    pub(in crate::pine_studio) fn profiler_shortcuts(&mut self, ctx: &egui::Context) {
        if self.open.is_some() && ctx.input(|input| shortcut::PROFILER_TOGGLE.peek(input)) {
            self.cmds.push(Cmd::ProfilerToggle);
        }
    }

    pub(in crate::pine_studio) fn profiler_toggle(&mut self) {
        if self.profiler.is_on() {
            self.profiler.disable();
            self.profiler_now = None;
        } else if self.open.is_some() {
            self.profiler.enable();
            // The drawer shows the result; the person asked to see it.
            self.prefs.drawer_tab = crate::pine_studio::library::prefs::DrawerTab::Profile;
            self.prefs.drawer_open = true;
        }
    }

    /// Profiles the text in the editor on the preview chart's bars, ending a run in flight. The
    /// run is a thread of its own over a frozen copy of the bars: nothing it does reaches the
    /// preview, a chart, an alert or an order.
    pub(in crate::pine_studio) fn profiler_start(&mut self, ctx: &egui::Context) {
        if !self.profiler.is_on() {
            return;
        }
        let Some(key) = self.profiler_key() else {
            return;
        };
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let language = open.language;
        if open.script_type == ScriptType::Library {
            self.profiler.refuse(
                key,
                tr!("A library exports functions; there is nothing to run."),
                true,
            );
            return;
        }
        if open.editor.compile_pending() {
            self.profiler
                .wait(tr!("Waiting for the script to compile."));
            return;
        }
        if open.editor.status == CompileStatus::Error {
            self.profiler.refuse(
                key,
                tr!("The script has errors. Fix them to profile it."),
                true,
            );
            return;
        }
        let source = open.editor.source.clone();
        let Some(feed) = self.preview.debug_feed(crate::clock::now_ms()) else {
            self.profiler.wait(tr!(
                "The preview chart has no bars yet. Wait for it to load."
            ));
            return;
        };
        let config = match language {
            ScriptLanguage::Pine => {
                let mut config = degenview_pine::profile::ProfileConfig::new(
                    source.clone(),
                    feed.symbol,
                    feed.bars,
                    feed.now_ms,
                );
                config.inputs = feed.inputs;
                config.visible_range = feed.visible_range;
                config.theme = Some(feed.theme);
                config.timeframe = feed.timeframe;
                config.libraries = Box::new(LibraryRegistry);
                config.security_data = Some(Box::new(
                    crate::host::pine::KlineSecurityDataProvider::default(),
                ));
                super::ProfileConfig::from_pine(config)
            }
            ScriptLanguage::Mql5 => {
                let setup = self.mql_profile_setup(ctx);
                let resolver = |path: &str, _including: &str| -> Option<String> {
                    let name = path
                        .rsplit(['/', '\\'])
                        .next()
                        .filter(|name| !name.is_empty())?;
                    setup
                        .scripts_dir
                        .as_ref()
                        .and_then(|dir| std::fs::read_to_string(dir.join(name)).ok())
                };
                let options = degenview_mql::ParseOptions {
                    files: &resolver,
                    root_name: "indicator.mq5",
                    ..degenview_mql::ParseOptions::default()
                };
                let started = std::time::Instant::now();
                let parsed = degenview_mql::parse(&source, &options);
                let checked = parsed.check();
                let first_error = parsed
                    .diagnostics
                    .iter()
                    .chain(checked.diagnostics.iter())
                    .find(|diagnostic| diagnostic.is_error())
                    .cloned();
                let map_for_events = parsed.source_map.clone();
                if let Some(error) = first_error {
                    let mapped = crate::host::mql::compile::map_diagnostic(
                        &error,
                        &parsed.source_map,
                        &source,
                    );
                    self.profiler.refuse(key, &mapped.message, true);
                    return;
                }
                let lowered = degenview_mql::lower(checked.program);
                let metadata = lowered.indicator.clone();
                let compile_ns = started.elapsed().as_nanos() as u64;
                let host = crate::host::mql::build_session_host(
                    &feed.bars,
                    &source,
                    &feed.symbol,
                    feed.timeframe,
                    feed.now_ms,
                    &feed.inputs,
                    setup.custom_sources,
                    setup.custom_files,
                );
                let mut config = degenview_mql::profile::ProfileConfig::new(
                    source.clone(),
                    lowered,
                    parsed.source_map,
                    host,
                );
                config.inputs = crate::host::mql::debug_inputs(&metadata, &feed.inputs);
                config.bar_count = feed.bars.len() as u64;
                config.compile_ns = compile_ns;
                super::ProfileConfig::from_mql(config, map_for_events, source.clone())
            }
        };
        let ctx = ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
        // A refusal to start is kept by the profiler and shown in its place.
        let _ = self
            .profiler
            .begin(key, &source, feed.label, language, config, wake);
    }

    fn mql_profile_setup(&self, ctx: &egui::Context) -> crate::pine_studio::debug::MqlSessionSetup {
        let sources = crate::ui::pine::script_catalog::scripts(ctx)
            .iter()
            .map(|script| (script.name.clone(), script.source.clone()))
            .collect();
        let files = (*crate::ui::pine::script_catalog::include_files(ctx)).clone();
        crate::pine_studio::debug::MqlSessionSetup {
            scripts_dir: self
                .script_store
                .as_ref()
                .map(|store| store.scripts_dir().to_path_buf()),
            custom_sources: sources,
            custom_files: files,
        }
    }
}
