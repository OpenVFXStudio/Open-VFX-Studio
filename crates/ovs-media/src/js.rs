//! JavaScript number semantics: the single implementation of `String(n)`, `Math.round` and "a JSON number as
//! `JSON.stringify` writes it" for every crate (ffmpeg filter text, sidecar JSON, zod messages, scene props).

/// `String(n)` as JavaScript prints it (ECMAScript Number::toString): shortest round-trip digits, positional
/// notation for `1e-7 < |n| < 1e21`, exponent form otherwise, `-0` printed as `0`.
pub fn js_num(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n == 0.0 {
        return "0".into();
    }
    if n.is_infinite() {
        return if n < 0.0 { "-Infinity" } else { "Infinity" }.into();
    }
    // `{:e}` yields the shortest round-trip digits: "d[.ddd]e<exp>".
    let sci = format!("{:e}", n.abs());
    let (mant, exp) = sci.split_once('e').expect("exponent form");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n10 = exp.parse::<i32>().expect("exponent") + 1; // value = 0.digits * 10^n10
    let mut s = String::new();
    if n < 0.0 {
        s.push('-');
    }
    if k <= n10 && n10 <= 21 {
        s.push_str(&digits);
        s.push_str(&"0".repeat((n10 - k) as usize));
    } else if 0 < n10 && n10 <= 21 {
        s.push_str(&digits[..n10 as usize]);
        s.push('.');
        s.push_str(&digits[n10 as usize..]);
    } else if -6 < n10 && n10 <= 0 {
        s.push_str("0.");
        s.push_str(&"0".repeat((-n10) as usize));
        s.push_str(&digits);
    } else {
        let e = n10 - 1;
        s.push_str(&digits[..1]);
        if k > 1 {
            s.push('.');
            s.push_str(&digits[1..]);
        }
        s.push('e');
        s.push(if e < 0 { '-' } else { '+' });
        s.push_str(&e.abs().to_string());
    }
    s
}

/// `Math.round`: halves round toward +Infinity (Rust's `f64::round` rounds them away from zero).
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 { 0.0 } else { r }
}

/// A JSON number as `JSON.stringify` writes it: whole values (below 2^53) as integers (`30`, not `30.0`), others as
/// floats; non-finite values become `null`.
pub fn js_json_number(n: f64) -> serde_json::Value {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        serde_json::Value::from(n as i64)
    } else {
        serde_json::Value::from(n)
    }
}
