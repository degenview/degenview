//! The Pine Studio's side of the profiler: the key a profile has to match, starting a run on the
//! open script and the preview chart's bars, and routing the toolbar, the drawer and the keyboard
//! to the [`Profiler`](super::Profiler).

use std::sync::Arc;

use eframe::egui;

use super::ProfileKey;
use super::ui::Action;
use crate::host::main_window_notify;
use crate::i18n::tr;
use crate::model::pine::script::{CompileStatus, ScriptType};
use crate::pine_studio::PineStudio;
use crate::pine_studio::commands::Cmd;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::shortcut;
use degenview_pine::profile::ProfileConfig;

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
            .run_bars()?
            .identity(&open.editor.source, crate::clock::now_ms());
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
        let feed = self
            .run_bars()
            .and_then(|bars| bars.feed(crate::clock::now_ms()));
        let Some(feed) = feed else {
            self.profiler
                .wait(tr!("The chart has no bars yet. Wait for it to load."));
            return;
        };
        let mut config = ProfileConfig::new(source.clone(), feed.symbol, feed.bars, feed.now_ms);
        config.inputs = feed.inputs;
        config.visible_range = feed.visible_range;
        config.theme = Some(feed.theme);
        config.timeframe = feed.timeframe;
        config.libraries = Box::new(LibraryRegistry);
        config.security_data = Some(Box::new(
            crate::host::pine::KlineSecurityDataProvider::default(),
        ));
        let done = main_window_notify(ctx);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || done.notify());
        // A refusal to start is kept by the profiler and shown in its place.
        let _ = self.profiler.begin(key, &source, feed.label, config, wake);
    }
}
