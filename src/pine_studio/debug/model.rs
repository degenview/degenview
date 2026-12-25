//! The language-neutral debugger model the Studio's panels and editor draw.
//!
//! Both engines (Pine and MQL5) are adapted to these types at the session boundary, so one panel,
//! one gutter and one set of saved state serve every script language.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

use degenview_pine::Diagnostic;
use degenview_pine::debug as pine;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebugCommand {
    Continue,
    Pause,
    StepInto,
    StepOver,
    StepOut,
    StepBar,
    Restart,
    Stop,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DebugState {
    #[default]
    Idle,
    Preparing,
    Running,
    Pausing,
    Paused,
    Stopping,
    Completed,
    Failed,
}

impl DebugState {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Running | Self::Pausing | Self::Paused | Self::Stopping
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "rule", content = "n")]
pub enum HitRule {
    #[default]
    Always,
    Equals(u64),
    EveryNth(u64),
    GreaterThan(u64),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BreakpointSpec {
    pub id: u64,
    pub line: usize,
    pub enabled: bool,
    pub condition: Option<String>,
    pub hit: HitRule,
    pub log_message: Option<String>,
}

impl Default for BreakpointSpec {
    fn default() -> Self {
        Self {
            id: 0,
            line: 1,
            enabled: true,
            condition: None,
            hit: HitRule::Always,
            log_message: None,
        }
    }
}

impl BreakpointSpec {
    pub fn line(id: u64, line: usize) -> Self {
        Self {
            id,
            line,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BreakpointState {
    Verified { offset: usize },
    Unresolved(String),
    Invalid(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BreakpointStatus {
    pub id: u64,
    pub state: BreakpointState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotExecutable {
    NoCode,
    FunctionHeader,
    Declaration,
}

impl NotExecutable {
    pub fn describe(self) -> &'static str {
        match self {
            Self::NoCode => "There is no code to stop at on this line.",
            Self::FunctionHeader => {
                "Declaring a function runs nothing; stop inside its body instead."
            }
            Self::Declaration => "This declaration runs nothing.",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LineResolution {
    Executable { offset: usize },
    NotExecutable(NotExecutable),
}

/// The stoppable-line map of one language.
#[derive(Clone)]
pub enum ScriptMap {
    Pine(Arc<pine::SourceMap>),
    Mql(Arc<degenview_mql::debug::SourceMap>),
}

impl ScriptMap {
    pub fn pine(map: pine::SourceMap) -> Self {
        Self::Pine(Arc::new(map))
    }

    pub fn mql(map: degenview_mql::debug::SourceMap) -> Self {
        Self::Mql(Arc::new(map))
    }

    pub fn resolve_line(&self, line: usize) -> LineResolution {
        match self {
            Self::Pine(map) => match map.resolve_line(line) {
                pine::LineResolution::Executable { offset } => {
                    LineResolution::Executable { offset }
                }
                pine::LineResolution::NotExecutable(reason) => {
                    LineResolution::NotExecutable(match reason {
                        pine::NotExecutable::NoCode => NotExecutable::NoCode,
                        pine::NotExecutable::FunctionHeader => NotExecutable::FunctionHeader,
                        pine::NotExecutable::Declaration => NotExecutable::Declaration,
                    })
                }
            },
            Self::Mql(map) => match map.resolve_line(line) {
                degenview_mql::debug::LineResolution::Executable { offset } => {
                    LineResolution::Executable { offset }
                }
                degenview_mql::debug::LineResolution::NotExecutable(reason) => {
                    LineResolution::NotExecutable(match reason {
                        degenview_mql::debug::NotExecutable::NoCode => NotExecutable::NoCode,
                        degenview_mql::debug::NotExecutable::FunctionHeader => {
                            NotExecutable::FunctionHeader
                        }
                        degenview_mql::debug::NotExecutable::Declaration => {
                            NotExecutable::Declaration
                        }
                    })
                }
            },
        }
    }

    pub fn compile_breakpoints(&self, specs: &[BreakpointSpec]) -> (usize, Vec<BreakpointStatus>) {
        match self {
            Self::Pine(map) => {
                let pine_specs: Vec<pine::BreakpointSpec> = specs.iter().map(pine_spec).collect();
                let (compiled, statuses) = pine::compile_breakpoints(&pine_specs, map);
                (
                    compiled.len(),
                    statuses
                        .into_iter()
                        .map(|status| BreakpointStatus {
                            id: status.id,
                            state: match status.state {
                                pine::BreakpointState::Verified { offset } => {
                                    BreakpointState::Verified { offset }
                                }
                                pine::BreakpointState::Unresolved(reason) => {
                                    BreakpointState::Unresolved(reason)
                                }
                                pine::BreakpointState::Invalid(reason) => {
                                    BreakpointState::Invalid(reason)
                                }
                            },
                        })
                        .collect(),
                )
            }
            Self::Mql(map) => {
                let mql_specs: Vec<degenview_mql::debug::BreakpointSpec> =
                    specs.iter().map(mql_spec).collect();
                let (compiled, statuses) =
                    degenview_mql::debug::compile_breakpoints(&mql_specs, map);
                (
                    compiled.len(),
                    statuses
                        .into_iter()
                        .map(|status| BreakpointStatus {
                            id: status.id,
                            state: match status.state {
                                degenview_mql::debug::BreakpointState::Verified { offset } => {
                                    BreakpointState::Verified { offset }
                                }
                                degenview_mql::debug::BreakpointState::Unresolved(reason) => {
                                    BreakpointState::Unresolved(reason)
                                }
                                degenview_mql::debug::BreakpointState::Invalid(reason) => {
                                    BreakpointState::Invalid(reason)
                                }
                            },
                        })
                        .collect(),
                )
            }
        }
    }
}

pub fn pine_spec(spec: &BreakpointSpec) -> pine::BreakpointSpec {
    pine::BreakpointSpec {
        id: spec.id,
        line: spec.line,
        enabled: spec.enabled,
        condition: spec.condition.clone(),
        hit: pine_hit(spec.hit),
        log_message: spec.log_message.clone(),
    }
}

pub fn mql_spec(spec: &BreakpointSpec) -> degenview_mql::debug::BreakpointSpec {
    degenview_mql::debug::BreakpointSpec {
        id: spec.id,
        line: spec.line,
        enabled: spec.enabled,
        condition: spec.condition.clone(),
        hit: mql_hit(spec.hit),
        log_message: spec.log_message.clone(),
    }
}

fn pine_hit(rule: HitRule) -> pine::HitRule {
    match rule {
        HitRule::Always => pine::HitRule::Always,
        HitRule::Equals(n) => pine::HitRule::Equals(n),
        HitRule::EveryNth(n) => pine::HitRule::EveryNth(n),
        HitRule::GreaterThan(n) => pine::HitRule::GreaterThan(n),
    }
}

fn mql_hit(rule: HitRule) -> degenview_mql::debug::HitRule {
    match rule {
        HitRule::Always => degenview_mql::debug::HitRule::Always,
        HitRule::Equals(n) => degenview_mql::debug::HitRule::Equals(n),
        HitRule::EveryNth(n) => degenview_mql::debug::HitRule::EveryNth(n),
        HitRule::GreaterThan(n) => degenview_mql::debug::HitRule::GreaterThan(n),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Location {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FrameKind {
    Script,
    Function(String),
    Library {
        call_name: String,
        scope: String,
    },
    Security {
        symbol: String,
        interval_seconds: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameInfo {
    pub index: usize,
    pub kind: FrameKind,
    pub label: String,
    pub location: Option<Location>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StopReason {
    Breakpoint(u64),
    Step,
    Pause,
    Bar,
    Exception(Diagnostic),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub reason: StopReason,
    pub location: Option<Location>,
    pub bar_index: i64,
    pub generation: u64,
    pub depth: usize,
    pub notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RequestContext {
    pub symbol: String,
    pub interval_seconds: f64,
    pub chart_bar_index: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarContext {
    pub bar_index: i64,
    pub time_ms: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub symbol: String,
    pub bar_seconds: f64,
    pub historical: bool,
    pub confirmed: bool,
    pub request: Option<RequestContext>,
}

/// The result of a debugging run.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The script ran to the end.
    Completed,
    /// The person ended it.
    Stopped,
    /// The script failed.
    Failed(Diagnostic),
}

/// Most rows one expansion request asks for.
pub const PAGE_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Local,
    Global,
    Persistent,
    BuiltIn,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Global => "Global",
            Self::Persistent => "Persistent",
            Self::BuiltIn => "Built-in",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclarationKind {
    Ordinary,
    Var,
    Varip,
    Parameter,
    Loop,
    Tuple,
    Local,
    StaticLocal,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum ValueRef {
    Pine(pine::ValueRef),
    Mql(degenview_mql::debug::ValueRef),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub full: String,
    pub type_name: String,
    pub is_na: bool,
    pub assigned: bool,
    pub changed: bool,
    pub declaration: Option<DeclarationKind>,
    pub expand: Option<ValueRef>,
    pub age: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VariableGroup {
    pub group: Group,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Watched {
    Value(Variable),
    Error(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchRow {
    pub text: String,
    pub result: Watched,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub total: usize,
    pub start: usize,
    pub items: Vec<Variable>,
}

#[derive(Clone, Debug)]
pub struct PausedSnapshot {
    pub stop: Stop,
    pub stack: Vec<FrameInfo>,
    pub bar: Option<BarContext>,
    pub frame: usize,
    pub variables: Vec<VariableGroup>,
    pub watches: Vec<WatchRow>,
    pub hits: Vec<(u64, u64)>,
}

pub fn timeframe_label(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "?".to_owned();
    }
    let whole = seconds.round() as u64;
    for (unit, length) in [("W", 604_800), ("D", 86_400), ("h", 3_600), ("m", 60)] {
        if whole >= length && whole.is_multiple_of(length) {
            return format!("{}{unit}", whole / length);
        }
    }
    format!("{whole}s")
}

// MARK: Conversions from the engines

pub fn from_pine_state(state: pine::DebugState) -> DebugState {
    match state {
        pine::DebugState::Idle => DebugState::Idle,
        pine::DebugState::Preparing => DebugState::Preparing,
        pine::DebugState::Running => DebugState::Running,
        pine::DebugState::Pausing => DebugState::Pausing,
        pine::DebugState::Paused => DebugState::Paused,
        pine::DebugState::Stopping => DebugState::Stopping,
        pine::DebugState::Completed => DebugState::Completed,
        pine::DebugState::Failed => DebugState::Failed,
    }
}

pub fn from_mql_state(state: degenview_mql::debug::DebugState) -> DebugState {
    match state {
        degenview_mql::debug::DebugState::Idle => DebugState::Idle,
        degenview_mql::debug::DebugState::Preparing => DebugState::Preparing,
        degenview_mql::debug::DebugState::Running => DebugState::Running,
        degenview_mql::debug::DebugState::Pausing => DebugState::Pausing,
        degenview_mql::debug::DebugState::Paused => DebugState::Paused,
        degenview_mql::debug::DebugState::Stopping => DebugState::Stopping,
        degenview_mql::debug::DebugState::Completed => DebugState::Completed,
        degenview_mql::debug::DebugState::Failed => DebugState::Failed,
    }
}

pub fn from_pine_command(command: DebugCommand) -> pine::DebugCommand {
    match command {
        DebugCommand::Continue => pine::DebugCommand::Continue,
        DebugCommand::Pause => pine::DebugCommand::Pause,
        DebugCommand::StepInto => pine::DebugCommand::StepInto,
        DebugCommand::StepOver => pine::DebugCommand::StepOver,
        DebugCommand::StepOut => pine::DebugCommand::StepOut,
        DebugCommand::StepBar => pine::DebugCommand::StepBar,
        DebugCommand::Restart => pine::DebugCommand::Restart,
        DebugCommand::Stop => pine::DebugCommand::Stop,
    }
}

pub fn from_mql_command(command: DebugCommand) -> Option<degenview_mql::debug::DebugCommand> {
    Some(match command {
        DebugCommand::Continue => degenview_mql::debug::DebugCommand::Continue,
        DebugCommand::Pause => degenview_mql::debug::DebugCommand::Pause,
        DebugCommand::StepInto => degenview_mql::debug::DebugCommand::StepInto,
        DebugCommand::StepOver => degenview_mql::debug::DebugCommand::StepOver,
        DebugCommand::StepOut => degenview_mql::debug::DebugCommand::StepOut,
        DebugCommand::StepBar => return None,
        DebugCommand::Restart => degenview_mql::debug::DebugCommand::Restart,
        DebugCommand::Stop => degenview_mql::debug::DebugCommand::Stop,
    })
}

pub fn from_pine_location(location: pine::Location) -> Location {
    Location {
        line: location.line,
        column: location.column,
        offset: location.offset,
    }
}

pub fn from_mql_location(location: degenview_mql::debug::Location) -> Location {
    Location {
        line: location.line,
        column: location.column,
        offset: location.offset as usize,
    }
}

pub fn from_pine_frame(frame: pine::FrameInfo) -> FrameInfo {
    let kind = match frame.kind {
        pine::FrameKind::Script => FrameKind::Script,
        pine::FrameKind::Function(name) => FrameKind::Function(name),
        pine::FrameKind::Library { call_name, scope } => FrameKind::Library { call_name, scope },
        pine::FrameKind::Security {
            symbol,
            interval_seconds,
        } => FrameKind::Security {
            symbol,
            interval_seconds,
        },
    };
    FrameInfo {
        index: frame.index,
        kind,
        label: frame.label,
        location: frame.location.map(from_pine_location),
    }
}

pub fn from_mql_frame(frame: degenview_mql::debug::FrameInfo) -> FrameInfo {
    let kind = match frame.kind {
        degenview_mql::debug::FrameKind::Function(name) => FrameKind::Function(name),
    };
    FrameInfo {
        index: frame.index,
        kind,
        label: frame.label,
        location: frame.location.map(from_mql_location),
    }
}

pub fn from_pine_stop(stop: pine::Stop) -> Stop {
    Stop {
        reason: match stop.reason {
            pine::StopReason::Breakpoint(id) => StopReason::Breakpoint(id),
            pine::StopReason::Step => StopReason::Step,
            pine::StopReason::Pause => StopReason::Pause,
            pine::StopReason::Bar => StopReason::Bar,
            pine::StopReason::Exception(error) => StopReason::Exception(error),
        },
        location: stop.location.map(from_pine_location),
        bar_index: stop.bar_index,
        generation: stop.generation,
        depth: stop.depth,
        notice: stop.notice,
    }
}

pub fn from_mql_stop(
    stop: degenview_mql::debug::Stop,
    source_map: &degenview_mql::SourceMap,
    source: &str,
) -> Stop {
    Stop {
        reason: match stop.reason {
            degenview_mql::debug::StopReason::Breakpoint(id) => StopReason::Breakpoint(id),
            degenview_mql::debug::StopReason::Step => StopReason::Step,
            degenview_mql::debug::StopReason::Pause => StopReason::Pause,
            degenview_mql::debug::StopReason::Exception(error) => StopReason::Exception(
                crate::host::mql::compile::map_diagnostic(&error, source_map, source),
            ),
        },
        location: stop.location.map(from_mql_location),
        bar_index: 0,
        generation: stop.generation,
        depth: stop.depth,
        notice: stop.notice,
    }
}

pub fn from_pine_bar(bar: pine::BarContext) -> BarContext {
    BarContext {
        bar_index: bar.bar_index,
        time_ms: bar.time_ms,
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        volume: bar.volume,
        symbol: bar.symbol,
        bar_seconds: bar.bar_seconds,
        historical: bar.historical,
        confirmed: bar.confirmed,
        request: bar.request.map(|request| RequestContext {
            symbol: request.symbol,
            interval_seconds: request.interval_seconds,
            chart_bar_index: request.chart_bar_index,
        }),
    }
}

pub fn from_pine_group(group: pine::Group) -> Group {
    match group {
        pine::Group::Local => Group::Local,
        pine::Group::Global => Group::Global,
        pine::Group::Persistent => Group::Persistent,
        pine::Group::BuiltIn => Group::BuiltIn,
    }
}

pub fn from_mql_group(group: degenview_mql::debug::Group) -> Group {
    match group {
        degenview_mql::debug::Group::Local => Group::Local,
        degenview_mql::debug::Group::Global => Group::Global,
        degenview_mql::debug::Group::Persistent => Group::Persistent,
        degenview_mql::debug::Group::BuiltIn => Group::BuiltIn,
    }
}

fn from_pine_declaration(kind: pine::DeclarationKind) -> DeclarationKind {
    match kind {
        pine::DeclarationKind::Ordinary => DeclarationKind::Ordinary,
        pine::DeclarationKind::Var => DeclarationKind::Var,
        pine::DeclarationKind::Varip => DeclarationKind::Varip,
        pine::DeclarationKind::Parameter => DeclarationKind::Parameter,
        pine::DeclarationKind::Loop => DeclarationKind::Loop,
        pine::DeclarationKind::Tuple => DeclarationKind::Tuple,
    }
}

fn from_mql_declaration(kind: degenview_mql::debug::DeclarationKind) -> DeclarationKind {
    match kind {
        degenview_mql::debug::DeclarationKind::Parameter => DeclarationKind::Parameter,
        degenview_mql::debug::DeclarationKind::Local => DeclarationKind::Local,
        degenview_mql::debug::DeclarationKind::StaticLocal => DeclarationKind::StaticLocal,
    }
}

pub fn from_pine_variable(variable: pine::Variable) -> Variable {
    Variable {
        name: variable.name,
        value: variable.value,
        full: variable.full,
        type_name: variable.type_name,
        is_na: variable.is_na,
        assigned: variable.assigned,
        changed: variable.changed,
        declaration: variable.declaration.map(from_pine_declaration),
        expand: variable.expand.map(ValueRef::Pine),
        age: variable.age,
    }
}

pub fn from_mql_variable(variable: degenview_mql::debug::Variable) -> Variable {
    Variable {
        name: variable.name,
        value: variable.value,
        full: variable.full,
        type_name: variable.type_name,
        is_na: variable.is_na,
        assigned: variable.assigned,
        changed: variable.changed,
        declaration: variable.declaration.map(from_mql_declaration),
        expand: variable.expand.map(ValueRef::Mql),
        age: variable.age,
    }
}

pub fn from_pine_groups(groups: Vec<pine::VariableGroup>) -> Vec<VariableGroup> {
    groups
        .into_iter()
        .map(|group| VariableGroup {
            group: from_pine_group(group.group),
            variables: group
                .variables
                .into_iter()
                .map(from_pine_variable)
                .collect(),
        })
        .collect()
}

pub fn from_mql_groups(groups: Vec<degenview_mql::debug::VariableGroup>) -> Vec<VariableGroup> {
    groups
        .into_iter()
        .map(|group| VariableGroup {
            group: from_mql_group(group.group),
            variables: group.variables.into_iter().map(from_mql_variable).collect(),
        })
        .collect()
}

pub fn from_pine_watched(watched: pine::Watched) -> Watched {
    match watched {
        pine::Watched::Value(variable) => Watched::Value(from_pine_variable(variable)),
        pine::Watched::Error(message) => Watched::Error(message),
    }
}

pub fn from_mql_watched(watched: degenview_mql::debug::Watched) -> Watched {
    match watched {
        degenview_mql::debug::Watched::Value(variable) => {
            Watched::Value(from_mql_variable(variable))
        }
        degenview_mql::debug::Watched::Error(message) => Watched::Error(message),
    }
}

pub fn from_pine_watches(rows: Vec<pine::WatchRow>) -> Vec<WatchRow> {
    rows.into_iter()
        .map(|row| WatchRow {
            text: row.text,
            result: from_pine_watched(row.result),
        })
        .collect()
}

pub fn from_mql_watches(rows: Vec<degenview_mql::debug::WatchRow>) -> Vec<WatchRow> {
    rows.into_iter()
        .map(|row| WatchRow {
            text: row.text,
            result: from_mql_watched(row.result),
        })
        .collect()
}

pub fn from_pine_page(page: pine::Page) -> Page {
    Page {
        total: page.total,
        start: page.start,
        items: page.items.into_iter().map(from_pine_variable).collect(),
    }
}

pub fn from_mql_page(page: degenview_mql::debug::Page) -> Page {
    Page {
        total: page.total,
        start: page.start,
        items: page.items.into_iter().map(from_mql_variable).collect(),
    }
}
