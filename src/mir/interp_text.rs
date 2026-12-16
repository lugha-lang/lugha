//! Text in the interpreter: floats exactly as compiled code prints them
//! (the shortest decimal that reads back as the same float, in Lugha's
//! float syntax), parsing integers, and the runtime's string methods.

use std::rc::Rc;

use super::FloatTy;
use super::interp::{Stop, Value};
use super::interp_heap::{Contents, Heap};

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

/// `s.slice(from, to)`: a new string, or the runtime's panic when the
/// range isn't inside `s`.
pub(super) fn slice(heap: &mut Heap, s: &Value, from: &Value, to: &Value) -> Result<Value, Stop> {
    let (Value::Int(from), Value::Int(to)) = (from, to) else {
        return Err(Stop::Bug(format!("a slice from {from:?} to {to:?}")));
    };
    let text = heap.text(s)?;
    let len = text.len() as i128;
    if *from < 0 || from > to || *to > len {
        return Err(Stop::Panic(format!(
            "slice out of bounds: from {from} to {to} of a string of length {len}"
        )));
    }
    // The interpreter's strings are Rust's, so it can't hold half a
    // character, which compiled code's slices can.
    let part = text.get(*from as usize..*to as usize).ok_or_else(|| {
        Stop::Bug("a slice cutting a character, which the interpreter can't hold".into())
    })?;
    let part = Rc::from(part);
    Ok(heap.alloc(Contents::Text(part)))
}

/// `s.to_bytes()`: a new array of `s`'s bytes.
pub(super) fn bytes(heap: &mut Heap, s: &Value) -> Result<Value, Stop> {
    let bytes: Vec<Value> = (heap.text(s)?.bytes())
        .map(|b| Value::Int(b.into()))
        .collect();
    Ok(heap.alloc(Contents::Items(bytes)))
}

/// `a.is(b)` on two ends of channels: the same object.
pub(super) fn same(a: &Value, b: &Value) -> Result<Value, Stop> {
    match (a, b) {
        (Value::Obj(a), Value::Obj(b)) => Ok(Value::Bool(a == b)),
        _ => Err(Stop::Bug(format!("`is` on {a:?} and {b:?}"))),
    }
}

/// `$string.from_bytes(bytes)`: a new string of bytes the prelude built
/// from strings, so UTF-8 unless it cut a character.
pub(super) fn from_bytes(heap: &mut Heap, bytes: &Value) -> Result<Value, Stop> {
    let Value::Obj(r) = bytes else {
        return Err(Stop::Bug(format!("bytes expected, not {bytes:?}")));
    };
    let bytes = (heap.items_of(*r)?.iter())
        .map(|b| match b {
            Value::Int(n) => Ok(*n as u8),
            other => Err(Stop::Bug(format!("a byte expected, not {other:?}"))),
        })
        .collect::<Result<Vec<u8>, _>>()?;
    let text = String::from_utf8(bytes).map_err(|_| {
        Stop::Bug("bytes that aren't UTF-8, which the interpreter can't hold".into())
    })?;
    Ok(heap.alloc(Contents::Text(Rc::from(text))))
}

/// `parse_f64(s)`: an optional `-`, digits, an optional `.` and digits,
/// and an optional exponent (`e` or `E`, a sign, digits), nothing else;
/// then the nearest float, as the runtime's `strtod` gives it.
pub(super) fn parse_f64(text: &str) -> Option<f64> {
    let b = text.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i) {
        return None;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if !digits(&mut i) {
            return None;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !digits(&mut i) {
            return None;
        }
    }
    // Rust's parser rounds to nearest as `strtod` does, and overflows to
    // an infinity as it does.
    (i == b.len()).then(|| text.parse().ok()).flatten()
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
