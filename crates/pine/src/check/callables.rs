//! The functions and methods a script declares, and which of them a call selects. A callable is a
//! top-level `Statement::Function`; its id is its position among them, so the checker's choice can be
//! stored as a number and the session, which counts the same statements, finds the same function.
//!
//! A method is an ordinary callable whose first parameter is the receiver: `x.f(a)` and `f(x, a)`
//! select by the same rules over the same arguments. Overloads are ranked by how exactly each
//! argument fits; a tie of exact fits is ambiguous, a tie that rests on something the checker does
//! not know is left to the run (`Resolution::Dynamic`).

use std::collections::{HashMap, HashSet};

use super::types::{Fit, Ty, qualifier_fits};
use crate::syntax::ast::{FunctionKind, Qualifier, Statement};

/// What a worse type fit adds to a rank, which outweighs any difference in qualifier (at most 3).
const TYPE_STEP: u32 = 10;

fn level(qualifier: Qualifier) -> u32 {
    match qualifier {
        Qualifier::Constant => 0,
        Qualifier::Input => 1,
        Qualifier::Simple => 2,
        Qualifier::Series => 3,
    }
}

pub struct ParamSig {
    pub name: String,
    /// None when the parameter has no type keyword, which takes anything.
    pub ty: Option<Ty>,
    pub qualifier: Option<Qualifier>,
    pub optional: bool,
}

pub struct Callable {
    pub name: String,
    pub kind: FunctionKind,
    pub params: Vec<ParamSig>,
}

/// One argument of a call as the checker sees it. For `x.f(a)` the receiver `x` comes first.
pub struct Given {
    pub label: Option<String>,
    pub ty: Ty,
    pub qualifier: Option<Qualifier>,
}

/// Why a callable cannot take a call.
pub enum NoFit {
    /// The wrong number of arguments, or one needed is missing.
    Arity,
    /// A named argument no parameter has.
    Label(String),
    Type {
        index: usize,
        expected: Ty,
        given: Ty,
    },
    Qualifier {
        index: usize,
        expected: Qualifier,
    },
}

pub enum Resolution {
    Selected(usize),
    /// Several fit equally well on what is known; which of them runs depends on the values.
    Dynamic(Vec<usize>),
    /// Several fit equally well and every argument is known.
    Ambiguous(Vec<usize>),
    /// The name is declared but no declaration takes this call.
    NoFit(Vec<(usize, NoFit)>),
}

#[derive(Default)]
pub struct Callables {
    items: Vec<Callable>,
    by_name: HashMap<String, Vec<usize>>,
    by_position: HashMap<usize, usize>,
}

impl Callables {
    /// The top-level functions and methods of `statements`, in order. `enums` are the script's enum
    /// names, which a parameter annotation spells like a user type.
    pub fn collect(statements: &[Statement], enums: &HashSet<String>) -> Self {
        let mut table = Self::default();
        for statement in statements {
            let Statement::Function {
                name,
                kind,
                parameters,
                range,
                ..
            } = statement
            else {
                continue;
            };
            let id = table.items.len();
            table.items.push(Callable {
                name: name.clone(),
                kind: *kind,
                params: parameters
                    .iter()
                    .map(|parameter| ParamSig {
                        name: parameter.name.clone(),
                        ty: parameter
                            .type_ref
                            .as_ref()
                            .map(|reference| Ty::from_ref(reference, enums)),
                        qualifier: parameter.qualifier,
                        optional: parameter.default_value.is_some(),
                    })
                    .collect(),
            });
            table.by_name.entry(name.clone()).or_default().push(id);
            table.by_position.insert(range.start.offset, id);
        }
        table
    }

    pub fn get(&self, id: usize) -> &Callable {
        &self.items[id]
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The callable declared at this source offset.
    pub fn at(&self, offset: usize) -> Option<usize> {
        self.by_position.get(&offset).copied()
    }

    pub fn declared(&self, name: &str) -> &[usize] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    /// Selects among the declarations of `name` for a call with these arguments. `method_syntax`
    /// (`x.name(…)`) only considers methods.
    pub fn resolve(&self, name: &str, given: &[Given], method_syntax: bool) -> Resolution {
        self.resolve_among(self.declared(name), given, method_syntax)
    }

    /// The declarations of `name` a call at source offset `at` can mean, where `name` is also a
    /// builtin function's: those written above the call, not counting `current`, whose body the
    /// call is in. Until a declaration ends, the name is still the builtin's.
    pub fn above(&self, name: &str, at: usize, current: Option<usize>) -> Vec<usize> {
        let mut ids: Vec<usize> = self
            .by_position
            .iter()
            .filter(|&(&start, &id)| {
                start < at && Some(id) != current && self.items[id].name == name
            })
            .map(|(_, &id)| id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// `resolve` over these callables only.
    pub fn resolve_among(&self, ids: &[usize], given: &[Given], method_syntax: bool) -> Resolution {
        let mut fitting: Vec<(usize, u32, bool)> = Vec::new();
        let mut refused = Vec::new();
        for &id in ids {
            let callable = &self.items[id];
            if method_syntax && callable.kind != FunctionKind::Method {
                continue;
            }
            match callable.fit(given) {
                Ok((rank, loose)) => fitting.push((id, rank, loose)),
                Err(reason) => refused.push((id, reason)),
            }
        }
        let Some(best) = fitting.iter().map(|(_, rank, _)| *rank).min() else {
            return Resolution::NoFit(refused);
        };
        let tied: Vec<&(usize, u32, bool)> = fitting
            .iter()
            .filter(|(_, rank, _)| *rank == best)
            .collect();
        let ids = || tied.iter().map(|(id, ..)| *id).collect::<Vec<usize>>();
        match tied.as_slice() {
            [(id, ..)] => Resolution::Selected(*id),
            _ if tied.iter().any(|(.., loose)| *loose)
                || self.turns_on_a_qualifier(&ids(), given) =>
            {
                Resolution::Dynamic(ids())
            }
            _ => Resolution::Ambiguous(ids()),
        }
    }
}

impl Callables {
    /// Whether these ask for different qualifiers where that of the argument is not known, so that
    /// they are only as good as one another for that.
    fn turns_on_a_qualifier(&self, ids: &[usize], given: &[Given]) -> bool {
        let wanted: Vec<Vec<Option<Qualifier>>> = ids
            .iter()
            .map(|&id| {
                let callable = &self.items[id];
                callable
                    .slots(given)
                    .zip(given)
                    .filter(|(_, argument)| argument.qualifier.is_none())
                    .map(|(slot, _)| {
                        let parameter = callable.params.get(slot?)?;
                        Some(parameter.qualifier.unwrap_or(Qualifier::Series))
                    })
                    .collect()
            })
            .collect();
        wanted.windows(2).any(|pair| pair[0] != pair[1])
    }
}

impl Callable {
    /// Whether the fit of these arguments rests on nothing unknown: no argument for a typed
    /// parameter is of a type the checker could not tell.
    pub fn proves(&self, given: &[Given]) -> bool {
        given.iter().zip(self.slots(given)).all(|(argument, slot)| {
            slot.and_then(|slot| self.params.get(slot))
                .and_then(|parameter| parameter.ty.as_ref())
                .is_none_or(|expected| {
                    matches!(
                        expected.accepts(&argument.ty),
                        Some(Fit::Exact | Fit::Widened)
                    )
                })
        })
    }

    /// The parameter each argument is for, by its label or its place. None for a label that no
    /// parameter has; a place past the last parameter is not checked here.
    pub fn slots<'a>(&'a self, given: &'a [Given]) -> impl Iterator<Item = Option<usize>> + 'a {
        let mut position = 0;
        given.iter().map(move |argument| match &argument.label {
            Some(label) => self.params.iter().position(|p| &p.name == label),
            None => {
                position += 1;
                Some(position - 1)
            }
        })
    }

    /// How well the arguments fit: a rank to compare overloads by (lower is better) and whether any
    /// part of the fit rests on something unknown.
    fn fit(&self, given: &[Given]) -> Result<(u32, bool), NoFit> {
        // Where each argument lands is certain; what type it has may not be, so the shape is
        // judged first and a call that has no room is never put down to a type.
        let mut supplied = vec![false; self.params.len()];
        let mut slots = Vec::with_capacity(given.len());
        let mut position = 0;
        for argument in given {
            let slot = match &argument.label {
                Some(label) => self
                    .params
                    .iter()
                    .position(|parameter| &parameter.name == label)
                    .ok_or_else(|| NoFit::Label(label.clone()))?,
                None => {
                    position += 1;
                    position - 1
                }
            };
            if supplied.get(slot) != Some(&false) {
                return Err(NoFit::Arity);
            }
            supplied[slot] = true;
            slots.push(slot);
        }
        let complete = self
            .params
            .iter()
            .zip(&supplied)
            .all(|(parameter, given)| *given || parameter.optional);
        if !complete {
            return Err(NoFit::Arity);
        }
        let mut rank = 0;
        let mut loose = false;
        for (index, (argument, slot)) in given.iter().zip(slots).enumerate() {
            let parameter = &self.params[slot];
            if let Some(expected) = &parameter.ty {
                match expected.accepts(&argument.ty) {
                    Some(Fit::Exact) => {}
                    Some(Fit::Widened) => rank += TYPE_STEP,
                    Some(Fit::Loose) => {
                        rank += 2 * TYPE_STEP;
                        loose = true;
                    }
                    None => {
                        return Err(NoFit::Type {
                            index,
                            expected: expected.clone(),
                            given: argument.ty.clone(),
                        });
                    }
                }
                // A reference type is always series, whatever it is declared as.
                if matches!(expected, Ty::Scalar(_)) {
                    let declared = parameter.qualifier.unwrap_or(Qualifier::Series);
                    if !qualifier_fits(Some(declared), argument.qualifier) {
                        return Err(NoFit::Qualifier {
                            index,
                            expected: declared,
                        });
                    }
                    // Of two overloads that take the argument, the one asking for less wins.
                    if let Some(given) = argument.qualifier {
                        rank += level(declared) - level(given);
                    }
                }
            } else {
                rank += 2 * TYPE_STEP;
                loose = true;
            }
        }
        Ok((rank, loose))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::token::ValueType;

    fn callable(kind: FunctionKind, params: &[(&str, Option<Ty>, bool)]) -> Callable {
        Callable {
            name: "f".into(),
            kind,
            params: params
                .iter()
                .map(|(name, ty, optional)| ParamSig {
                    name: (*name).into(),
                    ty: ty.clone(),
                    qualifier: None,
                    optional: *optional,
                })
                .collect(),
        }
    }

    fn given(ty: Ty) -> Given {
        Given {
            label: None,
            ty,
            qualifier: Some(Qualifier::Series),
        }
    }

    fn table(items: Vec<Callable>) -> Callables {
        let mut table = Callables::default();
        for item in items {
            let id = table.items.len();
            table.by_name.entry(item.name.clone()).or_default().push(id);
            table.items.push(item);
        }
        table
    }

    fn scalar(kind: ValueType) -> Ty {
        Ty::Scalar(kind)
    }

    #[test]
    fn the_exact_overload_beats_a_widened_one() {
        let overloads = table(vec![
            callable(
                FunctionKind::Method,
                &[("v", Some(scalar(ValueType::Float)), false)],
            ),
            callable(
                FunctionKind::Method,
                &[("v", Some(scalar(ValueType::Int)), false)],
            ),
        ]);
        let Resolution::Selected(chosen) =
            overloads.resolve("f", &[given(scalar(ValueType::Int))], true)
        else {
            panic!("not selected");
        };
        assert_eq!(chosen, 1);
    }

    #[test]
    fn an_unknown_argument_between_equal_overloads_is_left_to_the_run() {
        let overloads = table(vec![
            callable(
                FunctionKind::Method,
                &[("v", Some(scalar(ValueType::Float)), false)],
            ),
            callable(
                FunctionKind::Method,
                &[("v", Some(scalar(ValueType::String)), false)],
            ),
        ]);
        assert!(matches!(
            overloads.resolve("f", &[given(Ty::Any)], true),
            Resolution::Dynamic(_)
        ));
    }

    #[test]
    fn optional_parameters_may_be_left_out_and_required_ones_may_not() {
        let overloads = table(vec![callable(
            FunctionKind::Method,
            &[
                ("v", Some(scalar(ValueType::Float)), false),
                ("n", Some(scalar(ValueType::Int)), true),
            ],
        )]);
        assert!(matches!(
            overloads.resolve("f", &[given(scalar(ValueType::Float))], true),
            Resolution::Selected(0)
        ));
        assert!(matches!(
            overloads.resolve("f", &[], true),
            Resolution::NoFit(_)
        ));
    }

    #[test]
    fn a_label_no_parameter_has_is_refused() {
        let overloads = table(vec![callable(
            FunctionKind::Method,
            &[("v", Some(scalar(ValueType::Float)), false)],
        )]);
        let mut argument = given(scalar(ValueType::Float));
        argument.label = Some("nope".into());
        let Resolution::NoFit(reasons) = overloads.resolve("f", &[argument], true) else {
            panic!("fitted");
        };
        assert!(matches!(reasons[0].1, NoFit::Label(_)));
    }

    #[test]
    fn method_syntax_ignores_plain_functions() {
        let overloads = table(vec![callable(
            FunctionKind::Function,
            &[("v", Some(scalar(ValueType::Float)), false)],
        )]);
        assert!(matches!(
            overloads.resolve("f", &[given(scalar(ValueType::Float))], true),
            Resolution::NoFit(_)
        ));
    }
}
