//! A number's built-in methods, computed as compiled code computes them.
//! Integers are held exactly in an `i128`, floats in an `f64` (an `f32`
//! kept rounded to `f32`).

use super::interp::{Stop, Value};
use super::{BinOp, Conversion, FloatTy, IntTy, NumberOp, Ty};

/// The value of `op` on `args`, the first of type `of`.
pub(super) fn number(op: &NumberOp, of: &Ty, args: &[Value]) -> Result<Value, Stop> {
    match (op, args) {
        (NumberOp::Convert(how, to), [x]) => convert(*how, of, to, x),
        (NumberOp::Float(name, float), args) => float_builtin(name, *float, args),
        (NumberOp::ToBits, [Value::Float(x, float)]) => Ok(Value::Int(match float {
            FloatTy::F64 => i128::from(x.to_bits()),
            FloatTy::F32 => i128::from((*x as f32).to_bits()),
        })),
        (NumberOp::FromBits(float), [Value::Int(bits)]) => Ok(match float {
            FloatTy::F64 => Value::Float(f64::from_bits(*bits as u64), FloatTy::F64),
            FloatTy::F32 => Value::Float(f64::from(f32::from_bits(*bits as u32)), FloatTy::F32),
        }),
        (op, [Value::Int(a), rest @ ..]) => {
            let ty = int(of)?;
            let b = match rest {
                [Value::Int(b)] => Some(*b),
                [] => None,
                _ => return Err(Stop::Bug(format!("{op:?} on {rest:?}"))),
            };
            integer(op, ty, *a, b)
        }
        _ => Err(Stop::Bug(format!("{op:?} on {args:?}"))),
    }
}

/// An integer method of `a` (and `b`) of type `ty`.
fn integer(op: &NumberOp, ty: IntTy, a: i128, b: Option<i128>) -> Result<Value, Stop> {
    let width = u32::from(ty.bits);
    let bits = (a as u128) & mask(width);
    let two = |b: Option<i128>| b.ok_or_else(|| Stop::Bug(format!("{op:?} without its operand")));
    Ok(match op {
        NumberOp::Wrapping(o) => {
            let b = two(b)?;
            let exact = match o {
                BinOp::Add => a.wrapping_add(b),
                BinOp::Sub => a.wrapping_sub(b),
                _ => a.wrapping_mul(b),
            };
            Value::Int(wrap(exact, ty))
        }
        NumberOp::Checked(o) => {
            let b = two(b)?;
            let exact = match o {
                BinOp::Add => a.checked_add(b),
                BinOp::Sub => a.checked_sub(b),
                BinOp::Mul => a.checked_mul(b),
                _ => a.checked_div(b),
            };
            match exact.filter(|n| fits(*n, ty)) {
                Some(n) => Value::Variant(1, vec![Value::Int(n)]),
                None => Value::Variant(0, Vec::new()),
            }
        }
        NumberOp::Saturating(o) => {
            let b = two(b)?;
            let exact = match o {
                BinOp::Add => a.checked_add(b),
                BinOp::Sub => a.checked_sub(b),
                _ => a.checked_mul(b),
            };
            // Past even an `i128`, the signs say which end it clamps to.
            let n = exact.unwrap_or(if (a < 0) == (b < 0) {
                i128::MAX
            } else {
                i128::MIN
            });
            Value::Int(n.clamp(ty.min(), ty.max()))
        }
        NumberOp::Rotate(left) => {
            let k = two(b)?.rem_euclid(i128::from(width)) as u32;
            let k = if *left { k } else { (width - k) % width };
            let turned = ((bits << k) | (bits >> ((width - k) % width))) & mask(width);
            Value::Int(wrap(turned as i128, ty))
        }
        NumberOp::CountOnes => Value::Int(i128::from(bits.count_ones())),
        NumberOp::LeadingZeros => Value::Int(i128::from(bits.leading_zeros() - (128 - width))),
        NumberOp::TrailingZeros => Value::Int(i128::from(bits.trailing_zeros().min(width))),
        other => return Err(Stop::Bug(format!("{other:?} on an integer"))),
    })
}

/// The low `width` bits.
fn mask(width: u32) -> u128 {
    if width >= 128 {
        u128::MAX
    } else {
        (1u128 << width) - 1
    }
}

/// `n`'s low bits as a value of `ty`, two's complement.
pub(super) fn wrap(n: i128, ty: IntTy) -> i128 {
    let width = u32::from(ty.bits);
    let low = (n as u128) & mask(width);
    if ty.signed && low >> (width - 1) == 1 {
        (low as i128) - (1i128 << width)
    } else {
        low as i128
    }
}

/// Whether `ty` holds `n`.
fn fits(n: i128, ty: IntTy) -> bool {
    (ty.min()..=ty.max()).contains(&n)
}

fn int(ty: &Ty) -> Result<IntTy, Stop> {
    match ty {
        Ty::Int(int) => Ok(*int),
        other => Err(Stop::Bug(format!("an integer method on {other:?}"))),
    }
}

/// The panic of a conversion whose target can't hold its result.
fn out_of_range() -> Stop {
    Stop::Panic("conversion out of range".to_string())
}

/// `x`, of type `from`, converted to `to` the way `how` says.
fn convert(how: Conversion, from: &Ty, to: &Ty, x: &Value) -> Result<Value, Stop> {
    let some = |v: Option<Value>| match v {
        Some(v) => Value::Variant(1, vec![v]),
        None => Value::Variant(0, Vec::new()),
    };
    Ok(match (x, to) {
        (Value::Int(n), Ty::Int(t)) => match how {
            Conversion::TryInto => some(fits(*n, *t).then_some(Value::Int(*n))),
            Conversion::Truncate => Value::Int(wrap(*n, *t)),
            Conversion::Saturate => Value::Int((*n).clamp(t.min(), t.max())),
            // Between integers, exact or a panic.
            _ if fits(*n, *t) => Value::Int(*n),
            _ => return Err(out_of_range()),
        },
        // `n.try_into<char>()`: `Some` for a Unicode scalar value.
        (Value::Int(n), Ty::Char) if how == Conversion::TryInto => {
            let scalar = u32::try_from(*n).ok().and_then(char::from_u32).is_some();
            some(scalar.then_some(Value::Int(*n)))
        }
        (Value::Int(n), Ty::Float(t)) => {
            let near = nearest(*n as f64, *t, *n as f32);
            match how {
                Conversion::TryInto => {
                    some((exact_int(near) == Some(*n)).then_some(Value::Float(near, *t)))
                }
                _ => Value::Float(near, *t),
            }
        }
        (Value::Float(x, _), Ty::Int(t)) => {
            let whole = match how {
                Conversion::Round => x.round(),
                Conversion::Floor => x.floor(),
                Conversion::Ceil => x.ceil(),
                _ => x.trunc(),
            };
            let n = exact_int(whole).filter(|n| fits(*n, *t));
            match how {
                Conversion::TryInto => some(n.filter(|_| whole == *x).map(Value::Int)),
                Conversion::Saturate if x.is_nan() => Value::Int(0),
                Conversion::Saturate => {
                    let clamped = if *x < 0.0 { t.min() } else { t.max() };
                    Value::Int(n.unwrap_or(clamped))
                }
                _ => Value::Int(n.ok_or_else(out_of_range)?),
            }
        }
        (Value::Float(x, _), Ty::Float(t)) => {
            let near = nearest(*x, *t, *x as f32);
            let lost = x.is_finite() && near.is_infinite();
            match how {
                Conversion::TryInto => {
                    some((near == *x || x.is_nan()).then_some(Value::Float(near, *t)))
                }
                Conversion::Saturate if lost => Value::Float(f64::from(f32::MAX).copysign(*x), *t),
                _ if lost => return Err(out_of_range()),
                _ => Value::Float(near, *t),
            }
        }
        _ => {
            return Err(Stop::Bug(format!(
                "{how:?} of {x:?} from {from:?} to {to:?}"
            )));
        }
    })
}

/// `$float.name(args)` at float type `t`, as LLVM's intrinsic computes it:
/// in `f32` for an `f32`, whose result is then held widened.
fn float_builtin(name: &str, t: FloatTy, args: &[Value]) -> Result<Value, Stop> {
    let xs: Vec<f64> = (args.iter())
        .map(|a| match a {
            Value::Float(x, _) => Ok(*x),
            other => Err(Stop::Bug(format!("`$float.{name}` of {other:?}"))),
        })
        .collect::<Result<_, _>>()?;
    let wide = |f: fn(f64) -> f64, g: fn(f32) -> f32| match t {
        FloatTy::F64 => f(xs[0]),
        FloatTy::F32 => f64::from(g(xs[0] as f32)),
    };
    let result = match (name, xs.len()) {
        ("from_f64", 1) => match t {
            FloatTy::F64 => xs[0],
            FloatTy::F32 => f64::from(xs[0] as f32),
        },
        ("sqrt", 1) => wide(f64::sqrt, f32::sqrt),
        ("exp", 1) => wide(f64::exp, f32::exp),
        ("ln", 1) => wide(f64::ln, f32::ln),
        ("log10", 1) => wide(f64::log10, f32::log10),
        ("sin", 1) => wide(f64::sin, f32::sin),
        ("cos", 1) => wide(f64::cos, f32::cos),
        ("tan", 1) => wide(f64::tan, f32::tan),
        ("floor", 1) => wide(f64::floor, f32::floor),
        ("ceil", 1) => wide(f64::ceil, f32::ceil),
        // LLVM's `round` halves away from zero, as Rust's does.
        ("round", 1) => wide(f64::round, f32::round),
        ("pow", 2) => match t {
            FloatTy::F64 => xs[0].powf(xs[1]),
            FloatTy::F32 => f64::from((xs[0] as f32).powf(xs[1] as f32)),
        },
        ("atan2", 2) => match t {
            FloatTy::F64 => xs[0].atan2(xs[1]),
            FloatTy::F32 => f64::from((xs[0] as f32).atan2(xs[1] as f32)),
        },
        _ => {
            return Err(Stop::Bug(format!(
                "`$float.{name}` with {} arguments",
                xs.len()
            )));
        }
    };
    Ok(Value::Float(result, t))
}

/// A value of float type `t`: `wide` for an `f64`, `narrow` for an `f32`.
fn nearest(wide: f64, t: FloatTy, narrow: f32) -> f64 {
    match t {
        FloatTy::F64 => wide,
        FloatTy::F32 => f64::from(narrow),
    }
}

/// The integer `x` is, when it is a finite whole number an `i128` holds.
fn exact_int(x: f64) -> Option<i128> {
    // 2^127, the first power of two past `i128`'s range.
    const LIMIT: f64 = 170_141_183_460_469_231_731_687_303_715_884_105_728.0;
    (x.is_finite() && x.fract() == 0.0 && x.abs() < LIMIT).then_some(x as i128)
}

#[cfg(test)]
#[path = "numbers_tests.rs"]
mod tests;
