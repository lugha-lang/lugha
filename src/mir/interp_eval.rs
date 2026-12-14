//! Evaluating MIR inside a frame: reading and writing places (an index
//! out of bounds panics, as compiled code does) and computing rvalues
//! (arithmetic panics where compiled code panics).

use std::cmp::Ordering;
use std::rc::Rc;

use super::interp::{Frame, Stop, Value};
use super::interp_text::float_text;
use super::{BinOp, Const, FloatTy, IntTy, Operand, Place, Projection, Rvalue, Ty, UnOp};

/// An operand's value.
pub(super) fn read(frame: &Frame, operand: &Operand) -> Result<Value, Stop> {
    match operand {
        Operand::Place(place) => read_place(frame, place),
        Operand::Const(c) => Ok(match c {
            Const::Int(n, _) => Value::Int(*n),
            Const::Bool(b) => Value::Bool(*b),
            Const::Unit => Value::Unit,
            Const::Str(s) => Value::Str(Rc::from(s.as_str())),
            Const::Float(x, ty) => Value::Float(*x, *ty),
        }),
    }
}

/// What `place` holds, a copy.
pub(super) fn read_place(frame: &Frame, place: &Place) -> Result<Value, Stop> {
    let mut value = &frame.locals[place.local.0 as usize];
    for step in &place.projection {
        value = match (step, value) {
            (Projection::Field { index, .. }, Value::Parts(parts)) => &parts[*index as usize],
            (Projection::Index(at), Value::Parts(items)) => {
                let i = element(frame, *at, items.len())?;
                &items[i]
            }
            // A string's byte, the last step: nothing projects into a `u8`.
            (Projection::Index(at), Value::Str(text)) => {
                let i = element(frame, *at, text.len())?;
                return Ok(Value::Int(i128::from(text.as_bytes()[i])));
            }
            (Projection::Payload { index, .. }, Value::Variant(_, payloads)) => {
                &payloads[*index as usize]
            }
            (step, other) => return Err(bug(step, other)),
        };
    }
    Ok(value.clone())
}

/// Stores `value` into `place`.
pub(super) fn write(frame: &mut Frame, place: &Place, value: Value) -> Result<(), Stop> {
    // Indexes are read before borrowing the local being written.
    let indexes: Vec<Option<Value>> = place
        .projection
        .iter()
        .map(|step| match step {
            Projection::Index(at) => Some(frame.locals[at.0 as usize].clone()),
            _ => None,
        })
        .collect();
    let mut slot = &mut frame.locals[place.local.0 as usize];
    for (step, index) in place.projection.iter().zip(indexes) {
        slot = match (step, slot) {
            // A write copies parts something else still shares, as
            // compiled code's copy on write does.
            (Projection::Field { index, .. }, Value::Parts(parts)) => {
                &mut Rc::make_mut(parts)[*index as usize]
            }
            (Projection::Index(_), Value::Parts(items)) => {
                let i = in_bounds(index.as_ref(), items.len())?;
                &mut Rc::make_mut(items)[i]
            }
            (Projection::Payload { index, .. }, Value::Variant(_, payloads)) => {
                &mut Rc::make_mut(payloads)[*index as usize]
            }
            (step, other) => return Err(bug(step, other)),
        };
    }
    *slot = value;
    Ok(())
}

/// The element index local `at` holds, checked against `len`.
fn element(frame: &Frame, at: super::Local, len: usize) -> Result<usize, Stop> {
    in_bounds(Some(&frame.locals[at.0 as usize]), len)
}

/// `index` as a position in something `len` long, or the panic compiled
/// code gives.
fn in_bounds(index: Option<&Value>, len: usize) -> Result<usize, Stop> {
    match index {
        Some(Value::Int(i)) if *i >= 0 && (*i as u128) < len as u128 => Ok(*i as usize),
        Some(Value::Int(_)) => Err(Stop::Panic("index out of bounds".to_string())),
        other => Err(Stop::Bug(format!(
            "an index that isn't an integer: {other:?}"
        ))),
    }
}

/// A projection that doesn't fit the value it walks into.
fn bug(step: &Projection, value: &Value) -> Stop {
    Stop::Bug(format!("{step:?} into {value:?}"))
}

/// An rvalue's value, or the panic it causes.
pub(super) fn evaluate(frame: &Frame, rvalue: &Rvalue) -> Result<Value, Stop> {
    let overflow = || Stop::Panic("integer overflow".to_string());
    match rvalue {
        // The checker allows only casts that keep the value.
        Rvalue::Use(a) | Rvalue::Cast(a, _) => read(frame, a),
        Rvalue::Unary(UnOp::Not, _, a) => match read(frame, a)? {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(Stop::Bug(format!("`!` on {other:?}"))),
        },
        Rvalue::Unary(UnOp::Neg, ty, a) => match read(frame, a)? {
            Value::Float(x, float) => Ok(Value::Float(-x, float)),
            Value::Int(n) => fit(-n, int(ty)?).ok_or_else(overflow),
            other => Err(Stop::Bug(format!("`-` on {other:?}"))),
        },
        Rvalue::Binary(op, ty, a, b) => binary(*op, ty, read(frame, a)?, read(frame, b)?),
        Rvalue::Aggregate(kind, ops) => {
            let parts = ops
                .iter()
                .map(|o| read(frame, o))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(match kind {
                super::Aggregate::Variant { index, .. } => Value::Variant(*index, Rc::new(parts)),
                super::Aggregate::Struct { .. } | super::Aggregate::Array => {
                    Value::Parts(Rc::new(parts))
                }
            })
        }
        Rvalue::Repeat(value, count) => {
            let item = read(frame, value)?;
            match read(frame, count)? {
                Value::Int(n) if n >= 0 => Ok(Value::Parts(Rc::new(vec![item; n as usize]))),
                Value::Int(_) => Err(Stop::Panic("negative array length".to_string())),
                other => Err(Stop::Bug(format!("a count of {other:?}"))),
            }
        }
        Rvalue::Concat(a, b) => match (&read(frame, a)?, &read(frame, b)?) {
            (Value::Str(a), Value::Str(b)) => Ok(Value::Str(Rc::from(format!("{a}{b}")))),
            (a, b) => Err(Stop::Bug(format!("`concat` of {a:?} and {b:?}"))),
        },
        Rvalue::Text(a, _) => Ok(Value::Str(Rc::from(match read(frame, a)? {
            Value::Int(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Float(x, ty) => float_text(x, ty),
            other => return Err(Stop::Bug(format!("`text` of {other:?}"))),
        }))),
        Rvalue::Len(place) => match &read_place(frame, place)? {
            Value::Parts(items) => Ok(Value::Int(items.len() as i128)),
            Value::Str(text) => Ok(Value::Int(text.len() as i128)),
            other => Err(Stop::Bug(format!("`len` of {other:?}"))),
        },
    }
}

/// `x op y` for operands of type `ty`.
fn binary(op: BinOp, ty: &Ty, x: Value, y: Value) -> Result<Value, Stop> {
    let overflow = || Stop::Panic("integer overflow".to_string());
    if let (Value::Bool(x), Value::Bool(y)) = (&x, &y) {
        return match op {
            BinOp::Eq => Ok(Value::Bool(x == y)),
            BinOp::Ne => Ok(Value::Bool(x != y)),
            _ => Err(Stop::Bug(format!("{op:?} on bools"))),
        };
    }
    match (&x, &y) {
        (Value::Float(x, float), Value::Float(y, _)) => {
            return Ok(float_binary(op, *x, *y, *float));
        }
        (Value::Str(x), Value::Str(y)) => return compare(op, x.as_bytes().cmp(y.as_bytes())),
        _ => {}
    }
    let (Value::Int(x), Value::Int(y)) = (&x, &y) else {
        return Err(Stop::Bug(format!("{op:?} on {x:?} and {y:?}")));
    };
    let (x, y) = (*x, *y);
    let ty = int(ty)?;
    let result = match op {
        BinOp::Add => x + y,
        BinOp::Sub => x - y,
        BinOp::Mul => x.checked_mul(y).ok_or_else(overflow)?,
        BinOp::Div | BinOp::Rem => {
            if y == 0 {
                return Err(Stop::Panic("division by zero".to_string()));
            }
            // `MIN / -1` and `MIN % -1` panic as overflow, as compiled code does.
            if ty.signed && x == ty.min() && y == -1 {
                return Err(overflow());
            }
            if op == BinOp::Div { x / y } else { x % y }
        }
        BinOp::Eq => return Ok(Value::Bool(x == y)),
        BinOp::Ne => return Ok(Value::Bool(x != y)),
        BinOp::Lt => return Ok(Value::Bool(x < y)),
        BinOp::Le => return Ok(Value::Bool(x <= y)),
        BinOp::Gt => return Ok(Value::Bool(x > y)),
        BinOp::Ge => return Ok(Value::Bool(x >= y)),
    };
    fit(result, ty).ok_or_else(overflow)
}

/// `x op y` on floats of type `ty`, by IEEE 754: nothing panics, and an
/// `f32` result is rounded to `f32` (exact, since an `f64` holds every
/// `f32` operation's result before rounding).
fn float_binary(op: BinOp, x: f64, y: f64, ty: FloatTy) -> Value {
    let result = match op {
        BinOp::Add => x + y,
        BinOp::Sub => x - y,
        BinOp::Mul => x * y,
        BinOp::Div => x / y,
        // Rust's `%` on floats is C's `fmod`, as LLVM's `frem` is.
        BinOp::Rem => x % y,
        BinOp::Eq => return Value::Bool(x == y),
        BinOp::Ne => return Value::Bool(x != y),
        BinOp::Lt => return Value::Bool(x < y),
        BinOp::Le => return Value::Bool(x <= y),
        BinOp::Gt => return Value::Bool(x > y),
        BinOp::Ge => return Value::Bool(x >= y),
    };
    match ty {
        FloatTy::F32 => Value::Float(f64::from(result as f32), ty),
        FloatTy::F64 => Value::Float(result, ty),
    }
}

/// A comparison's result from the order of its two sides.
fn compare(op: BinOp, order: Ordering) -> Result<Value, Stop> {
    Ok(Value::Bool(match op {
        BinOp::Eq => order.is_eq(),
        BinOp::Ne => order.is_ne(),
        BinOp::Lt => order.is_lt(),
        BinOp::Le => order.is_le(),
        BinOp::Gt => order.is_gt(),
        BinOp::Ge => order.is_ge(),
        other => return Err(Stop::Bug(format!("{other:?} on strings"))),
    }))
}

/// The integer type arithmetic is done in.
fn int(ty: &Ty) -> Result<IntTy, Stop> {
    match ty {
        Ty::Int(int) => Ok(*int),
        other => Err(Stop::Bug(format!("arithmetic on {other:?}"))),
    }
}

/// `n` if it fits `ty`.
fn fit(n: i128, ty: IntTy) -> Option<Value> {
    (ty.min()..=ty.max()).contains(&n).then_some(Value::Int(n))
}
