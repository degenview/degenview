//! What the versions do differently. Every field is read somewhere; a new difference gets a field
//! here rather than a comparison of versions at the place that needs it.
//!
//! Marked **TV** where the behaviour was measured on TradingView (2026-12-10, probes listed in
//! `docs/pine-versions.md`), **docs** where only TradingView's manual says it.

/// What a `strategy()` does when it has placed more orders than it keeps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderLimit {
    /// The script stops with a runtime error.
    Stop,
    /// The oldest trades are dropped.
    Trim,
}

/// Which level of a `strategy.exit()` counts when it is given both as a price (`limit`, `stop`) and
/// as a distance from the entry (`profit`, `loss`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitLevels {
    /// The price; the distance is ignored.
    PriceWins,
    /// The one the market would reach first.
    FirstReached,
}

#[derive(Debug)]
pub struct Rules {
    /// `bool` is true, false or `na` (**TV**). Without it a bool with nothing to give is `false`.
    pub na_bools: bool,
    /// A comparison with `na` is `na` rather than `false` (**TV**).
    pub na_comparisons: bool,
    /// A number where a bool is wanted is cast: `na` stays `na`, 0 is false (**TV**).
    pub numeric_bools: bool,
    /// `and` and `or` always evaluate both operands (**TV**).
    pub eager_logic: bool,
    /// Two `const int` operands divide to an int, cut toward zero (**TV**).
    pub const_int_division: bool,
    /// A `for` loop reads its end once, before the first pass (**TV**).
    pub fixed_for_end: bool,
    /// `array.get`, `set`, `insert` and `remove` count a negative index from the end (**TV**).
    pub negative_indices: bool,
    /// `timeframe.period` writes the multiplier of one: `"1D"`, not `"D"` (**TV**).
    pub period_multiplier: bool,
    /// `request.*()` takes series arguments and runs in local scopes unless the declaration says
    /// `dynamic_requests = false` (**TV**).
    pub dynamic_requests: bool,
    /// A value reassigned by a statement of the script's own level keeps its qualifier, so a
    /// `simple` parameter takes it and uses the value it first had (**TV**).
    pub sticky_qualifiers: bool,
    /// `margin_long` and `margin_short` when the declaration names none, in percent (**docs**).
    pub default_margin: f64,
    /// (**docs**)
    pub order_limit: OrderLimit,
    /// (**docs**)
    pub exit_levels: ExitLevels,
    /// `object.field[n]` reads the values the field had; v6 does not compile it (**TV**).
    pub field_history: bool,
    /// The text of a `label.new()` that names no colour, as RGBA (**docs**).
    pub label_text: u32,
    /// The built-in colours whose value is not that of [`builtins::color`](crate::pine::builtins),
    /// which has the latest version's (**TV**).
    pub colors: &'static [(&'static str, u32)],
}

pub const V5: Rules = Rules {
    na_bools: true,
    na_comparisons: true,
    numeric_bools: true,
    eager_logic: true,
    const_int_division: true,
    fixed_for_end: true,
    negative_indices: false,
    period_multiplier: false,
    dynamic_requests: false,
    sticky_qualifiers: true,
    default_margin: 0.0,
    order_limit: OrderLimit::Stop,
    exit_levels: ExitLevels::PriceWins,
    field_history: true,
    label_text: 0x363a_45ff,
    colors: &[
        ("color.red", 0xff52_52ff),
        ("color.teal", 0x0089_7bff),
        ("color.yellow", 0xffeb_3bff),
    ],
};

pub const V6: Rules = Rules {
    na_bools: false,
    na_comparisons: false,
    numeric_bools: false,
    eager_logic: false,
    const_int_division: false,
    fixed_for_end: false,
    negative_indices: true,
    period_multiplier: true,
    dynamic_requests: true,
    sticky_qualifiers: false,
    default_margin: 100.0,
    order_limit: OrderLimit::Trim,
    exit_levels: ExitLevels::FirstReached,
    field_history: false,
    label_text: 0xffff_ffff,
    colors: &[],
};
