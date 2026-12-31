//! `map.*`, ported from `PineRuntimeSession+Maps.swift`: `map.new<K, V>()` and the operations a map
//! takes, also as methods (`zones.get(k)`). Pure over the run's `RuntimeState`; the session binds
//! the arguments named by `parameters(name)` and calls `call`.

use super::array::{Bound, new_array};
use crate::runtime::containers::{Map, MapKey, Rejected};
use crate::runtime::rewind::Lent;
use crate::runtime::state::RuntimeState;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange, ValueType};

/// Parameter names per operation (by member name, after `map.`), in positional order.
pub fn parameters(name: &str) -> &'static [&'static str] {
    match name.strip_prefix("map.").unwrap_or(name) {
        "new" => &[],
        "put" => &["id", "key", "value"],
        "get" | "contains" | "remove" => &["id", "key"],
        "put_all" => &["id", "id2"],
        _ => &["id"],
    }
}

/// Whether `name` is a `map.*` function this module handles.
pub fn handles(name: &str) -> bool {
    name == "map.new"
        || name
            .strip_prefix("map.")
            .is_some_and(|member| MEMBERS.contains(&member))
}

const MEMBERS: [&str; 10] = [
    "put", "get", "contains", "remove", "size", "clear", "keys", "values", "copy", "put_all",
];

/// Every `map.*` name this module handles, `MEMBERS` in the same order with the prefix.
pub const NAMES: [&str; 11] = [
    "map.new",
    "map.put",
    "map.get",
    "map.contains",
    "map.remove",
    "map.size",
    "map.clear",
    "map.keys",
    "map.values",
    "map.copy",
    "map.put_all",
];

/// `map.member` for a member this module handles, so a method call needs no `format!`.
pub fn qualified(member: &str) -> Option<&'static str> {
    MEMBERS
        .iter()
        .position(|candidate| *candidate == member)
        .map(|index| NAMES[index + 1])
}

fn runtime_error(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Runtime, message, range)
}

fn new_map(state: &mut RuntimeState, map: Map) -> RuntimeValue {
    state.next_reference += 1;
    let id = state.next_reference;
    state.maps.insert(id, map);
    RuntimeValue::Ref(RefKind::Map, id)
}

pub(crate) fn construct(state: &mut RuntimeState, types: [ValueType; 2]) -> RuntimeValue {
    new_map(state, Map::typed(types))
}

fn key_of(
    map: &Map,
    value: Option<&RuntimeValue>,
    name: &str,
    range: SourceRange,
) -> Result<MapKey, Diagnostic> {
    value
        .and_then(|value| map.lookup_key(value))
        .ok_or_else(|| {
            runtime_error(
                "PINE4027",
                format!("{name} needs a number, bool, string or color as its key."),
                range,
            )
        })
}

/// The error for a write a map's declared types refuse.
fn refused(name: &str, rejected: Rejected, range: SourceRange) -> Diagnostic {
    match rejected {
        Rejected::Key(None) => runtime_error(
            "PINE4027",
            format!("{name} needs a number, bool, string or color as its key."),
            range,
        ),
        Rejected::Key(Some(kind)) => runtime_error(
            "PINE4040",
            format!("{name}: the key must be {}.", kind.name()),
            range,
        ),
        Rejected::Value(kind) => runtime_error(
            "PINE4040",
            format!("{name}: the value must be {}.", kind.name()),
            range,
        ),
    }
}

pub fn call(
    name: &str,
    bound: &Bound,
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    run(
        name,
        Operands {
            id: bound.get("id"),
            key: bound.get("key"),
            third: bound.get("value").or_else(|| bound.get("id2")),
        },
        state,
        range,
    )
}

/// `call` for arguments in `parameters(name)` order, none of them named: the session's hot path,
/// which binds nothing by name. A slot the script left out reads as `na`, as it does bound.
pub fn call_positional(
    name: &str,
    arguments: &[RuntimeValue],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    // Each operand sits where `parameters(name)` puts it, as `call` binds it by name: `put_all` has no
    // key, so its second map is the second argument.
    let parameters = parameters(name);
    let operand = |names: &[&str]| {
        let position = parameters.iter().position(|p| names.contains(p))?;
        arguments.get(position)
    };
    run(
        name,
        Operands {
            id: operand(&["id"]),
            key: operand(&["key"]),
            third: operand(&["value", "id2"]),
        },
        state,
        range,
    )
}

/// The arguments of one operation: the map, the key, and the value (`put`) or second map (`put_all`).
struct Operands<'a> {
    id: Option<&'a RuntimeValue>,
    key: Option<&'a RuntimeValue>,
    third: Option<&'a RuntimeValue>,
}

fn run(
    name: &str,
    operands: Operands,
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    if name == "map.new" {
        return Ok(new_map(state, Map::default()));
    }
    let member = name.strip_prefix("map.").unwrap_or(name);
    // TradingView counts none in a `na` map, where every other call on it stops the script.
    if member == "size" && matches!(operands.id, None | Some(RuntimeValue::Na)) {
        return Ok(RuntimeValue::Int(0));
    }
    let Some(RuntimeValue::Ref(RefKind::Map, id)) = operands.id else {
        return Err(runtime_error(
            "PINE4026",
            format!("{name} requires a map; got na."),
            range,
        ));
    };
    let id = *id;
    // The map leaves the table while one operation runs on it, so `map.get` in a loop does not copy it.
    let Some(mut map) = state.maps.lend(&id) else {
        return Err(runtime_error(
            "PINE4026",
            format!("{name} requires a map; got na."),
            range,
        ));
    };
    let outcome = apply(member, name, operands, &mut map, id, state, range);
    state.maps.give_back(id, map);
    outcome
}

fn apply(
    member: &str,
    name: &str,
    operands: Operands,
    map: &mut Lent<Map>,
    id: usize,
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    Ok(match member {
        "put" => {
            let key = operands.key.unwrap_or(&RuntimeValue::Na);
            let value = operands.third.cloned().unwrap_or(RuntimeValue::Na);
            // The value the key had before, or what an absent key reads as.
            let absent = map.absent();
            map.insert(key, value)
                .map_err(|rejected| refused(name, rejected, range))?
                .unwrap_or(absent)
        }
        "get" => map
            .value(&key_of(map, operands.key, name, range)?)
            .cloned()
            .unwrap_or_else(|| map.absent()),
        "contains" => RuntimeValue::Bool(map.contains(&key_of(map, operands.key, name, range)?)),
        "remove" => {
            let key = key_of(map, operands.key, name, range)?;
            let absent = map.absent();
            map.remove(&key).unwrap_or(absent)
        }
        "size" => RuntimeValue::Int(map.count() as i64),
        "clear" => {
            map.clear();
            RuntimeValue::Void
        }
        "keys" => new_array(state, map.keys()),
        "values" => new_array(state, map.values()),
        "copy" => new_map(state, Map::clone(map)),
        "put_all" => {
            let Some(RuntimeValue::Ref(RefKind::Map, other_id)) = operands.third else {
                return Err(runtime_error(
                    "PINE4026",
                    "map.put_all requires a map; got na.".to_owned(),
                    range,
                ));
            };
            // `m.put_all(m)` reads the map that is out of the table right now.
            let other = if *other_id == id {
                Some(Map::clone(map))
            } else {
                state.maps.get(other_id).cloned()
            }
            .ok_or_else(|| {
                runtime_error(
                    "PINE4026",
                    "map.put_all requires a map; got na.".to_owned(),
                    range,
                )
            })?;
            map.put_all(&other)
                .map_err(|rejected| refused(name, rejected, range))?;
            RuntimeValue::Void
        }
        _ => {
            return Err(runtime_error(
                "PINE4007",
                format!("Unknown or unsupported function '{name}'."),
                range,
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Bool, Float, Int, Na};

    fn s(text: &str) -> RuntimeValue {
        RuntimeValue::String(text.to_owned())
    }

    fn run(
        state: &mut RuntimeState,
        name: &str,
        arguments: &[RuntimeValue],
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound: Bound = parameters(name)
            .iter()
            .zip(arguments)
            .map(|(parameter, value)| (*parameter, value.clone()))
            .collect();
        call(name, &bound, state, SourceRange::ZERO)
    }

    fn ok(state: &mut RuntimeState, name: &str, arguments: &[RuntimeValue]) -> RuntimeValue {
        run(state, name, arguments).unwrap_or_else(|e| panic!("{name}: {}", e.message))
    }

    fn items(state: &RuntimeState, array: &RuntimeValue) -> Vec<RuntimeValue> {
        match array {
            RuntimeValue::Ref(RefKind::Array, id) => {
                state.arrays.items(*id).expect("array").to_vec()
            }
            other => panic!("not an array: {other:?}"),
        }
    }

    #[test]
    fn put_get_contains_and_remove() {
        let mut state = RuntimeState::default();
        let map = ok(&mut state, "map.new", &[]);
        assert_eq!(
            ok(&mut state, "map.put", &[map.clone(), s("a"), Int(1)]),
            RuntimeValue::Na
        );
        ok(&mut state, "map.put", &[map.clone(), s("b"), Float(2.5)]);
        assert_eq!(ok(&mut state, "map.get", &[map.clone(), s("a")]), Int(1));
        assert_eq!(
            ok(&mut state, "map.get", &[map.clone(), s("zzz")]),
            Na,
            "a missing key is na"
        );
        assert_eq!(
            ok(&mut state, "map.contains", &[map.clone(), s("b")]),
            Bool(true)
        );
        assert_eq!(
            ok(&mut state, "map.size", std::slice::from_ref(&map)),
            Int(2)
        );
        ok(&mut state, "map.put", &[map.clone(), s("a"), Int(9)]);
        assert_eq!(
            ok(&mut state, "map.get", &[map.clone(), s("a")]),
            Int(9),
            "put replaces"
        );
        assert_eq!(
            ok(&mut state, "map.size", std::slice::from_ref(&map)),
            Int(2),
            "and does not grow"
        );
        assert_eq!(ok(&mut state, "map.remove", &[map.clone(), s("a")]), Int(9));
        assert_eq!(
            ok(&mut state, "map.remove", &[map.clone(), s("a")]),
            Na,
            "already gone"
        );
        assert_eq!(
            ok(&mut state, "map.contains", &[map.clone(), s("a")]),
            Bool(false)
        );
        ok(&mut state, "map.clear", std::slice::from_ref(&map));
        assert_eq!(ok(&mut state, "map.size", &[map]), Int(0));
    }

    #[test]
    fn keys_and_values_come_back_in_insertion_order() {
        let mut state = RuntimeState::default();
        let map = ok(&mut state, "map.new", &[]);
        for (key, value) in [("z", 1), ("a", 2), ("m", 3)] {
            ok(&mut state, "map.put", &[map.clone(), s(key), Int(value)]);
        }
        let keys = ok(&mut state, "map.keys", std::slice::from_ref(&map));
        assert_eq!(items(&state, &keys), [s("z"), s("a"), s("m")]);
        let values = ok(&mut state, "map.values", std::slice::from_ref(&map));
        assert_eq!(items(&state, &values), [Int(1), Int(2), Int(3)]);
        ok(&mut state, "map.put", &[map.clone(), s("z"), Int(7)]);
        let again = ok(&mut state, "map.keys", &[map]);
        assert_eq!(
            items(&state, &again),
            [s("z"), s("a"), s("m")],
            "replacing keeps the slot"
        );
    }

    #[test]
    fn keys_may_be_numbers_bools_strings_or_colors() {
        let mut state = RuntimeState::default();
        let map = ok(&mut state, "map.new", &[]);
        for key in [
            Int(1),
            Float(2.5),
            Bool(true),
            s("k"),
            RuntimeValue::Color(0xFF00_00FF),
        ] {
            ok(&mut state, "map.put", &[map.clone(), key.clone(), s("v")]);
            assert_eq!(ok(&mut state, "map.get", &[map.clone(), key]), s("v"));
        }
        assert_eq!(
            ok(&mut state, "map.get", &[map.clone(), Float(1.0)]),
            s("v"),
            "1.0 is the key 1"
        );
        let array = new_array(&mut state, Vec::new());
        let error = run(&mut state, "map.put", &[map.clone(), array, Int(1)]).unwrap_err();
        assert_eq!(error.code, "PINE4027");
        assert!(
            error
                .message
                .contains("map.put needs a number, bool, string or color")
        );
    }

    /// Expected values measured on TradingView (2026-12-24, v6).
    #[test]
    fn na_is_a_key_like_any_other() {
        for key_type in [ValueType::Int, ValueType::Float, ValueType::Color] {
            let mut state = RuntimeState::default();
            let map = construct(&mut state, [key_type, ValueType::Int]);
            assert_eq!(ok(&mut state, "map.get", &[map.clone(), Na]), Na);
            assert_eq!(
                ok(&mut state, "map.contains", &[map.clone(), Na]),
                Bool(false)
            );
            ok(&mut state, "map.put", &[map.clone(), Na, Int(1)]);
            assert_eq!(
                ok(
                    &mut state,
                    "map.put",
                    &[map.clone(), Float(f64::NAN), Int(2)]
                ),
                Int(1)
            );
            let keys = ok(&mut state, "map.keys", std::slice::from_ref(&map));
            let RuntimeValue::Ref(RefKind::Array, keys) = keys else {
                panic!("keys is an array");
            };
            assert_eq!(state.arrays.items(keys), Some(&[Na][..]));
            assert_eq!(ok(&mut state, "map.remove", &[map.clone(), Na]), Int(2));
            assert_eq!(
                ok(&mut state, "map.size", std::slice::from_ref(&map)),
                Int(0)
            );
            // What a division by zero gives is `na` too.
            ok(
                &mut state,
                "map.put",
                &[map.clone(), Float(f64::INFINITY), Int(3)],
            );
            assert_eq!(ok(&mut state, "map.get", &[map, Na]), Int(3));
        }
        let mut state = RuntimeState::default();
        let map = construct(&mut state, [ValueType::String, ValueType::Int]);
        ok(&mut state, "map.put", &[map.clone(), Na, Int(1)]);
        assert_eq!(ok(&mut state, "map.get", &[map, s("")]), Int(1));
    }

    #[test]
    fn copies_are_independent_and_put_all_merges() {
        let mut state = RuntimeState::default();
        let a = ok(&mut state, "map.new", &[]);
        ok(&mut state, "map.put", &[a.clone(), s("x"), Int(1)]);
        let copy = ok(&mut state, "map.copy", std::slice::from_ref(&a));
        ok(&mut state, "map.put", &[copy.clone(), s("y"), Int(2)]);
        assert_eq!(
            ok(&mut state, "map.size", std::slice::from_ref(&a)),
            Int(1),
            "the original is untouched"
        );
        assert_eq!(
            ok(&mut state, "map.size", std::slice::from_ref(&copy)),
            Int(2)
        );
        ok(&mut state, "map.put", &[a.clone(), s("x"), Int(100)]);
        ok(&mut state, "map.put_all", &[a.clone(), copy.clone()]);
        assert_eq!(
            ok(&mut state, "map.get", &[a.clone(), s("x")]),
            Int(1),
            "the merged map wins"
        );
        assert_eq!(ok(&mut state, "map.get", &[a, s("y")]), Int(2));
        assert_eq!(
            run(&mut state, "map.put_all", &[copy, Na])
                .unwrap_err()
                .code,
            "PINE4026"
        );
    }

    #[test]
    fn positional_calls_match_bound_calls() {
        let mut bound_state = RuntimeState::default();
        let mut positional_state = RuntimeState::default();
        let bound_map = ok(&mut bound_state, "map.new", &[]);
        let positional_map =
            call_positional("map.new", &[], &mut positional_state, SourceRange::ZERO).unwrap();
        assert_eq!(bound_map, positional_map);
        let steps: [(&str, Vec<RuntimeValue>); 8] = [
            ("map.put", vec![bound_map.clone(), Int(1), Float(2.5)]),
            ("map.put", vec![bound_map.clone(), s("k"), Int(7)]),
            ("map.put", vec![bound_map.clone(), Float(1.0), Int(9)]),
            ("map.get", vec![bound_map.clone(), Int(1)]),
            ("map.get", vec![bound_map.clone(), Int(404)]),
            ("map.contains", vec![bound_map.clone(), s("k")]),
            ("map.size", vec![bound_map.clone()]),
            ("map.remove", vec![bound_map.clone(), s("k")]),
        ];
        for (name, arguments) in steps {
            let expected = ok(&mut bound_state, name, &arguments);
            let actual =
                call_positional(name, &arguments, &mut positional_state, SourceRange::ZERO)
                    .unwrap_or_else(|e| panic!("{name}: {}", e.message));
            assert_eq!(actual, expected, "{name}");
        }
        assert_eq!(bound_state.maps, positional_state.maps);
        // A slot the script left out is `na` as a value; a key left out is still missing.
        call_positional(
            "map.put",
            &[bound_map.clone(), Int(5)],
            &mut positional_state,
            SourceRange::ZERO,
        )
        .unwrap();
        assert_eq!(
            call_positional(
                "map.get",
                &[bound_map.clone(), Int(5)],
                &mut positional_state,
                SourceRange::ZERO
            )
            .unwrap(),
            Na
        );
        assert_eq!(
            call_positional(
                "map.get",
                &[bound_map],
                &mut positional_state,
                SourceRange::ZERO
            )
            .unwrap_err()
            .code,
            "PINE4027"
        );
        assert_eq!(
            call_positional("map.get", &[], &mut positional_state, SourceRange::ZERO)
                .unwrap_err()
                .code,
            "PINE4026"
        );
    }

    #[test]
    fn a_non_map_or_unknown_member_is_an_error() {
        let mut state = RuntimeState::default();
        let error = run(&mut state, "map.get", &[Na, s("k")]).unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("PINE4026", "map.get requires a map; got na.")
        );
        let map = ok(&mut state, "map.new", &[]);
        assert_eq!(
            run(&mut state, "map.nope", &[map]).unwrap_err().code,
            "PINE4007"
        );
        assert!(
            handles("map.new")
                && handles("map.put_all")
                && !handles("map.nope")
                && !handles("array.get")
        );
        assert_eq!(parameters("map.put"), ["id", "key", "value"]);
        assert_eq!(parameters("map.size"), ["id"]);
    }
}
