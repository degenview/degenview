//! Keeping something inside a span that may be too small for it. A window, a card or a plot can be
//! any size, and `f32::clamp` panics once its bounds cross.

/// `value` kept between `low` and `high`; their middle where there is no room between them.
pub fn keep_within(value: f32, low: f32, high: f32) -> f32 {
    if low <= high {
        value.clamp(low, high)
    } else {
        (low + high) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_too_small_gives_its_middle_instead_of_panicking() {
        assert_eq!(keep_within(5.0, 0.0, 10.0), 5.0);
        assert_eq!(keep_within(-1.0, 0.0, 10.0), 0.0);
        assert_eq!(keep_within(11.0, 0.0, 10.0), 10.0);
        assert_eq!(keep_within(5.0, 32.0, -12.0), 10.0);
        assert!(keep_within(5.0, f32::NAN, 1.0).is_nan());
    }
}
