//! Lowering from the checked program to an executable form: call sites are bound to concrete
//! functions/built-in ids, struct fields to flattened slots and a resolved syntax tree is kept
//! for the interpreter. No variable name is looked up at run time.

use std::collections::HashMap;

use crate::check::CheckedProgram;
use crate::check::types::{FunctionId, Type, TypeDefId};
use crate::indicator::IndicatorMetadata;
use crate::intern::Symbol;
use crate::scope::Binding;
use crate::syntax::ast::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum BuiltinId {
    MathAbs,
    MathArccos,
    MathArcsin,
    MathArctan,
    MathCeil,
    MathCos,
    MathExp,
    MathFloor,
    MathLog,
    MathLog10,
    MathMax,
    MathMin,
    MathMod,
    MathPow,
    MathRand,
    MathRound,
    MathSin,
    MathSqrt,
    MathSrand,
    MathTan,
    MathIsValidNumber,
    StringLen,
    StringSubstr,
    StringFind,
    StringReplace,
    StringSplit,
    StringFormat,
    StringConcatenate,
    StringTrimLeft,
    StringTrimRight,
    StringToLower,
    StringToUpper,
    StringGetCharacter,
    StringSetCharacter,
    StringBufferLen,
    StringFill,
    StringReserve,
    StringInit,
    StringCompare,
    DoubleToString,
    NormalizeDouble,
    IntegerToString,
    StringToInteger,
    StringToDouble,
    CharToString,
    StringToCharArray,
    CharArrayToString,
    ShortToString,
    ShortArrayToString,
    StringToShortArray,
    ColorToString,
    StringToColor,
    EnumToString,
    TimeToString,
    StringToTime,
    TimeToStruct,
    StructToTime,
    ColorToARGB,
    ColorToPRGB,
    ArrayResize,
    ArraySize,
    ArrayRange,
    ArrayGetAsSeries,
    ArraySetAsSeries,
    ArrayIsSeries,
    ArrayIsDynamic,
    ArrayInitialize,
    ArrayFill,
    ArrayCopy,
    ArraySort,
    ArrayBsearch,
    ArrayMaximum,
    ArrayMinimum,
    ArrayInsert,
    ArrayRemove,
    ArrayReverse,
    ArraySwap,
    ArrayFree,
    TimeCurrent,
    TimeLocal,
    TimeGMT,
    TimeTradeServer,
    Print,
    PrintFormat,
    Comment,
    Alert,
    GetLastError,
    ResetLastError,
    SetUserError,
    GetTickCount,
    GetTickCount64,
    GetMicrosecondCount,
    IsStopped,
    UninitializeReason,
    TerminalInfoInteger,
    TerminalInfoDouble,
    TerminalInfoString,
    MQLInfoInteger,
    MQLInfoString,
    SetIndexBuffer,
    PlotIndexSetInteger,
    PlotIndexSetDouble,
    PlotIndexSetString,
    PlotIndexGetInteger,
    IndicatorSetInteger,
    IndicatorSetDouble,
    IndicatorSetString,
    IndicatorParameters,
    IndicatorRelease,
    CopyBuffer,
    BarsCalculated,
    Bars,
    SeriesInfoInteger,
    CopyRates,
    CopyTime,
    CopyOpen,
    CopyHigh,
    CopyLow,
    CopyClose,
    CopyTickVolume,
    CopyRealVolume,
    CopySpread,
    ITime,
    IOpen,
    IHigh,
    ILow,
    IClose,
    ITickVolume,
    IRealVolume,
    IVolume,
    ISpread,
    IBars,
    IBarShift,
    IHighest,
    ILowest,
    Symbol,
    Period,
    Digits,
    Point,
    SymbolInfoDouble,
    SymbolInfoInteger,
    SymbolInfoString,
    SymbolInfoTick,
    EventSetTimer,
    EventSetMillisecondTimer,
    EventKillTimer,
    EventChartCustom,
    IMA,
    IRSI,
    IATR,
    IMACD,
    IBANDS,
    ISTOCHASTIC,
    IADX,
    ICCI,
    ISTDDEV,
    IMOMENTUM,
    IOBV,
    IVOLUMES,
    ISAR,
    ICUSTOM,
    ObjectCreate,
    ObjectDelete,
    ObjectFind,
    ObjectName,
    ObjectsTotal,
    ObjectsDeleteAll,
    ObjectMove,
    ObjectSetInteger,
    ObjectSetDouble,
    ObjectSetString,
    ObjectGetInteger,
    ObjectGetDouble,
    ObjectGetString,
    ObjectGetTimeByValue,
    ObjectGetValueByTime,
    ChartRedraw,
    ChartID,
    ChartWindowFind,
    ChartGetInteger,
    ChartGetDouble,
    ChartGetString,
    ChartSetInteger,
    ChartSetDouble,
    ChartSetString,
}

impl BuiltinId {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "MathAbs" => Self::MathAbs,
            "MathArccos" => Self::MathArccos,
            "MathArcsin" => Self::MathArcsin,
            "MathArctan" => Self::MathArctan,
            "MathCeil" => Self::MathCeil,
            "MathCos" => Self::MathCos,
            "MathExp" => Self::MathExp,
            "MathFloor" => Self::MathFloor,
            "MathLog" => Self::MathLog,
            "MathLog10" => Self::MathLog10,
            "MathMax" => Self::MathMax,
            "MathMin" => Self::MathMin,
            "MathMod" => Self::MathMod,
            "MathPow" => Self::MathPow,
            "MathRand" => Self::MathRand,
            "MathRound" => Self::MathRound,
            "MathSin" => Self::MathSin,
            "MathSqrt" => Self::MathSqrt,
            "MathSrand" => Self::MathSrand,
            "MathTan" => Self::MathTan,
            "MathIsValidNumber" => Self::MathIsValidNumber,
            "StringLen" => Self::StringLen,
            "StringSubstr" => Self::StringSubstr,
            "StringFind" => Self::StringFind,
            "StringReplace" => Self::StringReplace,
            "StringSplit" => Self::StringSplit,
            "StringFormat" => Self::StringFormat,
            "StringConcatenate" => Self::StringConcatenate,
            "StringTrimLeft" => Self::StringTrimLeft,
            "StringTrimRight" => Self::StringTrimRight,
            "StringToLower" => Self::StringToLower,
            "StringToUpper" => Self::StringToUpper,
            "StringGetCharacter" => Self::StringGetCharacter,
            "StringSetCharacter" => Self::StringSetCharacter,
            "StringBufferLen" => Self::StringBufferLen,
            "StringFill" => Self::StringFill,
            "StringReserve" => Self::StringReserve,
            "StringInit" => Self::StringInit,
            "StringCompare" => Self::StringCompare,
            "DoubleToString" => Self::DoubleToString,
            "NormalizeDouble" => Self::NormalizeDouble,
            "IntegerToString" => Self::IntegerToString,
            "StringToInteger" => Self::StringToInteger,
            "StringToDouble" => Self::StringToDouble,
            "CharToString" => Self::CharToString,
            "StringToCharArray" => Self::StringToCharArray,
            "CharArrayToString" => Self::CharArrayToString,
            "ShortToString" => Self::ShortToString,
            "ShortArrayToString" => Self::ShortArrayToString,
            "StringToShortArray" => Self::StringToShortArray,
            "ColorToString" => Self::ColorToString,
            "StringToColor" => Self::StringToColor,
            "EnumToString" => Self::EnumToString,
            "TimeToString" => Self::TimeToString,
            "StringToTime" => Self::StringToTime,
            "TimeToStruct" => Self::TimeToStruct,
            "StructToTime" => Self::StructToTime,
            "ColorToARGB" => Self::ColorToARGB,
            "ColorToPRGB" => Self::ColorToPRGB,
            "ArrayResize" => Self::ArrayResize,
            "ArraySize" => Self::ArraySize,
            "ArrayRange" => Self::ArrayRange,
            "ArrayGetAsSeries" => Self::ArrayGetAsSeries,
            "ArraySetAsSeries" => Self::ArraySetAsSeries,
            "ArrayIsSeries" => Self::ArrayIsSeries,
            "ArrayIsDynamic" => Self::ArrayIsDynamic,
            "ArrayInitialize" => Self::ArrayInitialize,
            "ArrayFill" => Self::ArrayFill,
            "ArrayCopy" => Self::ArrayCopy,
            "ArraySort" => Self::ArraySort,
            "ArrayBsearch" => Self::ArrayBsearch,
            "ArrayMaximum" => Self::ArrayMaximum,
            "ArrayMinimum" => Self::ArrayMinimum,
            "ArrayInsert" => Self::ArrayInsert,
            "ArrayRemove" => Self::ArrayRemove,
            "ArrayReverse" => Self::ArrayReverse,
            "ArraySwap" => Self::ArraySwap,
            "ArrayFree" => Self::ArrayFree,
            "TimeCurrent" => Self::TimeCurrent,
            "TimeLocal" => Self::TimeLocal,
            "TimeGMT" => Self::TimeGMT,
            "TimeTradeServer" => Self::TimeTradeServer,
            "Print" => Self::Print,
            "PrintFormat" => Self::PrintFormat,
            "Comment" => Self::Comment,
            "Alert" => Self::Alert,
            "GetLastError" => Self::GetLastError,
            "ResetLastError" => Self::ResetLastError,
            "SetUserError" => Self::SetUserError,
            "GetTickCount" => Self::GetTickCount,
            "GetTickCount64" => Self::GetTickCount64,
            "GetMicrosecondCount" => Self::GetMicrosecondCount,
            "IsStopped" => Self::IsStopped,
            "UninitializeReason" => Self::UninitializeReason,
            "TerminalInfoInteger" => Self::TerminalInfoInteger,
            "TerminalInfoDouble" => Self::TerminalInfoDouble,
            "TerminalInfoString" => Self::TerminalInfoString,
            "MQLInfoInteger" => Self::MQLInfoInteger,
            "MQLInfoString" => Self::MQLInfoString,
            "SetIndexBuffer" => Self::SetIndexBuffer,
            "PlotIndexSetInteger" => Self::PlotIndexSetInteger,
            "PlotIndexSetDouble" => Self::PlotIndexSetDouble,
            "PlotIndexSetString" => Self::PlotIndexSetString,
            "PlotIndexGetInteger" => Self::PlotIndexGetInteger,
            "IndicatorSetInteger" => Self::IndicatorSetInteger,
            "IndicatorSetDouble" => Self::IndicatorSetDouble,
            "IndicatorSetString" => Self::IndicatorSetString,
            "IndicatorParameters" => Self::IndicatorParameters,
            "IndicatorRelease" => Self::IndicatorRelease,
            "CopyBuffer" => Self::CopyBuffer,
            "BarsCalculated" => Self::BarsCalculated,
            "Bars" => Self::Bars,
            "SeriesInfoInteger" => Self::SeriesInfoInteger,
            "CopyRates" => Self::CopyRates,
            "CopyTime" => Self::CopyTime,
            "CopyOpen" => Self::CopyOpen,
            "CopyHigh" => Self::CopyHigh,
            "CopyLow" => Self::CopyLow,
            "CopyClose" => Self::CopyClose,
            "CopyTickVolume" => Self::CopyTickVolume,
            "CopyRealVolume" => Self::CopyRealVolume,
            "CopySpread" => Self::CopySpread,
            "iTime" => Self::ITime,
            "iOpen" => Self::IOpen,
            "iHigh" => Self::IHigh,
            "iLow" => Self::ILow,
            "iClose" => Self::IClose,
            "iTickVolume" => Self::ITickVolume,
            "iRealVolume" => Self::IRealVolume,
            "iVolume" => Self::IVolume,
            "iSpread" => Self::ISpread,
            "iBars" => Self::IBars,
            "iBarShift" => Self::IBarShift,
            "iHighest" => Self::IHighest,
            "iLowest" => Self::ILowest,
            "Symbol" => Self::Symbol,
            "Period" => Self::Period,
            "Digits" => Self::Digits,
            "Point" => Self::Point,
            "SymbolInfoDouble" => Self::SymbolInfoDouble,
            "SymbolInfoInteger" => Self::SymbolInfoInteger,
            "SymbolInfoString" => Self::SymbolInfoString,
            "SymbolInfoTick" => Self::SymbolInfoTick,
            "EventSetTimer" => Self::EventSetTimer,
            "EventSetMillisecondTimer" => Self::EventSetMillisecondTimer,
            "EventKillTimer" => Self::EventKillTimer,
            "EventChartCustom" => Self::EventChartCustom,
            "iMA" => Self::IMA,
            "iRSI" => Self::IRSI,
            "iATR" => Self::IATR,
            "iMACD" => Self::IMACD,
            "iBands" => Self::IBANDS,
            "iStochastic" => Self::ISTOCHASTIC,
            "iADX" => Self::IADX,
            "iCCI" => Self::ICCI,
            "iStdDev" => Self::ISTDDEV,
            "iMomentum" => Self::IMOMENTUM,
            "iOBV" => Self::IOBV,
            "iVolumes" => Self::IVOLUMES,
            "iSAR" => Self::ISAR,
            "iCustom" => Self::ICUSTOM,
            "ObjectCreate" => Self::ObjectCreate,
            "ObjectDelete" => Self::ObjectDelete,
            "ObjectFind" => Self::ObjectFind,
            "ObjectName" => Self::ObjectName,
            "ObjectsTotal" => Self::ObjectsTotal,
            "ObjectsDeleteAll" => Self::ObjectsDeleteAll,
            "ObjectMove" => Self::ObjectMove,
            "ObjectSetInteger" => Self::ObjectSetInteger,
            "ObjectSetDouble" => Self::ObjectSetDouble,
            "ObjectSetString" => Self::ObjectSetString,
            "ObjectGetInteger" => Self::ObjectGetInteger,
            "ObjectGetDouble" => Self::ObjectGetDouble,
            "ObjectGetString" => Self::ObjectGetString,
            "ObjectGetTimeByValue" => Self::ObjectGetTimeByValue,
            "ObjectGetValueByTime" => Self::ObjectGetValueByTime,
            "ChartRedraw" => Self::ChartRedraw,
            "ChartID" => Self::ChartID,
            "ChartWindowFind" => Self::ChartWindowFind,
            "ChartGetInteger" => Self::ChartGetInteger,
            "ChartGetDouble" => Self::ChartGetDouble,
            "ChartGetString" => Self::ChartGetString,
            "ChartSetInteger" => Self::ChartSetInteger,
            "ChartSetDouble" => Self::ChartSetDouble,
            "ChartSetString" => Self::ChartSetString,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum StringMethodId {
    Length,
    Substr,
    Find,
    Replace,
    Split,
    TrimLeft,
    TrimRight,
    Init,
    Fill,
    Reserve,
    Compare,
}

impl StringMethodId {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Length" => Self::Length,
            "Substr" => Self::Substr,
            "Find" => Self::Find,
            "Replace" => Self::Replace,
            "Split" => Self::Split,
            "TrimLeft" => Self::TrimLeft,
            "TrimRight" => Self::TrimRight,
            "Init" => Self::Init,
            "Fill" => Self::Fill,
            "Reserve" => Self::Reserve,
            "Compare" => Self::Compare,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub enum CallTarget {
    User(FunctionId),
    Method(FunctionId),
    Builtin(BuiltinId),
    StringMethod(StringMethodId),
    ArraySize,
    Unsupported(&'static str),
    Indirect,
}

#[derive(Clone, Debug)]
pub struct LoweredProgram {
    pub program: CheckedProgram,
    pub struct_fields: HashMap<TypeDefId, Vec<(Symbol, Type)>>,
    pub field_slots: HashMap<(TypeDefId, Symbol), usize>,
    pub call_targets: HashMap<ExprId, CallTarget>,
    pub free_functions: HashMap<String, Vec<FunctionId>>,
    pub indicator: IndicatorMetadata,
}

impl LoweredProgram {
    pub fn field_slot(&self, class_id: TypeDefId, name: Symbol) -> Option<usize> {
        self.field_slots.get(&(class_id, name)).copied()
    }

    pub fn field_type(&self, class_id: TypeDefId, index: usize) -> Option<&Type> {
        self.struct_fields
            .get(&class_id)
            .and_then(|fields| fields.get(index))
            .map(|(_, ty)| ty)
    }

    pub fn fields(&self, class_id: TypeDefId) -> &[(Symbol, Type)] {
        self.struct_fields.get(&class_id).map_or(&[], Vec::as_slice)
    }
}

fn flatten_fields(
    table: &crate::check::table::SymbolTable,
    id: TypeDefId,
    out: &mut Vec<(Symbol, Type)>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    let Some(def) = table.type_defs.get(id as usize) else {
        return;
    };
    let crate::check::table::TypeKind::Struct(info) = &def.kind else {
        return;
    };
    if let Some(base) = info.base {
        flatten_fields(table, base, out, depth + 1);
    }
    for field in &info.fields {
        out.push((field.name, field.type_.clone()));
    }
}

pub fn lower(program: CheckedProgram) -> LoweredProgram {
    let indicator = IndicatorMetadata::extract(&program);
    let mut struct_fields: HashMap<TypeDefId, Vec<(Symbol, Type)>> = HashMap::new();
    let mut field_slots: HashMap<(TypeDefId, Symbol), usize> = HashMap::new();
    for def in &program.table.type_defs {
        if def.is_struct() {
            let mut fields = Vec::new();
            flatten_fields(&program.table, def.id, &mut fields, 0);
            for (index, (name, _)) in fields.iter().enumerate() {
                field_slots.insert((def.id, *name), index);
            }
            struct_fields.insert(def.id, fields);
        }
    }

    let mut free_functions: HashMap<String, Vec<FunctionId>> = HashMap::new();
    for function in &program.table.functions {
        if function.owner.is_none() && function.kind == crate::check::table::FunctionKind::Free {
            let name = program.interner.resolve(function.name).to_owned();
            free_functions.entry(name).or_default().push(function.id);
        }
    }

    let tree = &program.tree;
    let mut call_targets: HashMap<ExprId, CallTarget> = HashMap::new();
    for (index, expr) in tree.exprs.iter().enumerate() {
        let ExprKind::Call { callee, .. } = &expr.kind else {
            continue;
        };
        let call_id = ExprId(u32::try_from(index).unwrap_or(u32::MAX));
        let Some(callee_expr) = tree.expr(*callee) else {
            continue;
        };
        let binding_at = |span: crate::span::Span| program.bindings.uses.get(&span).cloned();
        let target = match &callee_expr.kind {
            ExprKind::Member { target, name } => {
                let receiver_type = program.info.expr_types.get(target);
                let text = program.interner.resolve(*name);
                if matches!(receiver_type, Some(Type::String)) {
                    StringMethodId::from_name(text)
                        .map_or(CallTarget::Indirect, CallTarget::StringMethod)
                } else if matches!(receiver_type, Some(Type::Array(_))) && text == "Size" {
                    CallTarget::ArraySize
                } else if let Some(Binding::Function(fid)) = binding_at(expr.span) {
                    CallTarget::Method(fid)
                } else if let Some(Binding::Function(fid)) = binding_at(callee_expr.span) {
                    CallTarget::Method(fid)
                } else {
                    CallTarget::Indirect
                }
            }
            ExprKind::Template { .. } => match binding_at(expr.span) {
                Some(Binding::Function(fid)) => CallTarget::User(fid),
                _ => CallTarget::Indirect,
            },
            ExprKind::Ident(_) | ExprKind::Qualified(_) => {
                let binding = binding_at(callee_expr.span).or_else(|| binding_at(expr.span));
                match binding {
                    Some(Binding::Function(fid)) => CallTarget::User(fid),
                    Some(Binding::BuiltinFunction(symbol)) => {
                        let text = program.interner.resolve(symbol);
                        if let Some(id) = BuiltinId::from_name(text) {
                            CallTarget::Builtin(id)
                        } else {
                            let name = program
                                .table
                                .builtin_functions
                                .keys()
                                .find(|name| **name == text)
                                .copied()
                                .unwrap_or("unknown built-in");
                            CallTarget::Unsupported(name)
                        }
                    }
                    Some(Binding::Overload { candidates, .. }) => candidates
                        .first()
                        .copied()
                        .map_or(CallTarget::Indirect, CallTarget::User),
                    _ => CallTarget::Indirect,
                }
            }
            _ => CallTarget::Indirect,
        };
        call_targets.insert(call_id, target);
    }

    LoweredProgram {
        program,
        struct_fields,
        field_slots,
        call_targets,
        free_functions,
        indicator,
    }
}
