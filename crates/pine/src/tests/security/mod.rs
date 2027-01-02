//! End-to-end tests of `request.security`: conditional calls, `lookahead_on`, what a request hands
//! the script and the candles it is served from.

pub(crate) mod conditional;
pub(crate) mod evening;
pub(crate) mod functions;
pub(crate) mod handout;
pub(crate) mod lookahead;
pub(crate) mod loops;
pub(crate) mod rollback;
pub(crate) mod side_effects;
pub(crate) mod span;
