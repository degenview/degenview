//! The longest string a script may make (`runtime::string_limit`): every way to make one runs at
//! the limit and stops one character past it. The number is TradingView's documentation's.

use std::collections::HashMap;

use crate::fixtures::{MINUTE_MS, bars, compile, limits, symbol};
use crate::runtime::session::{RunError, Session};
use crate::runtime::value::RuntimeValue;

/// The length of the string `body` leaves in `s`, or the code of the error that stopped it.
fn run(body: &str) -> Result<usize, String> {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\n");
    let mut session = Session::new(
        compile(&source),
        HashMap::new(),
        limits(),
        Some(0.01),
        symbol(),
        None,
        None,
    );
    match session.evaluate(&bars(1, MINUTE_MS)) {
        Ok(_) => {}
        Err(RunError::Script(diagnostic)) => return Err(diagnostic.code),
        Err(other) => panic!("{body}: {other:?}"),
    }
    match session.working.variables.get("s") {
        Some(RuntimeValue::String(text)) => Ok(text.chars().count()),
        other => panic!("{body}: s is {other:?}"),
    }
}

/// Each script uses `LONG`, a string of some length, and makes one longer by the characters given.
#[test]
fn every_way_to_make_a_string_stops_at_the_limit() {
    let mut wrong = Vec::new();
    for (body, added) in [
        ("s = LONG + \"b\"", 1),
        ("s = LONG\ns += \"b\"", 1),
        (
            "type T\n    string note\nt = T.new(LONG)\nt.note += \"b\"\ns = t.note",
            1,
        ),
        ("s = array.join(array.from(LONG, \"b\"), \", \")", 3),
        ("s = array.join(array.from(\"b\", \"c\"), LONG)", 2),
        ("s = str.format(\"{0} {1}\", LONG, 1)", 2),
        ("s = str.format(\"{0}\", array.from(LONG, \"b\"))", 5),
        ("s = str.repeat(LONG, 1, \"b\")", 0),
        ("s = str.replace(\"bc\", \"b\", LONG)", 1),
        ("s = str.replace_all(\"bc\", \"b\", LONG)", 1),
        // `ß` becomes `SS`.
        ("s = str.upper(LONG + \"ß\")", 2),
        ("s = str.tostring(array.from(LONG, \"b\"))", 5),
        ("s = str.tostring(matrix.new<string>(1, 1, LONG))", 2),
        (
            "s = str.tostring(-5, str.replace_all(LONG, \"-\", \"0\"))",
            1,
        ),
        // `MMMM` becomes `January`.
        ("s = str.format_time(0, \"MMMM\" + LONG)", 7),
        ("s = ticker.new(LONG, \"b\")", 2),
    ] {
        let script =
            |length: usize| body.replace("LONG", &format!("str.repeat(\"-\", {})", length - added));
        let (at, past) = (run(&script(40_960)), run(&script(40_961)));
        if at != Ok(40_960) || past != Err("PINE4043".to_owned()) {
            wrong.push(format!("{body}: {at:?}, then {past:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Constant strings are also joined while the script is compiled, where the limit holds as well:
/// the script compiles, and stops when it runs.
#[test]
fn constants_that_double_stop_when_the_script_runs() {
    let doubled: String = (1..=12)
        .map(|n| format!("s{n} = s{} + s{}\n", n - 1, n - 1))
        .collect();
    let body = format!("s0 = \"0123456789abcdef\"\n{doubled}s = s12");
    assert_eq!(run(&body), Err("PINE4043".to_owned()));
}
