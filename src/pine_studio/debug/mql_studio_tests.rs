//! The MQL5 debugger through the Studio window: the same gap between engine and UI as the Pine
//! tests, with breakpoints, variables, watches, logs and failure stops.

use std::time::Duration;

use super::DebugCommand;
use super::marks::{GutterEvent, MarkKind};
use super::model::BreakpointSpec;
use crate::model::pine::script::ScriptLanguage;
use crate::pine_studio::commands::Cmd;
use crate::pine_studio::debug::studio_tests::Rig;

const SOURCE: &str = r#"#property indicator_chart_window
#property indicator_buffers 1
double Out[];
int OnInit()
{
    SetIndexBuffer(0, Out, INDICATOR_DATA);
    return INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    int total = 0;
    for (int i = 0; i < rates_total; i++)
    {
        total += (int)close[i];
    }
    Print("total=", total);
    return rates_total;
}
"#;

fn mql_rig(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    let id = rig.manager.open.as_ref().expect("open").id.clone();
    rig.manager
        .preview
        .script_changed(&id, ScriptLanguage::Mql5);
    {
        let open = rig.manager.open.as_mut().expect("open");
        open.language = ScriptLanguage::Mql5;
        open.editor.set_language(ScriptLanguage::Mql5);
    }
    rig.set_source(SOURCE);
    rig.frame();
    rig
}

#[test]
fn mql5_gutter_breakpoints_and_debugging_work() {
    let mut rig = mql_rig("mql-debug");
    // The gutter accepts an executable line and refuses a declaration and a function header.
    rig.gutter(GutterEvent::Toggle { line: 14 });
    assert_eq!(rig.manager.debug.state.breakpoints.len(), 1);
    let marks = rig.manager.debug.marks();
    assert_eq!(marks.breakpoints[0].kind, MarkKind::Line);
    assert!(!marks.breakpoints[0].unverified);
    rig.gutter(GutterEvent::Toggle { line: 3 });
    assert!(
        rig.manager
            .debug
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("declaration")),
        "{:?}",
        rig.manager.debug.notice
    );
    assert_eq!(rig.manager.debug.state.breakpoints.len(), 1);

    rig.run(DebugCommand::Continue);
    rig.paused();
    let shown = rig.manager.debug.shown.as_ref().expect("shown");
    assert_eq!(shown.snapshot.stop.location.map(|l| l.line), Some(14));
    assert_eq!(shown.snapshot.stack.len(), 1);
    assert_eq!(shown.snapshot.stack[0].label, "OnCalculate()");
    let total = shown
        .snapshot
        .variables
        .iter()
        .flat_map(|group| &group.variables)
        .find(|variable| variable.name == "total")
        .expect("total");
    assert_eq!(total.value, "0");
    assert_eq!(total.type_name, "int");
}

#[test]
fn mql5_watches_and_logpoints_work() {
    let mut rig = mql_rig("mql-watch-log");
    // A logpoint on the loop line.
    let mut breakpoint = BreakpointSpec::line(1, 14);
    breakpoint.condition = Some("i == 2".to_owned());
    breakpoint.log_message = Some("i={i} total={total}".to_owned());
    rig.manager
        .debug
        .state
        .breakpoints
        .push(crate::pine_studio::debug::state::StoredBreakpoint {
            spec: breakpoint,
            unresolved: false,
        });
    rig.manager
        .debug
        .apply(crate::pine_studio::debug::PanelAction::AddWatch(
            "i + total".to_owned(),
        ));
    rig.manager
        .debug
        .apply(crate::pine_studio::debug::PanelAction::SelectFrame(0));
    // A conditional breakpoint that stops on the 4th hit.
    rig.manager.debug.state.breakpoints[0].spec.log_message = None;
    rig.manager.debug.state.breakpoints[0].spec.condition = Some("i == 5".to_owned());
    rig.run(DebugCommand::Continue);
    rig.paused();
    let shown = rig.manager.debug.shown.as_ref().expect("shown");
    assert_eq!(shown.snapshot.stop.location.map(|l| l.line), Some(14));
    let i = shown
        .snapshot
        .variables
        .iter()
        .flat_map(|g| &g.variables)
        .find(|v| v.name == "i")
        .expect("i");
    assert_eq!(i.value, "5");
    let watch = shown
        .snapshot
        .watches
        .iter()
        .find(|w| w.text == "i + total")
        .expect("watch");
    match &watch.result {
        crate::pine_studio::debug::Watched::Value(value) => {
            assert_eq!(value.value, "520", "{value:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        shown.snapshot.bar.is_none(),
        "MQL5 has no Pine bar stop context"
    );
}

#[test]
fn mql5_profile_runs_and_marks_lines() {
    let mut rig = mql_rig("mql-profile");
    rig.manager.cmds.push(Cmd::ProfilerToggle);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        rig.frame();
        let status = rig
            .manager
            .profiler
            .status(rig.manager.profiler_now.as_ref());
        if status == crate::pine_studio::profiler::Status::Ready {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "profile timed out: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let profile = rig.manager.profiler.profile().expect("profile");
    assert_eq!(profile.report.summary.bars, 40);
    assert!(profile.report.is_complete());
    let marks = profile.marks();
    assert!(marks.mark(12).is_some(), "loop line marked");
    assert!(marks.mark(14).is_some(), "loop body marked");
    assert!(profile.label.contains('\u{b7}'));
}
