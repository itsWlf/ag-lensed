// JSON text helpers of the rig field view: comparing values, writing numbers, and building merge patches.

// A JSON number, the whole text.
pub fn json_number(text: &str) -> Option<f64> {
    let first = text.chars().next()?;
    if !(first.is_ascii_digit() || first == '-') {
        return None;
    }
    text.parse::<f64>().ok()
}

// The numbers of a JSON array of numbers.
pub fn json_numbers(text: &str) -> Option<Vec<f64>> {
    let body = text.strip_prefix('[')?.strip_suffix(']')?;
    body.split(',').map(|item| json_number(item.trim())).collect()
}

// Whether two numbers are the same value as a host stores it: within 1e-6 of the larger.
pub fn same_number(x: f64, y: f64) -> bool {
    (x - y).abs() <= 1e-6 * 1.0f64.max(x.abs().max(y.abs()))
}

// Whether two JSON values are equal: numbers and arrays of numbers by value, anything else by its text.
pub fn json_equal(a: &str, b: &str) -> bool {
    if let (Some(x), Some(y)) = (json_number(a), json_number(b)) {
        return same_number(x, y);
    }
    if let (Some(xs), Some(ys)) = (json_numbers(a), json_numbers(b)) {
        return xs.len() == ys.len() && xs.iter().zip(ys.iter()).all(|(x, y)| same_number(*x, *y));
    }
    a == b
}

// A double as the shortest JSON number that reads back as the same double.
pub fn json_double(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    format!("{v}")
}

// A JSON merge patch that sets one rig path to a JSON value.
pub fn patch_of(path: &str, value: &str) -> String {
    let parts: Vec<&str> = path.split('.').collect();
    let mut open = String::new();
    for p in &parts {
        open.push_str(&format!("{{\"{p}\":"));
    }
    format!("{open}{value}{}", "}".repeat(parts.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_values() {
        assert!(json_equal("2", "2.0000001"));
        assert!(!json_equal("2", "2.1"));
        assert!(json_equal("[1,2,3]", "[1, 2, 3.0]"));
        assert!(json_equal("\"rggb\"", "\"rggb\""));
        assert!(!json_equal("true", "false"));
    }

    #[test]
    fn writes_patches() {
        assert_eq!(patch_of("iris.fNumber", "8"), "{\"iris\":{\"fNumber\":8}}");
        assert_eq!(json_double(0.1), "0.1");
        assert_eq!(json_double(2.0), "2");
        assert_eq!(json_double(f64::NAN), "0");
    }
}
