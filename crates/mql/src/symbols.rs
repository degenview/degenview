//! Symbol catalogue for editing: keywords, built-in functions/constants and the names a parsed
//! file declares. The editor uses this without compiling.

use crate::intern::Interner;
use crate::syntax::ast::{
    ClassDecl, EnumDecl, FunctionName, Item, ItemKind, NamespaceDecl, SyntaxTree,
};

/// Every MQL5 keyword (including primitive type names).
pub const KEYWORDS: &[&str] = &[
    "break",
    "case",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "extern",
    "false",
    "final",
    "for",
    "if",
    "input",
    "namespace",
    "new",
    "NULL",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "return",
    "sinput",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "this",
    "true",
    "typedef",
    "typename",
    "union",
    "virtual",
    "void",
    "while",
    "bool",
    "char",
    "uchar",
    "short",
    "ushort",
    "int",
    "uint",
    "long",
    "ulong",
    "float",
    "double",
    "string",
    "datetime",
    "color",
];

/// Built-in functions this engine implements or recognises (stages 3–5 of the design).
pub const BUILTIN_FUNCTIONS: &[&str] = &[
    // Math (stage 3)
    "MathAbs",
    "MathArccos",
    "MathArcsin",
    "MathArctan",
    "MathCeil",
    "MathCos",
    "MathExp",
    "MathFloor",
    "MathLog",
    "MathLog10",
    "MathMax",
    "MathMin",
    "MathMod",
    "MathPow",
    "MathRand",
    "MathRound",
    "MathSin",
    "MathSqrt",
    "MathSrand",
    "MathTan",
    "MathIsValidNumber",
    // String (stage 3)
    "StringLen",
    "StringSubstr",
    "StringFind",
    "StringReplace",
    "StringSplit",
    "StringFormat",
    "StringConcatenate",
    "StringTrimLeft",
    "StringTrimRight",
    "StringToLower",
    "StringToUpper",
    "StringGetCharacter",
    "StringSetCharacter",
    "StringBufferLen",
    "StringFill",
    "StringReserve",
    "StringInit",
    "StringCompare",
    // Conversion (stage 3)
    "DoubleToString",
    "NormalizeDouble",
    "IntegerToString",
    "StringToInteger",
    "StringToDouble",
    "CharToString",
    "StringToCharArray",
    "CharArrayToString",
    "ShortToString",
    "ShortArrayToString",
    "StringToShortArray",
    "ColorToString",
    "StringToColor",
    "EnumToString",
    "TimeToString",
    "StringToTime",
    "TimeToStruct",
    "StructToTime",
    "ColorToARGB",
    "ColorToPRGB",
    // Array (stage 3)
    "ArrayResize",
    "ArraySize",
    "ArrayRange",
    "ArrayGetAsSeries",
    "ArraySetAsSeries",
    "ArrayIsSeries",
    "ArrayIsDynamic",
    "ArrayInitialize",
    "ArrayFill",
    "ArrayCopy",
    "ArraySort",
    "ArrayBsearch",
    "ArrayMaximum",
    "ArrayMinimum",
    "ArrayInsert",
    "ArrayRemove",
    "ArrayReverse",
    "ArraySwap",
    "ArrayFree",
    // Date/time (stage 3)
    "TimeCurrent",
    "TimeLocal",
    "TimeGMT",
    "TimeTradeServer",
    // Common (stage 3)
    "Print",
    "PrintFormat",
    "Comment",
    "Alert",
    "GetLastError",
    "ResetLastError",
    "SetUserError",
    "GetTickCount",
    "GetTickCount64",
    "GetMicrosecondCount",
    "IsStopped",
    "UninitializeReason",
    "TerminalInfoInteger",
    "TerminalInfoDouble",
    "TerminalInfoString",
    "MQLInfoInteger",
    "MQLInfoString",
    // Buffers, plots, series and symbol info (stage 4)
    "SetIndexBuffer",
    "PlotIndexSetInteger",
    "PlotIndexSetDouble",
    "PlotIndexSetString",
    "PlotIndexGetInteger",
    "IndicatorSetInteger",
    "IndicatorSetDouble",
    "IndicatorSetString",
    "IndicatorParameters",
    "IndicatorRelease",
    "CopyBuffer",
    "BarsCalculated",
    "Bars",
    "SeriesInfoInteger",
    "CopyRates",
    "CopyTime",
    "CopyOpen",
    "CopyHigh",
    "CopyLow",
    "CopyClose",
    "CopyTickVolume",
    "CopyRealVolume",
    "CopySpread",
    "CopySeries",
    "iTime",
    "iOpen",
    "iHigh",
    "iLow",
    "iClose",
    "iTickVolume",
    "iRealVolume",
    "iVolume",
    "iSpread",
    "iBars",
    "iBarShift",
    "iHighest",
    "iLowest",
    "iMA",
    "iRSI",
    "iATR",
    "iMACD",
    "iBands",
    "iStochastic",
    "iADX",
    "iCCI",
    "iStdDev",
    "iMomentum",
    "iOBV",
    "iVolumes",
    "iSAR",
    "iCustom",
    "Symbol",
    "Period",
    "Digits",
    "Point",
    "SymbolInfoDouble",
    "SymbolInfoInteger",
    "SymbolInfoString",
    "SymbolInfoTick",
    "EventSetTimer",
    "EventSetMillisecondTimer",
    "EventKillTimer",
    "EventChartCustom",
    // Chart objects and chart queries (stage 5)
    "ObjectCreate",
    "ObjectDelete",
    "ObjectFind",
    "ObjectName",
    "ObjectsTotal",
    "ObjectsDeleteAll",
    "ObjectMove",
    "ObjectSetInteger",
    "ObjectSetDouble",
    "ObjectSetString",
    "ObjectGetInteger",
    "ObjectGetDouble",
    "ObjectGetString",
    "ObjectGetTimeByValue",
    "ObjectGetValueByTime",
    "ChartRedraw",
    "ChartID",
    "ChartWindowFind",
    "ChartGetInteger",
    "ChartGetDouble",
    "ChartGetString",
    "ChartSetInteger",
    "ChartSetDouble",
    "ChartSetString",
];

/// Predefined variables, constants and enums the editor highlights and completes.
pub const BUILTIN_CONSTANTS: &[&str] = &[
    "_Digits",
    "_Point",
    "_Period",
    "_Symbol",
    "_Bars",
    "_LastError",
    "_RandomSeed",
    "_StopFlag",
    "_UninitReason",
    "_AppliedTo",
    "_IsX64",
    "EMPTY_VALUE",
    "INVALID_HANDLE",
    "WHOLE_ARRAY",
    "TIME_DATE",
    "TIME_MINUTES",
    "TIME_SECONDS",
    "INIT_SUCCEEDED",
    "INIT_FAILED",
    "INIT_PARAMETERS_INCORRECT",
    "INIT_AGENT_NOT_SUITABLE",
    "REASON_PROGRAM",
    "REASON_REMOVE",
    "REASON_RECOMPILE",
    "REASON_CHARTCHANGE",
    "REASON_CHARTCLOSE",
    "REASON_PARAMETERS",
    "REASON_ACCOUNT",
    "REASON_TEMPLATE",
    "REASON_INITFAILED",
    "REASON_CLOSE",
    "M_PI",
    "DBL_EPSILON",
    "FLT_EPSILON",
    "DBL_MAX",
    "DBL_MIN",
    "DBL_DIG",
    "PRICE_CLOSE",
    "PRICE_OPEN",
    "PRICE_HIGH",
    "PRICE_LOW",
    "PRICE_MEDIAN",
    "PRICE_TYPICAL",
    "PRICE_WEIGHTED",
    "INDICATOR_DATA",
    "INDICATOR_COLOR_INDEX",
    "INDICATOR_CALCULATIONS",
    "DRAW_NONE",
    "DRAW_LINE",
    "DRAW_SECTION",
    "DRAW_HISTOGRAM",
    "DRAW_HISTOGRAM2",
    "DRAW_ARROW",
    "DRAW_FILLING",
    "DRAW_ZIGZAG",
    "DRAW_BARS",
    "DRAW_CANDLES",
    "DRAW_COLOR_LINE",
    "DRAW_COLOR_SECTION",
    "DRAW_COLOR_HISTOGRAM",
    "DRAW_COLOR_ARROW",
    "DRAW_COLOR_HISTOGRAM2",
    "DRAW_COLOR_ZIGZAG",
    "DRAW_COLOR_BARS",
    "DRAW_COLOR_CANDLES",
    "PLOT_DRAW_TYPE",
    "PLOT_LINE_COLOR",
    "PLOT_COLOR_INDEXES",
    "PLOT_LINE_STYLE",
    "PLOT_LINE_WIDTH",
    "PLOT_ARROW",
    "PLOT_ARROW_SHIFT",
    "PLOT_SHIFT",
    "PLOT_DRAW_BEGIN",
    "PLOT_SHOW_DATA",
    "PLOT_EMPTY_VALUE",
    "PLOT_LABEL",
    "INDICATOR_DIGITS",
    "INDICATOR_HEIGHT",
    "INDICATOR_LEVELS",
    "INDICATOR_LEVELVALUE",
    "INDICATOR_MINIMUM",
    "INDICATOR_MAXIMUM",
    "INDICATOR_SHORTNAME",
    "INVALID_HANDLE",
    "CLR_NONE",
    "clrRed",
    "clrGreen",
    "clrBlue",
    "clrWhite",
    "clrBlack",
    "clrYellow",
    "clrGray",
];

/// Names a parsed syntax tree declares, plus the static keyword/builtin lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolCatalog {
    pub declared: Vec<String>,
}

impl SymbolCatalog {
    pub fn from_tree(tree: &SyntaxTree, interner: &Interner) -> Self {
        let mut declared = Vec::new();
        for item in &tree.items {
            collect_item(item, interner, &mut declared);
        }
        declared.sort();
        declared.dedup();
        Self { declared }
    }
}

fn collect_item(item: &Item, interner: &Interner, out: &mut Vec<String>) {
    match &item.kind {
        ItemKind::Function(function) => {
            if !matches!(
                function.name_kind,
                FunctionName::Constructor | FunctionName::Destructor
            ) {
                out.push(interner.resolve(function.name).to_owned());
            }
            if !function.template_params.is_empty() {
                for param in &function.template_params {
                    out.push(interner.resolve(*param).to_owned());
                }
            }
            for param in &function.params {
                if let Some(name) = param.name {
                    out.push(interner.resolve(name).to_owned());
                }
            }
        }
        ItemKind::Class(class) => collect_class(class, interner, out),
        ItemKind::Enum(enum_decl) => collect_enum(enum_decl, interner, out),
        ItemKind::Variables(var) => {
            for decl in &var.decls {
                out.push(interner.resolve(decl.name).to_owned());
            }
        }
        ItemKind::Typedef(typedef) => out.push(interner.resolve(typedef.name).to_owned()),
        ItemKind::Namespace(namespace) => collect_namespace(namespace, interner, out),
        ItemKind::InputGroup { .. } | ItemKind::Error => {}
    }
}

fn collect_class(class: &ClassDecl, interner: &Interner, out: &mut Vec<String>) {
    out.push(interner.resolve(class.name).to_owned());
    for param in &class.template_params {
        out.push(interner.resolve(*param).to_owned());
    }
    for member in &class.members {
        collect_item(member, interner, out);
    }
}

fn collect_enum(enum_decl: &EnumDecl, interner: &Interner, out: &mut Vec<String>) {
    if let Some(name) = enum_decl.name {
        out.push(interner.resolve(name).to_owned());
    }
    for member in &enum_decl.members {
        out.push(interner.resolve(member.name).to_owned());
    }
}

fn collect_namespace(namespace: &NamespaceDecl, interner: &Interner, out: &mut Vec<String>) {
    for segment in &namespace.path {
        out.push(interner.resolve(*segment).to_owned());
    }
    for item in &namespace.items {
        collect_item(item, interner, out);
    }
}
