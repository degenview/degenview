//! Settings ▸ Graphics: VSync and related display options, with Advanced for power users.

use crate::graphics::prefs::{BackendChoice, DisplaySync, FrameQueue, GraphicsPrefs};
use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card::{self, StatusMessage};
use crate::ui::settings::window::{section, status_message};
use crate::ui::theme;
use eframe::egui::{self, Sense};

/// What the page asks the host to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsAction {
    Save(GraphicsPrefs),
}

pub struct GraphicsInput<'a> {
    pub prefs: GraphicsPrefs,
    /// Adapter line from startup (`NVIDIA GeForce …`), if known.
    pub adapter: &'a str,
    /// Backend actually in use this launch (may differ from the saved choice until restart).
    pub active_backend: &'a str,
    /// The API choice this launch started with: the page asks for a restart while the saved one differs.
    pub started_with: BackendChoice,
}

#[derive(Default)]
pub struct GraphicsState {
    /// The draft shown on the page; loaded from the input when Settings opens the page.
    loaded: bool,
    draft: GraphicsPrefs,
    /// The saved prefs the draft was last aligned with.
    seen: GraphicsPrefs,
    /// Advanced section is open.
    advanced_open: bool,
    pub status: Option<StatusMessage>,
}

impl GraphicsState {
    fn sync(&mut self, saved: GraphicsPrefs) {
        if !self.loaded || self.seen != saved {
            self.loaded = true;
            self.seen = saved;
            self.draft = saved;
        }
    }

    fn save(&mut self, actions: &mut Vec<GraphicsAction>) {
        actions.push(GraphicsAction::Save(self.draft));
    }
}

/// Draws the page. Emits a save when a control changes.
pub fn body(
    ui: &mut egui::Ui,
    state: &mut GraphicsState,
    input: &GraphicsInput<'_>,
    actions: &mut Vec<GraphicsAction>,
) {
    body_with(ui, state, input, &BackendChoice::selectable(), actions);
}

/// `body` with the API choices this build offers named, so a test can draw the page of a platform
/// other than its own.
fn body_with(
    ui: &mut egui::Ui,
    state: &mut GraphicsState,
    input: &GraphicsInput<'_>,
    choices: &[BackendChoice],
    actions: &mut Vec<GraphicsAction>,
) {
    state.sync(input.prefs);

    section(ui, tr!("Mouse and display"), None, |ui| {
        let mut vsync = state.draft.display_sync.vsync_on();
        card::card(
            ui,
            Icon::GaugeHigh,
            tr!("VSync"),
            Some(tr!(
                "On locks drawing to the screen refresh. Off can feel snappier on some computers, but it may tear and use more power while something animates."
            )),
            |ui| {
                if card::switch(ui, &mut vsync) {
                    state.draft.display_sync = DisplaySync::from_vsync(vsync);
                    state.save(actions);
                }
            },
        );
    });

    ui.add_space(16.0);
    if advanced_toggle(ui, &mut state.advanced_open) {
        ui.add_space(12.0);
        advanced(ui, state, input, choices, actions);
    }

    if let Some(status) = &state.status {
        ui.add_space(12.0);
        status_message(ui, &status.text(), status.is_error);
    }
}

fn advanced_toggle(ui: &mut egui::Ui, open: &mut bool) -> bool {
    let label = if *open {
        tr!("Hide Advanced")
    } else {
        tr!("Advanced")
    };
    let response = ui.add(
        egui::Label::new(
            egui::RichText::new(label)
                .size(kit::size::SUBHEADLINE + 1.0)
                .underline()
                .color(theme::text_secondary()),
        )
        .selectable(false)
        .sense(Sense::click()),
    );
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        *open = !*open;
    }
    *open
}

fn advanced(
    ui: &mut egui::Ui,
    state: &mut GraphicsState,
    input: &GraphicsInput<'_>,
    choices: &[BackendChoice],
    actions: &mut Vec<GraphicsAction>,
) {
    section(
        ui,
        tr!("Feel"),
        Some(tr!(
            "Fine-tune how frames are queued. Most people can leave these alone."
        )),
        |ui| {
            let options: [(FrameQueue, &str); 2] =
                FrameQueue::ALL.map(|queue| (queue, queue_title(queue)));
            let mut queue = state.draft.frame_queue;
            card::card(
                ui,
                Icon::Layers,
                tr!("Buffering"),
                Some(queue_hint(queue)),
                |ui| {
                    kit::segmented(
                        ui,
                        egui::Id::unique("graphics-buffering"),
                        &options,
                        &mut queue,
                    );
                    if queue != state.draft.frame_queue {
                        state.draft.frame_queue = queue;
                        state.save(actions);
                    }
                },
            );
        },
    );

    // macOS has one renderer: nothing to choose.
    if choices.len() > 1 {
        ui.add_space(22.0);
        section(
            ui,
            tr!("Graphics API"),
            Some(tr!(
                "Which API starts the app first. A change needs a restart; if it cannot start, the app falls back to another."
            )),
            |ui| {
                let labels: Vec<String> = choices
                    .iter()
                    .map(|choice| backend_title(*choice).to_owned())
                    .collect();
                let selected = choices
                    .iter()
                    .position(|choice| *choice == state.draft.backend)
                    .unwrap_or(0);
                card::card(
                    ui,
                    Icon::Sliders,
                    tr!("API"),
                    Some(tr!(
                        "Only change this if the app fails to start or still feels wrong."
                    )),
                    |ui| {
                        if let Some(index) =
                            kit::menu_picker_fitted(ui, 120.0, &labels, selected, true)
                        {
                            let next = choices[index];
                            if next != state.draft.backend {
                                state.draft.backend = next;
                                state.save(actions);
                            }
                        }
                    },
                );
                if state.draft.backend != input.started_with {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr!("Restart DegenView to use the new graphics API."))
                            .size(kit::size::CAPTION)
                            .color(theme::text_secondary()),
                    );
                }
            },
        );
    }

    if !input.adapter.is_empty() || !input.active_backend.is_empty() {
        ui.add_space(22.0);
        section(ui, tr!("This computer"), None, |ui| {
            if !input.adapter.is_empty() {
                card::card(
                    ui,
                    Icon::InfoCircle,
                    tr!("GPU"),
                    Some(input.adapter),
                    |_| {},
                );
            }
            if !input.active_backend.is_empty() {
                ui.add_space(8.0);
                card::card(
                    ui,
                    Icon::CheckCircleFill,
                    tr!("In use"),
                    Some(input.active_backend),
                    |_| {},
                );
            }
        });
    }
}

fn queue_title(queue: FrameQueue) -> &'static str {
    match queue {
        FrameQueue::One => tr!("Snappy"),
        FrameQueue::Two => tr!("Smoother"),
    }
}

fn queue_hint(queue: FrameQueue) -> &'static str {
    match queue {
        FrameQueue::One => tr!("Keeps the mouse feeling immediate."),
        FrameQueue::Two => {
            tr!("Can look smoother when the GPU is busy, but the mouse may feel heavier.")
        }
    }
}

/// API names are the vendors' own and stay as written; only "Automatic" is ours.
fn backend_title(choice: BackendChoice) -> &'static str {
    match choice {
        BackendChoice::Automatic => tr!("Automatic"),
        BackendChoice::Dx12 => "DirectX 12",
        BackendChoice::OpenGl => "OpenGL",
        BackendChoice::Vulkan => "Vulkan",
        BackendChoice::Metal => "Metal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use crate::ui::render_tests::Screen;
    use crate::ui::trade::pseudo_text::{painted, painted_boxes};

    /// The page's room in the Settings window at its smallest.
    const WIDTH: f32 =
        crate::ui::settings::window::MIN_SIZE.x - crate::ui::settings::window::SIDEBAR_WIDTH;

    fn input(prefs: GraphicsPrefs, started_with: BackendChoice) -> GraphicsInput<'static> {
        GraphicsInput {
            prefs,
            adapter: "NVIDIA GeForce GTX 1660 Ti",
            active_backend: "Dx12",
            started_with,
        }
    }

    /// Two choices, as on Windows and Linux; macOS offers one and hides the card.
    const CHOICES: &[BackendChoice] = &[
        BackendChoice::Automatic,
        BackendChoice::OpenGl,
        BackendChoice::Vulkan,
    ];

    fn draw(
        state: &mut GraphicsState,
        input: &GraphicsInput<'_>,
    ) -> (eframe::egui::FullOutput, Vec<GraphicsAction>) {
        let mut screen = Screen::new(egui::vec2(WIDTH, 1_400.0));
        let mut actions = Vec::new();
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(Vec::new(), |ui| {
                body_with(ui, state, input, CHOICES, &mut actions)
            }));
        }
        (last.expect("a frame"), actions)
    }

    /// Every message goes through `tr!` and fits the page however long its translation is; what is
    /// left bare is the vendors' API names and this computer's own GPU line.
    #[test]
    fn the_page_is_translated_and_fits_in_the_pseudo_locale() {
        with_locale(Locale::PSEUDO, || {
            let mut state = GraphicsState {
                advanced_open: true,
                ..GraphicsState::default()
            };
            let (output, _) = draw(
                &mut state,
                &input(GraphicsPrefs::default(), BackendChoice::Automatic),
            );
            for (text, rect) in painted_boxes(&output) {
                assert!(
                    rect.right() <= WIDTH,
                    "{text:?} runs past the page: {rect:?}"
                );
            }
            let bare = ["DirectX 12", "OpenGL", "Vulkan", "Metal", "NVIDIA", "Dx12"];
            for text in painted(&output) {
                let words = text.chars().any(char::is_alphabetic);
                let translated = text.trim_start().starts_with('[');
                let vendor = bare.iter().any(|name| text.contains(name));
                assert!(
                    !words || translated || vendor,
                    "{text:?} was never put through tr!"
                );
            }
        });
    }

    #[test]
    fn the_restart_note_shows_while_the_saved_api_differs_from_the_running_one() {
        let note = "Restart DegenView to use the new graphics API.";
        let mut state = GraphicsState {
            advanced_open: true,
            ..GraphicsState::default()
        };
        let chosen = GraphicsPrefs {
            backend: BackendChoice::Vulkan,
            ..GraphicsPrefs::default()
        };
        let (output, _) = draw(&mut state, &input(chosen, BackendChoice::Automatic));
        assert!(painted(&output).iter().any(|text| text == note));

        // Frames later, with the choice saved, it is still there: it is not a one-frame message.
        let (output, _) = draw(&mut state, &input(chosen, BackendChoice::Automatic));
        assert!(painted(&output).iter().any(|text| text == note));

        // After a restart the running API is the choice.
        let mut state = GraphicsState {
            advanced_open: true,
            ..GraphicsState::default()
        };
        let (output, _) = draw(&mut state, &input(chosen, BackendChoice::Vulkan));
        assert!(!painted(&output).iter().any(|text| text == note));
    }

    #[test]
    fn the_page_saves_nothing_until_a_control_changes() {
        let mut state = GraphicsState {
            advanced_open: true,
            ..GraphicsState::default()
        };
        let (_, actions) = draw(
            &mut state,
            &input(GraphicsPrefs::default(), BackendChoice::Automatic),
        );
        assert!(actions.is_empty());
    }

    #[test]
    fn a_saved_change_from_elsewhere_replaces_the_draft() {
        let mut state = GraphicsState::default();
        let _ = draw(
            &mut state,
            &input(GraphicsPrefs::default(), BackendChoice::Automatic),
        );
        let off = GraphicsPrefs {
            display_sync: DisplaySync::Off,
            ..GraphicsPrefs::default()
        };
        let _ = draw(&mut state, &input(off, BackendChoice::Automatic));
        assert_eq!(state.draft, off);
    }

    #[test]
    fn a_platform_with_one_renderer_has_no_api_card() {
        let mut state = GraphicsState {
            advanced_open: true,
            ..GraphicsState::default()
        };
        let mut screen = Screen::new(egui::vec2(WIDTH, 1_400.0));
        let given = input(GraphicsPrefs::default(), BackendChoice::Automatic);
        let mut actions = Vec::new();
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(Vec::new(), |ui| {
                body_with(
                    ui,
                    &mut state,
                    &given,
                    &[BackendChoice::Automatic],
                    &mut actions,
                )
            }));
        }
        let texts = painted(&last.expect("a frame"));
        assert!(!texts.iter().any(|text| text == "Graphics API"));
        assert!(texts.iter().any(|text| text == "Buffering"));
    }

    /// One frame of the page with `events`, as a real mouse delivers them: a frame each.
    fn frame(
        screen: &mut Screen,
        state: &mut GraphicsState,
        input: &GraphicsInput<'_>,
        events: Vec<egui::Event>,
        actions: &mut Vec<GraphicsAction>,
    ) -> eframe::egui::FullOutput {
        screen.run(events, |ui| body_with(ui, state, input, CHOICES, actions))
    }

    /// One left click at `at`: the pointer arrives, the button goes down, the button comes up.
    fn click(
        screen: &mut Screen,
        state: &mut GraphicsState,
        input: &GraphicsInput<'_>,
        at: egui::Pos2,
        actions: &mut Vec<GraphicsAction>,
    ) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerMoved(at), button(true), button(false)],
            Vec::new(),
        ] {
            frame(screen, state, input, events, actions);
        }
    }

    /// Frames until the layout stops moving: the first frames size the wrapped text.
    fn settle(
        screen: &mut Screen,
        state: &mut GraphicsState,
        input: &GraphicsInput<'_>,
        actions: &mut Vec<GraphicsAction>,
    ) -> eframe::egui::FullOutput {
        let mut last = frame(screen, state, input, Vec::new(), actions);
        for _ in 0..3 {
            last = frame(screen, state, input, Vec::new(), actions);
        }
        last
    }

    /// The VSync switch: the one 36 × 20 rounded rectangle the page paints.
    fn switch_centre(output: &eframe::egui::FullOutput) -> egui::Pos2 {
        fn find(shape: &egui::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Rect(rect)
                    if (rect.rect.width() - 36.0).abs() < 0.5
                        && (rect.rect.height() - 20.0).abs() < 0.5 =>
                {
                    Some(rect.rect.center())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(find),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|clipped| find(&clipped.shape))
            .expect("the page paints the switch")
    }

    fn centre_of(output: &eframe::egui::FullOutput, text: &str) -> egui::Pos2 {
        painted_boxes(output)
            .into_iter()
            .find(|(painted, _)| painted == text)
            .unwrap_or_else(|| panic!("{text:?} is not on the page"))
            .1
            .center()
    }

    /// A click on "Advanced" opens it once and the next closes it: one click is one toggle.
    #[test]
    fn one_click_on_advanced_is_one_toggle() {
        let mut screen = Screen::new(egui::vec2(WIDTH, 1_400.0));
        let mut state = GraphicsState::default();
        let given = input(GraphicsPrefs::default(), BackendChoice::Automatic);
        let mut actions = Vec::new();
        let output = settle(&mut screen, &mut state, &given, &mut actions);
        let at = centre_of(&output, "Advanced");
        assert!(!state.advanced_open);
        click(&mut screen, &mut state, &given, at, &mut actions);
        assert!(state.advanced_open, "the click opened it");
        let output = settle(&mut screen, &mut state, &given, &mut actions);
        let at = centre_of(&output, "Hide Advanced");
        click(&mut screen, &mut state, &given, at, &mut actions);
        assert!(!state.advanced_open, "the next click closed it");
        assert!(actions.is_empty(), "opening Advanced saves nothing");
    }

    /// A click on the VSync switch saves once, with VSync off; the same click again saves it on.
    #[test]
    fn one_click_on_the_vsync_switch_is_one_save() {
        let mut screen = Screen::new(egui::vec2(WIDTH, 1_400.0));
        let mut state = GraphicsState::default();
        let mut given = input(GraphicsPrefs::default(), BackendChoice::Automatic);
        let mut actions = Vec::new();
        let output = settle(&mut screen, &mut state, &given, &mut actions);
        let at = switch_centre(&output);

        click(&mut screen, &mut state, &given, at, &mut actions);
        let off = GraphicsPrefs {
            display_sync: DisplaySync::Off,
            ..GraphicsPrefs::default()
        };
        assert_eq!(actions, [GraphicsAction::Save(off)]);

        // The host saved it: the page now shows what was saved, and the same click undoes it.
        given.prefs = off;
        actions.clear();
        click(&mut screen, &mut state, &given, at, &mut actions);
        assert_eq!(actions, [GraphicsAction::Save(GraphicsPrefs::default())]);
    }

    /// One click on "Snappy" saves one frame in flight, and nothing else changes.
    #[test]
    fn one_click_on_snappy_is_one_save() {
        let mut screen = Screen::new(egui::vec2(WIDTH, 1_400.0));
        let mut state = GraphicsState {
            advanced_open: true,
            ..GraphicsState::default()
        };
        let given = input(GraphicsPrefs::default(), BackendChoice::Automatic);
        let mut actions = Vec::new();
        let output = settle(&mut screen, &mut state, &given, &mut actions);
        click(
            &mut screen,
            &mut state,
            &given,
            centre_of(&output, "Snappy"),
            &mut actions,
        );
        let snappy = GraphicsPrefs {
            frame_queue: FrameQueue::One,
            ..GraphicsPrefs::default()
        };
        assert_eq!(actions, [GraphicsAction::Save(snappy)]);
    }
}
