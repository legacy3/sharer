//! Conversions between counts, pixels, and coordinates.
//!
//! The interface converts numbers only for drawing.
//! Sizes and counts stay far below the range in which `f32` loses whole numbers.

use num_traits::AsPrimitive;

/// A count as a length or a share.
pub(crate) fn float(value: impl AsPrimitive<f32>) -> f32 {
    value.as_()
}

/// The nearest whole number.
pub(crate) fn whole(value: f32) -> i32 {
    value.round().as_()
}

/// A share between zero and one as a percentage without decimals.
pub(crate) fn percent(share: f32) -> i32 {
    whole(share.clamp(0., 1.) * 100.)
}

/// The same in words, for example "40%".
pub(crate) fn percentage(share: f32) -> String {
    format!("{}%", percent(share))
}

/// A count with a comma after every third digit, for example "250,040".
pub(crate) fn grouped(value: impl AsPrimitive<u64>) -> String {
    let digits = value.as_().to_string();

    digits
        .char_indices()
        .fold(String::new(), |mut grouped, (index, digit)| {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push(',');
            }

            grouped.push(digit);
            grouped
        })
}

/// Seconds as they are read from a clock, for example "0:14".
pub(crate) fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_reads_like_a_clock() {
        assert_eq!(clock(14), "0:14");
        assert_eq!(clock(75), "1:15");
        assert_eq!(clock(3600), "60:00");
    }

    #[test]
    fn large_counts_can_be_read_at_a_glance() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(250_040), "250,040");
        assert_eq!(grouped(12_345_678), "12,345,678");
    }

    #[test]
    fn percentages_never_leave_their_range() {
        assert_eq!(percent(-0.2), 0);
        assert_eq!(percent(0.374), 37);
        assert_eq!(percent(1.4), 100);
        assert_eq!(percentage(0.62), "62%");
    }
}
