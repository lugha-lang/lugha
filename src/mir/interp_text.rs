//! Floats as text, exactly as compiled code prints them: the shortest
//! decimal that reads back as the same float, in Lugha's float syntax.

use super::FloatTy;

/// `x` as text: always a `.` with a digit on each side, an exponent
/// (`1.0e16`, `2.5e-7`) when the magnitude is at or above `1e16` or below
/// `1e-5`, and `inf`, `-inf`, `NaN` and `-0.0` as they are. An `f32`
/// gives the shortest decimal that reads back as the same `f32`.
pub(super) fn float_text(x: f64, ty: FloatTy) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    // Rust's `{:e}` is the shortest form that reads back the same, which
    // is what the runtime searches for: `3.0000000000000004e-1`, `1e16`.
    let sci = match ty {
        FloatTy::F32 => format!("{:e}", x as f32),
        FloatTy::F64 => format!("{x:e}"),
    };
    let (mantissa, exponent) = sci
        .split_once('e')
        .expect("`{:e}` always writes an exponent");
    let exponent: i32 = exponent.parse().expect("`{:e}`'s exponent is a number");
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let mut out = String::from(if x < 0.0 { "-" } else { "" });
    let magnitude = x.abs();
    if !(1e-5..1e16).contains(&magnitude) {
        out.push_str(&digits[..1]);
        out.push('.');
        out.push_str(if digits.len() > 1 { &digits[1..] } else { "0" });
        out.push_str(&format!("e{exponent}"));
    } else if exponent >= 0 {
        let whole = exponent as usize + 1;
        for i in 0..whole {
            out.push(digits.as_bytes().get(i).map_or('0', |&b| b as char));
        }
        out.push('.');
        out.push_str(if digits.len() > whole {
            &digits[whole..]
        } else {
            "0"
        });
    } else {
        out.push_str("0.");
        out.push_str(&"0".repeat((-exponent - 1) as usize));
        out.push_str(&digits);
    }
    out
}

/// `parse_i64`'s rule: an optional `-`, then one or more decimal digits,
/// the whole fitting an `i64`.
pub(super) fn parse_i64(text: &str) -> Option<i128> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>().ok().map(i128::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_as_compiled_code_prints_them() {
        let f64s = [
            (2.0, "2.0"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1.0e16, "1.0e16"),
            (1.5e16, "1.5e16"),
            (0.00001, "0.00001"),
            (2.5e-7, "2.5e-7"),
            (123.456, "123.456"),
            (-3.75, "-3.75"),
            (1e15, "1000000000000000.0"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "NaN"),
            (-0.0, "-0.0"),
            (0.0, "0.0"),
        ];
        for (x, text) in f64s {
            assert_eq!(float_text(x, FloatTy::F64), text, "{x:?}");
        }
        assert_eq!(float_text(f64::from(0.1f32), FloatTy::F32), "0.1");
        assert_eq!(
            float_text(f64::from(1.0f32 / 3.0), FloatTy::F32),
            "0.33333334"
        );
    }
}
