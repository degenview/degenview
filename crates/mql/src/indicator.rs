//! Indicator metadata extracted from `#property indicator_*` declarations and entry points.

use crate::check::CheckedProgram;
use crate::check::const_eval::ConstValue;
use crate::check::types::FunctionId;
use crate::intern::Interner;

#[derive(Clone, Debug, PartialEq)]
pub struct IndicatorLevel {
    pub value: f64,
    pub color: u32,
    pub style: i32,
    pub width: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlotSpec {
    pub draw_type: i32,
    pub colors: Vec<u32>,
    pub color_indexes: usize,
    pub width: i32,
    pub style: i32,
    pub labels: Vec<String>,
    pub shift: i32,
    pub draw_begin: i32,
    pub show_data: bool,
    pub arrow: i32,
    pub arrow_shift: i32,
    pub empty_value: f64,
}

impl Default for PlotSpec {
    fn default() -> Self {
        Self {
            draw_type: 1, // DRAW_LINE
            colors: vec![0x0000FF],
            color_indexes: 0,
            width: 1,
            style: 0,
            labels: Vec::new(),
            shift: 0,
            draw_begin: 0,
            show_data: true,
            arrow: 0,
            arrow_shift: 0,
            empty_value: f64::MAX,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputKind {
    Bool,
    Int,
    Float,
    String,
    Color,
    Datetime,
    Enum,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputDefault {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Color(u32),
    Datetime(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputDefinition {
    pub id: String,
    pub kind: InputKind,
    pub default: InputDefault,
    pub title: Option<String>,
    pub group: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalculateKind {
    Full,
    SingleSeries,
}

#[derive(Clone, Debug)]
pub struct IndicatorMetadata {
    pub chart_window: bool,
    pub separate_window: bool,
    pub buffer_count: usize,
    pub plot_count: usize,
    pub plots: Vec<PlotSpec>,
    pub levels: Vec<IndicatorLevel>,
    pub level_color: u32,
    pub level_style: i32,
    pub level_width: i32,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub height: Option<i32>,
    pub digits: Option<i32>,
    pub applied_price: i32,
    pub short_name: String,
    pub descriptions: Vec<String>,
    pub inputs: Vec<String>,
    pub input_definitions: Vec<InputDefinition>,
    pub on_init: Option<FunctionId>,
    pub on_calculate: Option<FunctionId>,
    pub calculate_kind: CalculateKind,
    pub on_deinit: Option<FunctionId>,
    pub on_timer: Option<FunctionId>,
    pub on_chart_event: Option<FunctionId>,
}

impl Default for IndicatorMetadata {
    fn default() -> Self {
        Self {
            chart_window: false,
            separate_window: false,
            buffer_count: 0,
            plot_count: 0,
            plots: Vec::new(),
            levels: Vec::new(),
            level_color: 0,
            level_style: 0,
            level_width: 0,
            minimum: None,
            maximum: None,
            height: None,
            digits: None,
            applied_price: 1, // PRICE_CLOSE
            short_name: String::new(),
            descriptions: Vec::new(),
            inputs: Vec::new(),
            input_definitions: Vec::new(),
            on_init: None,
            on_calculate: None,
            calculate_kind: CalculateKind::Full,
            on_deinit: None,
            on_timer: None,
            on_chart_event: None,
        }
    }
}

fn token_int(token: &crate::syntax::token::Token, program: &CheckedProgram) -> Option<i64> {
    use crate::syntax::token::TokenKind;
    match token.kind {
        TokenKind::IntLit(v) => i64::try_from(v).ok(),
        TokenKind::CharLit(v) => Some(i64::from(v)),
        TokenKind::DateLit(v) => Some(v),
        TokenKind::ColorLit(v) => Some(i64::from(v)),
        TokenKind::FloatLit(v) => Some(v as i64),
        TokenKind::Ident(_) | TokenKind::Keyword(_) => {
            let name = program.interner.resolve(token.text);
            program
                .table
                .builtin_values
                .get(name)
                .and_then(|(_, value)| value.as_int())
                .and_then(|v| i64::try_from(v).ok())
        }
        _ => None,
    }
}

fn token_float(token: &crate::syntax::token::Token, program: &CheckedProgram) -> Option<f64> {
    use crate::syntax::token::TokenKind;
    match token.kind {
        TokenKind::FloatLit(v) => Some(v),
        TokenKind::IntLit(v) => Some(v as f64),
        _ => token_int(token, program).map(|v| v as f64),
    }
}

fn token_string(token: &crate::syntax::token::Token, interner: &Interner) -> Option<String> {
    use crate::syntax::token::TokenKind;
    match token.kind {
        TokenKind::StringLit(symbol) => Some(interner.resolve(symbol).to_owned()),
        TokenKind::Ident(_) | TokenKind::Keyword(_) => {
            Some(interner.resolve(token.text).to_owned())
        }
        TokenKind::IntLit(v) => Some(v.to_string()),
        TokenKind::FloatLit(v) => Some(v.to_string()),
        _ => None,
    }
}

fn token_color(token: &crate::syntax::token::Token, program: &CheckedProgram) -> Option<u32> {
    use crate::syntax::token::TokenKind;
    match token.kind {
        TokenKind::ColorLit(v) => Some(v),
        TokenKind::Ident(_) | TokenKind::Keyword(_) => {
            let name = program.interner.resolve(token.text);
            program
                .table
                .builtin_values
                .get(name)
                .and_then(|(_, value)| match value {
                    ConstValue::Color(c) => Some(*c),
                    _ => value.as_int().map(|v| v as u32),
                })
        }
        TokenKind::IntLit(v) => Some(v as u32),
        _ => None,
    }
}

fn split_args(args: &[crate::syntax::token::Token]) -> Vec<&crate::syntax::token::Token> {
    args.iter()
        .filter(|token| !token.is_punct(crate::syntax::token::Punct::Comma))
        .collect()
}

fn property_suffix(name: &str, prefix: &str) -> Option<usize> {
    name.strip_prefix(prefix)?
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
}

fn input_kind(type_: &crate::check::types::Type) -> InputKind {
    use crate::check::types::Type;
    match type_ {
        Type::Bool => InputKind::Bool,
        Type::Float | Type::Double => InputKind::Float,
        Type::String => InputKind::String,
        Type::Color => InputKind::Color,
        Type::Datetime => InputKind::Datetime,
        Type::Enum(_) => InputKind::Enum,
        _ => InputKind::Int,
    }
}

fn input_option_title(
    options: &[crate::syntax::ast::InputOption],
    interner: &Interner,
) -> Option<String> {
    options.iter().find_map(|option| {
        if interner.resolve(option.key).eq_ignore_ascii_case("name") {
            match option.value {
                crate::syntax::ast::InputOptionValue::String(symbol) => {
                    Some(interner.resolve(symbol).to_owned())
                }
                _ => None,
            }
        } else {
            None
        }
    })
}

impl IndicatorMetadata {
    /// Extracts indicator metadata from checked properties and entry functions.
    #[must_use]
    pub fn extract(program: &CheckedProgram) -> Self {
        let mut metadata = Self::default();
        for (index, global) in program.table.globals.iter().enumerate() {
            let _ = index;
            let name = program.interner.resolve(global.name).to_owned();
            if global.modifiers.is_input || global.modifiers.is_sinput {
                metadata.inputs.push(name);
            }
        }
        let mut current_group: Option<String> = None;
        for item in &program.tree.items {
            match &item.kind {
                crate::syntax::ast::ItemKind::InputGroup { title } => {
                    current_group = Some(program.interner.resolve(*title).to_owned());
                }
                crate::syntax::ast::ItemKind::Variables(var)
                    if var.modifiers.is_input || var.modifiers.is_sinput =>
                {
                    let title = input_option_title(&var.input_options, &program.interner);
                    for decl in &var.decls {
                        let Some(global) = program
                            .table
                            .globals
                            .iter()
                            .find(|global| global.span == decl.span)
                        else {
                            continue;
                        };
                        let id = program.interner.resolve(global.name).to_owned();
                        let kind = input_kind(&global.type_);
                        let value = global
                            .init
                            .and_then(|expr| program.info.const_values.get(&expr));
                        let default = match (kind, value) {
                            (InputKind::Bool, Some(v)) => InputDefault::Bool(v.truthy()),
                            (InputKind::Float, Some(v)) => {
                                InputDefault::Float(v.as_float().unwrap_or(0.0))
                            }
                            (InputKind::Float, None) => InputDefault::Float(0.0),
                            (
                                InputKind::String,
                                Some(crate::check::const_eval::ConstValue::String(sym)),
                            ) => InputDefault::String(program.interner.resolve(*sym).to_owned()),
                            (InputKind::String, _) => InputDefault::String(String::new()),
                            (InputKind::Color, Some(v)) => InputDefault::Color(match v {
                                crate::check::const_eval::ConstValue::Color(c) => *c,
                                other => other.as_int().unwrap_or(0) as u32,
                            }),
                            (InputKind::Color, None) => InputDefault::Color(0),
                            (InputKind::Datetime, Some(v)) => InputDefault::Datetime(
                                i64::try_from(v.as_int().unwrap_or(0)).unwrap_or(0),
                            ),
                            (InputKind::Datetime, None) => InputDefault::Datetime(0),
                            (InputKind::Bool, None) => InputDefault::Bool(false),
                            (_, Some(v)) => InputDefault::Int(
                                i64::try_from(v.as_int().unwrap_or(0)).unwrap_or(0),
                            ),
                            (_, None) => InputDefault::Int(0),
                        };
                        metadata.input_definitions.push(InputDefinition {
                            id,
                            kind,
                            default,
                            title: title.clone(),
                            group: current_group.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        for function in &program.table.functions {
            if function.owner.is_some() {
                continue;
            }
            let name = program.interner.resolve(function.name);
            match name {
                "OnInit" if metadata.on_init.is_none() => metadata.on_init = Some(function.id),
                "OnDeinit" if metadata.on_deinit.is_none() => {
                    metadata.on_deinit = Some(function.id)
                }
                "OnTimer" if metadata.on_timer.is_none() => metadata.on_timer = Some(function.id),
                "OnChartEvent" if metadata.on_chart_event.is_none() => {
                    metadata.on_chart_event = Some(function.id)
                }
                "OnCalculate" if metadata.on_calculate.is_none() => {
                    metadata.on_calculate = Some(function.id);
                    metadata.calculate_kind = if function.params.len() == 4 {
                        CalculateKind::SingleSeries
                    } else {
                        CalculateKind::Full
                    };
                }
                _ => {}
            }
        }
        for property in &program.tree.properties {
            let name = program.interner.resolve(property.name);
            let tokens = split_args(&property.args);
            let first = tokens.first().copied();
            match name {
                "indicator_chart_window" => metadata.chart_window = true,
                "indicator_separate_window" => metadata.separate_window = true,
                "indicator_buffers" => {
                    if let Some(value) = first.and_then(|t| token_int(t, program)) {
                        metadata.buffer_count = usize::try_from(value.max(0)).unwrap_or(0);
                    }
                }
                "indicator_plots" => {
                    if let Some(value) = first.and_then(|t| token_int(t, program)) {
                        metadata.plot_count = usize::try_from(value.max(0)).unwrap_or(0);
                    }
                }
                "indicator_applied_price" => {
                    if let Some(value) = first.and_then(|t| token_int(t, program)) {
                        metadata.applied_price = i32::try_from(value).unwrap_or(1);
                    }
                }
                "indicator_minimum" => {
                    metadata.minimum = first.and_then(|t| token_float(t, program));
                }
                "indicator_maximum" => {
                    metadata.maximum = first.and_then(|t| token_float(t, program));
                }
                "indicator_height" => {
                    metadata.height = first
                        .and_then(|t| token_int(t, program))
                        .and_then(|v| i32::try_from(v).ok());
                }
                "indicator_digits" => {
                    metadata.digits = first
                        .and_then(|t| token_int(t, program))
                        .and_then(|v| i32::try_from(v).ok());
                }
                "indicator_levelcolor" => {
                    if let Some(color) = first.and_then(|t| token_color(t, program)) {
                        metadata.level_color = color;
                        for level in &mut metadata.levels {
                            level.color = color;
                        }
                    }
                }
                "indicator_levelstyle" => {
                    if let Some(style) = first.and_then(|t| token_int(t, program)) {
                        metadata.level_style = i32::try_from(style).unwrap_or(0);
                        for level in &mut metadata.levels {
                            level.style = metadata.level_style;
                        }
                    }
                }
                "indicator_levelwidth" => {
                    if let Some(width) = first.and_then(|t| token_int(t, program)) {
                        metadata.level_width = i32::try_from(width).unwrap_or(0);
                        for level in &mut metadata.levels {
                            level.width = metadata.level_width;
                        }
                    }
                }
                "indicator_shortname" => {
                    if let Some(text) = first.and_then(|t| token_string(t, &program.interner)) {
                        metadata.short_name = text;
                    }
                }
                "description" => {
                    if let Some(text) = first.and_then(|t| token_string(t, &program.interner)) {
                        metadata.descriptions.push(text);
                    }
                }
                _ => {
                    if let Some(one_based) = property_suffix(name, "indicator_type") {
                        let index = metadata.ensure_plot_len(one_based);
                        if let Some(plot) = metadata.plots.get_mut(index)
                            && let Some(value) = first.and_then(|t| token_int(t, program))
                        {
                            plot.draw_type = i32::try_from(value).unwrap_or(1);
                        }
                    } else if let Some(one_based) = property_suffix(name, "indicator_color") {
                        let colors: Vec<u32> = tokens
                            .iter()
                            .filter_map(|t| token_color(t, program))
                            .collect();
                        if !colors.is_empty() {
                            let index = metadata.ensure_plot_len(one_based);
                            if let Some(plot) = metadata.plots.get_mut(index) {
                                plot.colors = colors;
                            }
                        }
                    } else if let Some(one_based) = property_suffix(name, "indicator_width") {
                        let index = metadata.ensure_plot_len(one_based);
                        if let Some(plot) = metadata.plots.get_mut(index)
                            && let Some(value) = first.and_then(|t| token_int(t, program))
                        {
                            plot.width = i32::try_from(value).unwrap_or(1);
                        }
                    } else if let Some(one_based) = property_suffix(name, "indicator_style") {
                        let index = metadata.ensure_plot_len(one_based);
                        if let Some(plot) = metadata.plots.get_mut(index)
                            && let Some(value) = first.and_then(|t| token_int(t, program))
                        {
                            plot.style = i32::try_from(value).unwrap_or(0);
                        }
                    } else if let Some(one_based) = property_suffix(name, "indicator_shift") {
                        let index = metadata.ensure_plot_len(one_based);
                        if let Some(plot) = metadata.plots.get_mut(index)
                            && let Some(value) = first.and_then(|t| token_int(t, program))
                        {
                            plot.shift = i32::try_from(value).unwrap_or(0);
                        }
                    } else if let Some(one_based) = property_suffix(name, "indicator_label") {
                        let index = metadata.ensure_plot_len(one_based);
                        if let Some(plot) = metadata.plots.get_mut(index)
                            && let Some(text) =
                                first.and_then(|t| token_string(t, &program.interner))
                        {
                            plot.labels = text.split(';').map(str::to_owned).collect();
                        }
                    } else if let Some(index) = property_suffix(name, "indicator_level") {
                        let value = first.and_then(|t| token_float(t, program)).unwrap_or(0.0);
                        let color = metadata.level_color;
                        let style = metadata.level_style;
                        let width = metadata.level_width;
                        if metadata.levels.len() < index {
                            metadata.levels.resize(
                                index,
                                IndicatorLevel {
                                    value: 0.0,
                                    color,
                                    style,
                                    width,
                                },
                            );
                        }
                        if let Some(level) = metadata.levels.get_mut(index - 1) {
                            *level = IndicatorLevel {
                                value,
                                color,
                                style,
                                width,
                            };
                        }
                    }
                }
            }
        }
        if metadata.plot_count == 0 {
            metadata.plot_count = metadata.plots.len();
        }
        while metadata.plots.len() < metadata.plot_count {
            metadata.plots.push(PlotSpec::default());
        }
        metadata
    }

    fn ensure_plot_len(&mut self, one_based_index: usize) -> usize {
        let index = one_based_index.saturating_sub(1);
        if self.plots.len() <= index {
            self.plots.resize(index + 1, PlotSpec::default());
        }
        if self.plot_count < self.plots.len() {
            self.plot_count = self.plots.len();
        }
        index
    }
}
