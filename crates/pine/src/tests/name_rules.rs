//! What TradingView's compiler says about the use of names, types and arguments (measured
//! 2026-12-24 through its `translate_light` endpoint), one script a line.

use crate::compiler::{NoLibraries, compile};
use crate::syntax::token::{DiagnosticSeverity, Limits};

fn diagnostics(body: &str) -> Vec<String> {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)\n");
    compile(&source, Limits::default(), &NoLibraries)
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| format!("{}:{}", d.code, d.message))
        .collect()
}

#[test]
fn what_tradingview_refuses_is_refused() {
    let accepted: Vec<&str> = REFUSED
        .iter()
        .copied()
        .filter(|body| diagnostics(body).is_empty())
        .collect();
    assert!(accepted.is_empty(), "{accepted:#?}");
}

#[test]
fn what_tradingview_compiles_compiles() {
    let refused: Vec<_> = ACCEPTED
        .iter()
        .map(|body| (body, diagnostics(body)))
        .filter(|(_, found)| !found.is_empty())
        .collect();
    assert!(refused.is_empty(), "{refused:#?}");
}

const REFUSED: &[&str] = &[
    "x = na(size)",
    "x = color",
    "if close > open\n    scale = 1.0\n    label.new(bar_index, scale)\ny = na(scale)",
    "grow(float src) =>\n    total = nz(total[1]) + src\n    total\nplot(grow(1.0))",
    "total = nz(total[1]) + 1",
    "if close > open\n    t = nz(t[1]) + 1\n    label.new(bar_index, t)",
    "outer() => inner()\ninner() => close > open\nplot(outer() ? 1 : 0)",
    "T x = na\ntype T\n    int a = 1\n",
    "a = array.from(1)\nfor e in a\n    x = e\nplot(e)",
    "a = array.new_float(1)\nx = a == a",
    "a = array.new_float(1)\nx = not a",
    "enum K\n    a\n    b\nk = K.a\nif k\n    label.new(bar_index, high)\n",
    "enum K\n    a\n    b\nk = K.a\nx = k + 1",
    "enum K\n    a\n    b\nk = K.a\nx = k < K.b",
    "enum K\n    a\n    b\nk = K.a\nx = not k",
    "enum K\n    a\n    b\nx = K",
    "enum K\n    a\n    b\nx = K()",
    "enum K\n    a\n    b\nx = not K",
    "f() =>\n    v = 1\n    v\nplot(f() + v)",
    "f() => g\ng = 1\nplot(f())",
    "f(a) => a\nplot(f())",
    "f(a) => a\nplot(f(z = 1))",
    "f(a, b) => a\nplot(f(1))",
    "f(a, b=1) => a\nplot(f(1, a = 2))",
    "f(int a, int b) => a\nf(string s, int b) => b\nplot(f(1))",
    "f(p) => p\ng() => p\nplot(f(1) + g())",
    "f(p) => p\nplot(f(1) + p)",
    "for i = 0 to 3\n    x = i\nplot(i)",
    "g() => f()\nf() => 1\nplot(g())",
    "if close > open\n    l = line.new(0,0,1,1)\nx = l.get_x1()",
    "if close > open\n    v = 1\n    label.new(bar_index, v)\nelse\n    label.new(bar_index, v)",
    "if close > open\n    v = 1\nplot(v)",
    "if close > open\n    v = 1\nv := 2",
    "if close > open\n    v = 1\nx = v(1)",
    "l = line.new(0,0,1,1)\nx = l + 1",
    "m = map.new<int,int>()\nx = m + 1",
    "method m(float x, int y) => x\nplot(close.m())",
    "plot(f())\nf() => 1",
    "switch\n    close > open =>\n        v = 1\n        v\n    =>\n        v",
    "type T\n    int a = 1\nif close > open\n    t = T.new()\nplot(t.a)",
    "type T\n    int a = 1\nplot(T)",
    "type T\n    int a = 1\nt = T.new()\nif t\n    label.new(bar_index, high)\n",
    "type T\n    int a = 1\nt = T.new()\nx = -t",
    "type T\n    int a = 1\nt = T.new()\nx = not t",
    "type T\n    int a = 1\nt = T.new()\nx = t != na",
    "type T\n    int a = 1\nt = T.new()\nx = t + 1",
    "type T\n    int a = 1\nt = T.new()\nx = t < t",
    "type T\n    int a = 1\nt = T.new()\nx = t == t",
    "type T\n    int a = 1\nt = T.new()\nx = t ? 1 : 2",
    "type T\n    int a = 1\nt = T.new()\nx = t and true",
    "type T\n    int a = 1\nx = T + 1",
    "type T\n    int a = 1\nx = T and close > 1",
    "type T\n    int a = 1\nx = T()",
    "type T\n    int a = 1\nx = T.new(1, 2)",
    "type T\n    int a = 1\nx = T.new(z = 2)",
    "type box\n    int a = 1\nx = box.new(left = 2)",
    "b = box.new(a = 2)\ntype box\n    int a = 1",
    "type T\n    int a = 1\nx = T.copy(5)",
    "type T\n    int a = 1\nt = T.new()\nx = T.copy(t, t)",
    "type T\n    int a = 1\ntype U\n    int a = 1\nx = T.copy(U.new())",
    "type T\n    int a = 1\nx = na(T)",
    "type T\n    int a = 1\nx = not T",
    "while bar_index < 0\n    v = 1\nplot(v)",
    "x = K.a\nenum K\n    a\n    b\n",
    "x = T.new()\ntype T\n    int a = 1\nplot(x.a)",
    "x = [1] + 1",
    "x = array.new_float(1) + 1",
    "x = close.m()\nmethod m(float v) => v\nplot(x)",
    "x = not [true]",
    "x = x + 1\nplot(x)",
    "y = if close > open\n    v = 1\n    v\nplot(v)",
    "y = x\nx = 1\nplot(y)",
];

const ACCEPTED: &[&str] = &[
    // A type or enum takes a builtin's name over only below its declaration.
    "label.new(bar_index, close)\ntype label\n    float x = 0",
    "y = open > close\ntype open\n    float x = 0",
    "x = bar_index + 1\nenum bar_index\n    a",
    "enum log\n    a\ny = log.a",
    // A variable wins a type's name bare; `T.new` still constructs.
    "type T\n    float x = 0\nT = 1.0\ny = T.new()\nplot(y.x + T)",
    "type T\n    float x = 0\nt = T.new()\nT = 1.0\ny = T.copy(t)\nplot(y.x)",
    "type hour\n    float x = 0\nenum K\n    a\nhour = K.a\ny = hour.new()\nplot(hour == K.a ? y.x : 1)",
    "type T\n    int a = 1\nx = T",
    "type T\n    int a = 1\nf() =>\n    T\nx = f()",
    "type T\n    int a = 1\nx = T.new()\nplot(x.a)",
    "type T\n    int a = 1\nx = array.new<T>()\nplot(x.size())",
    "type T\n    int a = 1\nT x = na",
    "type T\n    int a = 1\nx = T.new()",
    "[a, b] = request.security(syminfo.tickerid, \"D\", [open, close])\nplot(a+b)",
    "[a, b] = if close > open\n    [1, 2]\nelse\n    [3, 4]\nplot(a+b)",
    "[a, b] = switch\n    close > open => [1, 2]\n    => [3, 4]\nplot(a+b)",
    "f() => [1, 2]\n[a, b] = f()\nplot(a+b)",
    "enum K\n    a\n    b\nk = K.a\nx = k == K.a",
    "enum K\n    a\n    b\nk = K.a\nx = k != K.b",
    "l = line.new(0,0,1,1)\nx = l == l",
    "f(a, b = 1) => a\nplot(f(1))",
    "f(a, b) => a\nplot(f(b = 1, a = 2))",
    "if close > open\n    v = 1\n    label.new(bar_index, v)",
    "v = 1\nif close > open\n    v = 2\n    label.new(bar_index, v)\nplot(v)",
    "g = 1\nf() => g\nplot(f())",
    "x = 1\nif close > open\n    x = x + 1\n    label.new(bar_index, x)\nplot(x)",
    "type box\n    float x = 0\nb = box.new(x = 1.0)\nplot(b.x)",
];
