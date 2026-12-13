//! A value as the table and the CSV write it.

/// A number for a cell: grouped digits would only narrow the column, so it is the figure with the
/// decimals it needs (up to six for a small one, two for a large one), none trailing.
pub fn figure(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    let decimals = match value.abs() {
        v if v >= 1000.0 => 2,
        v if v >= 1.0 => 4,
        v if v == 0.0 => 0,
        _ => 6,
    };
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// A marker's cell: the mark when it fired on the last bar.
pub fn marker(value: f64) -> &'static str {
    if value != 0.0 { "✓" } else { "—" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_keep_the_decimals_they_need() {
        assert_eq!(figure(0.0), "0");
        assert_eq!(figure(12345.678), "12345.68");
        assert_eq!(figure(52.5), "52.5");
        assert_eq!(figure(30.0), "30");
        assert_eq!(figure(0.000123456789), "0.000123");
        assert_eq!(figure(-1.50), "-1.5");
        assert_eq!(figure(f64::NAN), "");
    }

    #[test]
    fn a_marker_is_a_mark_or_a_dash() {
        assert_eq!(marker(1.0), "✓");
        assert_eq!(marker(0.0), "—");
    }
}
