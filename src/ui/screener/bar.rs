//! The Screener's bar, on the shared flat bar: the watchlist, the script, the timeframe and the
//! script's inputs at the left; the menu of what to do with the results and Scan at the right.

use super::ScreenerTab;
use crate::host::screener::ScriptView;
use crate::i18n::tr;
use crate::model::pine::instance::StoredInput;
use crate::model::screener::TIMEFRAMES;
use crate::pine::compiler::program::{InputControl, InputDefinition, InputValue};
use crate::pine::inputs::values::{InputEdit, InputValues};
use crate::pine_studio::inputs;
use crate::service::system::file_dialog;
use crate::service::work_queue::SNAPSHOTS;
use crate::ui::icons::Icon;
use crate::ui::kit::bar::{self, Button, Item};
use crate::ui::kit::{self, header_controls};
use eframe::egui::{self, Response, Ui};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarAction {
    ChooseScript,
    Scan,
    Stop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarMenu {
    Source,
    Timeframe,
    Inputs,
    Results,
}

type BarItem = Item<BarAction, BarMenu>;
type BarButton = Button<BarAction, BarMenu>;

/// What the bar shows, as plain values: no borrow of the tab.
struct BarState {
    list: String,
    script: String,
    timeframe: String,
    has_inputs: bool,
    scanning: bool,
    can_scan: bool,
    stale: bool,
    has_results: bool,
}

fn items(state: &BarState) -> (Vec<BarItem>, Vec<BarItem>) {
    let mut source = BarButton::new("source", tr!("Choose the watchlist to scan"))
        .icon(Icon::List)
        .label(state.list.as_str())
        .enabled(!state.scanning)
        .with_menu(BarMenu::Source)
        .chevron();
    source.keep_label = true;
    let mut script = BarButton::new("script", tr!("Choose the indicator to screen with"))
        .icon(Icon::Indicators)
        .label(state.script.as_str())
        .enabled(!state.scanning)
        .on_click(BarAction::ChooseScript);
    script.keep_label = true;
    let mut timeframe = BarButton::new("timeframe", tr!("Timeframe"))
        .label(state.timeframe.as_str())
        .enabled(!state.scanning)
        .with_menu(BarMenu::Timeframe)
        .chevron();
    timeframe.keep_label = true;
    let inputs = BarButton::new("inputs", tr!("Indicator inputs"))
        .icon(Icon::Gear)
        .enabled(state.has_inputs && !state.scanning)
        .with_menu(BarMenu::Inputs);
    let left = vec![
        Item::Button(source),
        Item::Button(script),
        Item::Button(timeframe),
        Item::Button(inputs),
    ];

    let results = BarButton::new("results", tr!("Results"))
        .icon(Icon::Ellipsis)
        .enabled(state.has_results && !state.scanning)
        .with_menu(BarMenu::Results);
    let mut scan = if state.scanning {
        BarButton::new("scan", tr!("Stop scanning"))
            .icon(Icon::StopFill)
            .label(tr!("Stop"))
            .on_click(BarAction::Stop)
    } else {
        BarButton::new("scan", tr!("Run the indicator over the watchlist"))
            .icon(Icon::PlayFill)
            .label(tr!("Scan"))
            .enabled(state.can_scan)
            .active(state.stale)
            .on_click(BarAction::Scan)
    };
    scan.keep_label = true;
    let right = vec![Item::Button(results), Item::Separator, Item::Button(scan)];
    (left, right)
}

impl ScreenerTab {
    pub(super) fn show_bar(&mut self, ui: &mut Ui) {
        let list = self.host.chosen_list();
        let (has_inputs, script) = match self.host.script() {
            ScriptView::Ready(loaded) => (
                loaded.program.input_schema.inputs.iter().any(is_screened),
                loaded.name.clone(),
            ),
            _ => (false, self.script_name()),
        };
        let state = BarState {
            list: list.map_or_else(|| tr!("No watchlist").to_owned(), |list| list.name),
            script,
            timeframe: self.host.spec().timeframe.label(),
            has_inputs,
            scanning: self.host.is_scanning(),
            can_scan: self.host.can_scan(),
            stale: self.host.is_stale(),
            has_results: self.host.has_results(),
        };
        let (left, right) = items(&state);
        let actions = bar::show(ui, &left, &right, |ui, menu, response, _| match menu {
            BarMenu::Source => self.source_menu(ui, response),
            BarMenu::Timeframe => self.timeframe_menu(ui, response),
            BarMenu::Inputs => self.inputs_menu(ui, response),
            BarMenu::Results => self.results_menu(ui, response),
        });
        for action in actions {
            match action {
                BarAction::ChooseScript => self.open_picker(),
                BarAction::Scan => {
                    self.selected = None;
                    self.host.start_scan();
                }
                BarAction::Stop => self.host.stop_scan(),
            }
        }
    }

    /// The script's name before it has loaded: the catalog's for a bundled one.
    fn script_name(&self) -> String {
        self.host
            .script_id()
            .strip_prefix(crate::model::pine::bundled::SCRIPT_ID_PREFIX)
            .and_then(crate::model::pine::bundled::find)
            .map_or_else(String::new, |indicator| indicator.name.text().to_owned())
    }

    fn source_menu(&mut self, ui: &mut Ui, response: &Response) {
        let lists = self.host.lists();
        let chosen = self.host.chosen_list().map(|list| list.id);
        let labels: Vec<String> = lists.iter().map(|list| list.name.clone()).collect();
        kit::fitted_menu(ui, response, egui::RectAlign::BOTTOM_START, &labels, |ui| {
            for list in &lists {
                if header_controls::choice(ui, &list.name, chosen == Some(list.id)) {
                    self.host.set_watchlist(list.id);
                    self.selected = None;
                }
            }
        });
    }

    fn timeframe_menu(&mut self, ui: &mut Ui, response: &Response) {
        let labels: Vec<String> = TIMEFRAMES
            .iter()
            .map(|timeframe| timeframe.label())
            .collect();
        let current = self.host.spec().timeframe;
        kit::fitted_menu(ui, response, egui::RectAlign::BOTTOM_START, &labels, |ui| {
            for (timeframe, label) in TIMEFRAMES.iter().zip(&labels) {
                if header_controls::choice(ui, label, *timeframe == current) {
                    self.host.set_timeframe(*timeframe);
                }
            }
        });
    }

    fn results_menu(&mut self, ui: &mut Ui, response: &Response) {
        let download = tr!("Download Results as CSV…");
        let save = tr!("Save Results as Watchlist");
        let ctx = ui.ctx().clone();
        kit::fitted_menu(
            ui,
            response,
            egui::RectAlign::BOTTOM_END,
            &[download, save],
            |ui| {
                if header_controls::action(ui, Icon::ShareUp, download) {
                    let name = format!("{}.csv", self.host.script_label());
                    let text = self.host.csv();
                    self.exporting = Some(SNAPSHOTS.start(Some((&ctx).into()), move || {
                        match file_dialog::choose_save_path(tr!("Export"), &name) {
                            Ok(Some(path)) => {
                                file_dialog::write_text(&path, &text).map(|()| Some(path))
                            }
                            Ok(None) => Ok(None),
                            Err(message) => Err(message),
                        }
                    }));
                }
                if header_controls::action(ui, Icon::Plus, save) {
                    let name = tr!("{script} results", script = self.host.script_label());
                    let text = match self.host.save_as_watchlist(&name) {
                        Ok(saved) => tr!("Saved as the watchlist “{name}”.", name = saved),
                        Err(error) => error,
                    };
                    self.say(&ctx, text);
                }
            },
        );
    }

    fn inputs_menu(&mut self, _ui: &mut Ui, response: &Response) {
        let ScriptView::Ready(loaded) = self.host.script() else {
            return;
        };
        let program = std::sync::Arc::clone(&loaded.program);
        let values: InputValues = self
            .host
            .spec()
            .inputs
            .iter()
            .map(|(id, value)| (id.clone(), InputValue::from(value.clone())))
            .collect();
        let popup = egui::Popup::menu(response)
            .frame(kit::menu_frame())
            .align(egui::RectAlign::BOTTOM_START)
            .gap(4.0)
            .width(340.0);
        let edits = kit::show_popup(response, popup, |ui| {
            ui.set_width(330.0);
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut edits =
                        inputs::cards(ui, &program.input_schema, &values, true, is_screened);
                    ui.add_space(6.0);
                    if ui
                        .add_enabled(
                            !values.is_empty(),
                            egui::Button::new(tr!("Reset to Defaults")),
                        )
                        .clicked()
                    {
                        edits.push(InputEdit::Reset);
                    }
                    edits
                })
                .inner
        })
        .map(|shown| shown.inner)
        .unwrap_or_default();
        if edits.is_empty() {
            return;
        }
        self.host.edit(|spec| {
            for edit in edits {
                match edit {
                    InputEdit::Reset => spec.inputs.clear(),
                    InputEdit::Set(id, value) => {
                        let default = program
                            .input_schema
                            .inputs
                            .iter()
                            .find(|input| input.id == id)
                            .map(|input| &input.default_value);
                        if default == Some(&value) {
                            spec.inputs.remove(&id);
                        } else {
                            spec.inputs.insert(id, StoredInput::from(&value));
                        }
                    }
                }
            }
        });
    }
}

/// Whether the screen lets the user set an input. A screen runs a script on many markets, so
/// what names one (`input.symbol`), a time (`input.time`) or the timeframe stays at its default.
fn is_screened(input: &InputDefinition) -> bool {
    use crate::pine::syntax::token::ValueType;
    !matches!(
        input.control,
        InputControl::Symbol | InputControl::Timeframe | InputControl::Session
    ) && input.kind != ValueType::Time
}
