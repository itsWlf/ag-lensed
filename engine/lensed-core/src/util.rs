//! Helpers that reproduce JavaScript semantics the specification relies on.

use serde_json::{Map, Value};

/// `Math.hypot` as V8 computes it: the largest magnitude scales the terms, which are summed with Kahan compensation.
pub fn js_hypot(values: &[f64]) -> f64 {
    let mut max = 0.0f64;
    let mut nan = false;
    for v in values {
        let a = v.abs();
        if a.is_nan() {
            nan = true;
        } else if a > max {
            max = a;
        }
    }
    if max == f64::INFINITY {
        return f64::INFINITY;
    }
    if nan {
        return f64::NAN;
    }
    if max == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut compensation = 0.0f64;
    for v in values {
        let n = v.abs() / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

/// Two argument `Math.hypot`.
/// A hasher for the small integer keys of the lookup tables on the packer's hot paths (field buckets, path indices, float bits): one multiply and rotate per word, several times faster than the default hasher.
/// It does not resist chosen keys, so it is for keys the program makes itself.
#[derive(Default, Clone, Copy)]
pub struct FastHasher(u64);

impl std::hash::Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517C_C1B7_2722_0A95);
    }

    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64);
    }

    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }

    fn write_i64(&mut self, v: i64) {
        self.write_u64(v as u64);
    }

    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

/// A HashMap on FastHasher.
pub type FastMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FastHasher>>;

pub fn hypot2(a: f64, b: f64) -> f64 {
    js_hypot(&[a, b])
}

/// Three argument `Math.hypot`.
pub fn hypot3(a: f64, b: f64, c: f64) -> f64 {
    js_hypot(&[a, b, c])
}

/// JavaScript `Math.sign` for a finite or infinite number.
pub fn js_sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        x
    }
}

/// True for a JSON object, the `isObject` test of the JavaScript modules.
pub fn is_object(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Object(_)))
}

/// JavaScript truthiness of a JSON value; a missing value is falsy.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// The `num` test: a finite number.
pub fn num(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        _ => None,
    }
}

/// True when the value is a finite number.
pub fn is_num(v: Option<&Value>) -> bool {
    num(v).is_some()
}

/// `Number.isInteger` of a JSON value.
pub fn int(v: Option<&Value>) -> Option<f64> {
    num(v).filter(|x| x.fract() == 0.0)
}

/// True when the value is an integer.
pub fn is_int(v: Option<&Value>) -> bool {
    int(v).is_some()
}

/// True when the value is a boolean.
pub fn is_bool(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(_)))
}

/// True when the value is a string.
pub fn is_str(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::String(_)))
}

/// The string of a JSON value, if it is one.
pub fn as_str(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

/// Field of an object value, None for a missing field or a non object.
pub fn get<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    match v {
        Some(Value::Object(m)) => m.get(key),
        _ => None,
    }
}

/// Mutable object map of a value, if it is an object.
pub fn obj_mut(v: &mut Value) -> Option<&mut Map<String, Value>> {
    match v {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Formats a number the way JavaScript template strings do for the values that occur in messages.
pub fn js_num(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if x.fract() == 0.0 && x.abs() < 1e21 {
        return format!("{}", x as i64);
    }
    // JavaScript writes a magnitude below 1e-6 or from 1e21 with an exponent, signed when positive.
    if x.abs() < 1e-6 {
        return format!("{x:e}");
    }
    if x.abs() >= 1e21 {
        return format!("{x:e}").replace('e', "e+");
    }
    format!("{x}")
}

/// JavaScript `Number(text)` for the tokens the importers read; None (undefined) is NaN.
pub fn js_number(token: Option<&str>) -> f64 {
    let Some(t) = token else { return f64::NAN };
    let s = t.trim();
    if s.is_empty() {
        return 0.0;
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let lower = s.to_ascii_lowercase();
    if lower.contains("inf") || lower.contains("nan") {
        return f64::NAN;
    }
    s.parse::<f64>().unwrap_or(f64::NAN)
}

/// Deep merges `value` over `defaults`: objects merge key by key, everything else replaces (the `mergeDefaults` of core/rig.js).
/// `value` None stands for undefined.
pub fn merge_defaults(defaults: &Value, value: Option<&Value>) -> Value {
    let Some(v) = value else { return defaults.clone() };
    match (defaults, v) {
        (Value::Object(d), Value::Object(o)) => {
            let mut out = Map::new();
            for (k, dv) in d {
                out.insert(k.clone(), merge_defaults(dv, o.get(k)));
            }
            for (k, ov) in o {
                if !d.contains_key(k) {
                    out.insert(k.clone(), ov.clone());
                }
            }
            Value::Object(out)
        }
        _ => v.clone(),
    }
}
