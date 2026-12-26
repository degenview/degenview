//! The forms of an overloaded built-in (`label.new()` takes `x, y` or a `chart.point`), for
//! signature help. They come from the same lists the argument check is held against,
//! `tradingview_parameters.txt`, where the form written first is the one shown first.

use super::signatures;

const LISTS: &str = include_str!("tradingview_parameters.txt");

/// One way to call a built-in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Form {
    pub parameters: Vec<String>,
    /// Empty for a function that returns nothing or has no description of its result.
    pub returns: &'static str,
}

/// Every form of `name` worth showing, or None for a function without a list.
pub fn forms(name: &str) -> Option<Vec<Form>> {
    let returns = signatures::returns(name);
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
    let form = |parameters: Vec<String>| {
        let bands = name == "ta.vwap" && parameters.iter().any(|p| p == "stdev_mult");
        Form {
            returns: if bands {
                "[series float, series float, series float]"
            } else {
                returns
            },
            parameters,
        }
    };
    Some(forms.into_iter().map(form).collect())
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

    fn first_names(name: &str) -> Vec<String> {
        let forms = forms(name).unwrap();
        forms.iter().map(|f| f.parameters[0].clone()).collect()
    }

    #[test]
    fn an_overloaded_function_has_each_of_its_forms() {
        assert_eq!(first_names("label.new"), ["x", "point"]);
        assert_eq!(first_names("line.new"), ["x1", "first_point"]);
        assert_eq!(first_names("box.new"), ["left", "top_left"]);
        assert_eq!(first_names("timestamp"), ["year", "timezone", "dateString"]);
        assert_eq!(first_names("log.info"), ["message", "formatString"]);
        assert_eq!(forms("fill").unwrap().len(), 3);
    }

    #[test]
    fn a_form_that_only_stops_early_is_not_one_of_its_own() {
        for name in ["math.round", "array.sort", "str.tostring", "ta.sma"] {
            assert_eq!(forms(name).unwrap().len(), 1, "{name}");
        }
    }
}
