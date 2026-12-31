//! The forms of an overloaded built-in (`label.new()` takes `x, y` or a `chart.point`), for
//! signature help. They come from the same lists the argument check is held against,
//! `tradingview_parameters.txt`, where the form written first is the one shown first.

use super::signatures;

const LISTS: &str = include_str!("tradingview_parameters.txt");

/// What an argument plainly is, for telling forms apart while typing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueKind {
    Number,
    Text,
    List,
    /// A `chart.point`.
    Point,
    /// What `plot()` returns.
    Plot,
    /// What `hline()` returns.
    Hline,
}

/// Whether `parameter` can be given a value of that kind. Only the parameters at which forms differ are
/// told apart; any other takes everything.
pub fn takes(parameter: &str, kind: ValueKind) -> bool {
    match parameter {
        "color" | "dateString" | "session" | "timezone" => kind != ValueKind::Number,
        "bars_back"
        | "timeframe_bars_back"
        | "minval"
        | "year"
        | "month"
        | "day"
        | "hour"
        | "minute"
        | "second"
        | "top_value"
        | "bottom_value"
        | "x"
        | "y"
        | "x1"
        | "y1"
        | "x2"
        | "y2"
        | "left"
        | "top"
        | "right"
        | "bottom" => kind == ValueKind::Number,
        "point" | "first_point" | "second_point" | "top_left" | "bottom_right" => {
            kind == ValueKind::Point
        }
        "plot1" | "plot2" => kind == ValueKind::Plot,
        "hline1" | "hline2" => kind == ValueKind::Hline,
        _ => true,
    }
}

/// One way to call a built-in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Form {
    pub parameters: Vec<String>,
    /// Empty for a function that returns nothing or has no description of its result.
    pub returns: &'static str,
}

/// Every form of `name` worth showing, or None for a function without a list.
pub fn forms(name: &str) -> Option<Vec<Form>> {
    let mut forms: Vec<Vec<String>> = Vec::new();
    for form in listed(name) {
        let shorter = |a: &[String], b: &[String]| {
            // The same names, or the first of them: the longer list says it all.
            a.len() <= b.len() && a.iter().all(|p| b[..a.len()].contains(p))
        };
        // `ta.vwap()` returns bands only with `stdev_mult`, so both of its forms stay.
        if name == "ta.vwap" {
            forms.push(form);
        } else if !forms.iter().any(|kept| shorter(&form, kept)) {
            forms.retain(|kept| !shorter(kept, &form));
            forms.push(form);
        }
    }
    if forms.len() < 2 {
        let (parameters, returns) = signatures::signature_of(name)?;
        return Some(vec![Form {
            parameters,
            returns,
        }]);
    }
    let form = |parameters: Vec<String>| Form {
        returns: returns_of(name, &parameters),
        parameters,
    };
    Some(forms.into_iter().map(form).collect())
}

/// What one form of an overloaded built-in returns, where the forms differ.
fn returns_of(name: &str, parameters: &[String]) -> &'static str {
    let has = |wanted: &str| parameters.iter().any(|p| p == wanted);
    match name {
        "ta.vwap" if has("stdev_mult") => "[series float, series float, series float]",
        "timestamp" if has("dateString") => "const int",
        _ => signatures::returns(name),
    }
}

/// The forms as the lists write them, a variadic tail shown as `args…`.
fn listed(name: &str) -> impl Iterator<Item = Vec<String>> {
    let line = LISTS.lines().find_map(|line| {
        let (listed, forms) = line.split_once(':')?;
        (listed.split('<').next() == Some(name)).then_some(forms)
    });
    line.into_iter()
        .flat_map(|forms| forms.split('|'))
        .map(|form| {
            form.split(',')
                .filter(|p| !matches!(*p, "..." | "arg1"))
                .map(|p| if p == "arg0" { "args…" } else { p }.to_owned())
                .collect()
        })
}

#[cfg(test)]
mod tests {
    use super::forms;
    use crate::outputs::visuals::FillForm;

    fn first_names(name: &str) -> Vec<String> {
        let forms = forms(name).unwrap();
        forms.iter().map(|f| f.parameters[0].clone()).collect()
    }

    #[test]
    fn an_overloaded_function_has_each_of_its_forms() {
        assert_eq!(first_names("label.new"), ["x", "point"]);
        assert_eq!(first_names("line.new"), ["x1", "first_point"]);
        assert_eq!(first_names("box.new"), ["left", "top_left"]);
        assert_eq!(first_names("timestamp"), ["year", "dateString", "timezone"]);
        assert_eq!(first_names("log.info"), ["message", "formatString"]);
        let returns: Vec<_> = forms("timestamp")
            .unwrap()
            .iter()
            .map(|f| f.returns)
            .collect();
        assert_eq!(returns, ["series int", "const int", "series int"]);
    }

    #[test]
    fn fill_has_every_form_the_engine_takes() {
        let listed: Vec<Vec<String>> = forms("fill")
            .unwrap()
            .into_iter()
            .map(|f| f.parameters)
            .collect();
        for gradient in [false, true] {
            for hlines in [false, true] {
                let form = FillForm::new(gradient, hlines).parameters();
                assert!(listed.iter().any(|l| *l == form), "{form:?}");
            }
        }
    }

    #[test]
    fn a_form_that_only_stops_early_is_not_one_of_its_own() {
        for name in ["math.round", "array.sort", "str.tostring", "ta.sma"] {
            assert_eq!(forms(name).unwrap().len(), 1, "{name}");
        }
    }
}
