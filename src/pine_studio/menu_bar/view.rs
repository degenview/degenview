//! The View menu: the panels, where the preview chart sits and whether it shows, and the drawer.

use super::entry::{Entry, Item, Submenu, grouped};
use crate::i18n::tr;
use crate::pine_studio::commands::Cmd;
use crate::pine_studio::library::prefs::{ChartPosition, DrawerTab};
use crate::pine_studio::profiler::Status;
use crate::pine_studio::rail::RailState;
use crate::ui::shortcut;

/// What the View menu reads of the layout: what the rail shows, and the drawer.
pub(in crate::pine_studio) struct ViewState {
    pub panels: RailState,
    pub drawer_open: bool,
    pub drawer_tab: DrawerTab,
}

pub(super) fn entries(state: &ViewState) -> Vec<Entry> {
    let panels = &state.panels;
    let toggle = |label: &str, on: bool, command: Cmd| Item::new(label, command).checked(on);
    let (chart_label, drawer_label) = (
        if panels.chart_visible {
            tr!("Hide Preview Chart")
        } else {
            tr!("Show Preview Chart")
        },
        if state.drawer_open {
            tr!("Hide Drawer")
        } else {
            tr!("Show Drawer")
        },
    );
    grouped(vec![
        vec![
            toggle(tr!("Doji"), panels.assistant_open, Cmd::ToggleAiPanel).into(),
            toggle(
                tr!("Profiler"),
                panels.profiler != Status::Off,
                Cmd::ProfilerToggle,
            )
            .shortcut(&shortcut::PROFILER_TOGGLE)
            .enabled(!panels.mql5)
            .into(),
            toggle(tr!("Debugger"), panels.debugger_open, Cmd::ToggleDebugPanel)
                .enabled(!panels.mql5)
                .into(),
        ],
        vec![
            Submenu::new(
                tr!("Preview Chart"),
                ChartPosition::ALL
                    .into_iter()
                    .map(|position| {
                        toggle(
                            position.title(),
                            position == panels.chart_position,
                            Cmd::SetChartPosition(position),
                        )
                        .into()
                    })
                    .collect(),
            )
            .into(),
            Item::new(chart_label, Cmd::ToggleChart)
                .shortcut(&shortcut::TOGGLE_PREVIEW_CHART)
                .into(),
        ],
        vec![
            Item::new(drawer_label, Cmd::ToggleDrawer).into(),
            Submenu::new(
                tr!("Drawer Tab"),
                DrawerTab::ALL
                    .into_iter()
                    .map(|tab| {
                        toggle(tab.title(), tab == state.drawer_tab, Cmd::SetDrawerTab(tab)).into()
                    })
                    .collect(),
            )
            .into(),
        ],
    ])
}
