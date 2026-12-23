use hamownia_core::Meters;

/// Reads the arm length typed by the operator, in meters. Accepts a comma or
/// a point, but no unit, sign or exponent.
pub fn parse(text: &str) -> Option<Meters> {
    let text = text.trim();
    let plain = |c: char| c.is_ascii_digit() || matches!(c, ',' | '.');
    if !text.chars().all(plain) {
        return None;
    }
    let value = text.replace(',', ".").parse().ok()?;
    Meters::new(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm_is_accepted_with_a_comma_or_a_point() {
        for (text, expected) in [("0,5", 0.5), ("0.5", 0.5), (" 0,5 ", 0.5), ("50", 50.0)] {
            assert_eq!(parse(text).map(Meters::value), Some(expected), "{text}");
        }
    }

    #[test]
    fn other_texts_are_not_an_arm() {
        for text in [
            "", " ", "0", "0,0", "-1", "abc", "0,5 m", "1,2,3", "1.2,3", ",", "1e3", "inf", "NaN",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
