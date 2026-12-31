//! Static checks that run after parsing and before a script executes: the type checker, name and structure rules, and what each declaration may be called.

pub mod argument_rules;
pub mod builtin_overloads;
pub mod builtin_types;
pub mod callables;
pub mod constant_division;
mod constant_types;
pub mod declaration_rules;
pub mod execution_model;
mod handed_parameters;
pub mod identifier_rules;
pub mod ignored_features;
pub mod name_check;
pub mod request_rules;
mod series;
pub mod structure_validator;
pub mod type_checker;
pub mod types;
