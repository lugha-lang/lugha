//! Computing rvalues inside a frame: arithmetic panics where compiled code
//! panics, and arrays, strings and boxes made are new counted objects.

use std::cmp::Ordering;
use std::rc::Rc;

use super::interp::{Frame, Stop, Value};
use super::interp_heap::{Contents, Heap};
use super::interp_place::{read, read_place};
use super::interp_text::float_text;
use super::{Aggregate, BinOp, FloatTy, IntTy, Operand, Rvalue, Ty, UnOp};

/// An rvalue's value, or the panic it causes.
pub(super) fn evaluate(frame: &mut Frame, heap: &mut Heap, rvalue: &Rvalue) -> Result<Value, Stop> {
    let overflow = || Stop::Panic("integer overflow".to_string());
    match rvalue {
        // The checker allows only casts that keep the value.
        // Lossless: a `char` and a byte are held as their code points.
        Rvalue::Use(a) | Rvalue::Cast(a, _) | Rvalue::CharOf(a) => read(frame, heap, a),
        // Only C makes a handle, and a program calling C is never run.
        Rvalue::Address(_) => Err(Stop::Bug("a C handle's address interpreted".into())),
        // Only C gives a pointer to view, and a program calling C is never run.
        Rvalue::ViewOf(..) | Rvalue::ViewArray(_) | Rvalue::CopyFrom(..) => {
            Err(Stop::Bug("a view of C's memory interpreted".into()))
        }
        // A union's fields share its bytes, which the interpreter doesn't
        // hold: a program building one needs the system.
        Rvalue::Aggregate(Aggregate::Union { .. }, _) => {
            Err(Stop::Bug("an `extern union` interpreted".into()))
        }
        // Exact: the checker allows only what the float holds.
        Rvalue::ToFloat(a, float) => match read(frame, heap, a)? {
            Value::Int(n) => Ok(Value::Float(n as f64, *float)),
            Value::Float(x, _) => Ok(Value::Float(x, *float)),
            other => Err(Stop::Bug(format!("`as` a float of {other:?}"))),
        },
        // The environment's holder becomes the function value's.
        Rvalue::Closure(name, env) => match read(frame, heap, env)? {
            Value::Obj(r) => Ok(Value::Fun(Rc::from(name.as_str()), Some(r))),
            other => Err(Stop::Bug(format!("a closure of {other:?}"))),
        },
        Rvalue::Format(a, of, spec) => {
            let value = read(frame, heap, a)?;
            let text = super::interp_format::format(heap, &value, of, spec)?;
            Ok(heap.alloc(Contents::Text(Rc::from(text))))
        }
        Rvalue::RefNew(a, _) => {
            let value = read(frame, heap, a)?;
            Ok(heap.new_cell(value))
        }
        Rvalue::RefGet(a) => {
            let cell = read(frame, heap, a)?;
            heap.cell_get(&cell)
        }
        Rvalue::WeakNew(a) => match read(frame, heap, a)? {
            Value::Obj(r) => Ok(Value::Weak(r)),
            other => Err(Stop::Bug(format!("a weak handle to {other:?}"))),
        },
        Rvalue::WeakGet(a) => {
            let weak = read(frame, heap, a)?;
            heap.weak_get(&weak)
        }
        Rvalue::Included(bytes) => {
            let items = bytes.iter().map(|b| Value::Int(i128::from(*b))).collect();
            Ok(heap.alloc(Contents::Items(items)))
        }
        // The reader gets a holder of its own.
        Rvalue::Global(key) => {
            let value = (heap.globals.get(key).cloned()).ok_or_else(|| {
                Stop::Bug(format!("constant `{key}` read before it was computed"))
            })?;
            heap.retain(&value)?;
            Ok(value)
        }
        Rvalue::ParseInt(a) => {
            let value = read(frame, heap, a)?;
            Ok(match super::interp_text::parse_i64(heap.text(&value)?) {
                Some(n) => Value::Variant(1, vec![Value::Int(n)]),
                None => Value::Variant(0, Vec::new()),
            })
        }
        Rvalue::ParseFloat(a) => {
            let value = read(frame, heap, a)?;
            Ok(match super::interp_text::parse_f64(heap.text(&value)?) {
                Some(x) => Value::Variant(1, vec![Value::Float(x, FloatTy::F64)]),
                None => Value::Variant(0, Vec::new()),
            })
        }
        Rvalue::FromUtf8(a) => {
            let value = read(frame, heap, a)?;
            let Value::Obj(r) = value else {
                return Err(Stop::Bug(format!("bytes expected, not {value:?}")));
            };
            let bytes = (heap.items_of(r)?.iter())
                .map(|b| match b {
                    Value::Int(n) => Ok(*n as u8),
                    other => Err(Stop::Bug(format!("a byte expected, not {other:?}"))),
                })
                .collect::<Result<Vec<u8>, _>>()?;
            // `Result` declares `Ok` first, then `Err`.
            Ok(match std::str::from_utf8(&bytes) {
                Ok(text) => Value::Variant(0, vec![heap.alloc(Contents::Text(Rc::from(text)))]),
                Err(e) => {
                    let message = format!("invalid UTF-8 at byte {}", e.valid_up_to());
                    Value::Variant(1, vec![heap.alloc(Contents::Text(Rc::from(message)))])
                }
            })
        }
        Rvalue::Box(a, table) => {
            let value = read(frame, heap, a)?;
            super::interp_interfaces::boxed(heap, table, value)
        }
        // The same box: its table serves every method of an interface its
        // own extends, by name.
        Rvalue::Upcast(a, _) => read(frame, heap, a),
        Rvalue::Holds(a, ty) => {
            let value = read(frame, heap, a)?;
            super::interp_interfaces::holds(heap, &value, ty)
        }
        Rvalue::Slice(s, from, to, _) => {
            let (s, from, to) = (
                read(frame, heap, s)?,
                read(frame, heap, from)?,
                read(frame, heap, to)?,
            );
            super::interp_text::slice(heap, &s, &from, &to)
        }
        Rvalue::Bytes(s) => {
            let s = read(frame, heap, s)?;
            super::interp_text::bytes(heap, &s)
        }
        // Any fixed key: a map's order is its entries', whatever it is.
        Rvalue::HashKey(word) => Ok(Value::Int(0x0123_4567_89ab_cdef ^ i128::from(*word))),
        Rvalue::HashChunk(s, i) => {
            let s = read(frame, heap, s)?;
            let Value::Int(from) = read(frame, heap, i)? else {
                return Err(Stop::Bug("a chunk from a non-integer".into()));
            };
            let bytes = heap.text(&s)?.as_bytes();
            let from = usize::try_from(from).map_err(|_| Stop::Bug("a chunk before 0".into()))?;
            let mut word = [0u8; 8];
            let tail = bytes.get(from..).unwrap_or_default();
            let n = tail.len().min(8);
            word[..n].copy_from_slice(&tail[..n]);
            Ok(Value::Int(i128::from(u64::from_le_bytes(word))))
        }
        Rvalue::FromBytes(a) => {
            let bytes = read(frame, heap, a)?;
            super::interp_text::from_bytes(heap, &bytes)
        }
        Rvalue::Same(a, b) => {
            super::interp_text::same(&read(frame, heap, a)?, &read(frame, heap, b)?)
        }
        Rvalue::Debug(a, ty, shapes) => {
            let value = read(frame, heap, a)?;
            let mut text = String::new();
            super::interp_debug::debug(&value, ty, shapes, heap, &mut text)?;
            Ok(heap.alloc(Contents::Text(Rc::from(text))))
        }
        Rvalue::Number(op, of, ops, _) => {
            let args = ops
                .iter()
                .map(|o| read(frame, heap, o))
                .collect::<Result<Vec<_>, _>>()?;
            super::interp_numbers::number(op, of, &args)
        }
        Rvalue::Pop(place, boxed, _) => match super::interp_place::items(frame, heap, place)?.pop()
        {
            None => Ok(Value::Variant(0, Vec::new())),
            Some(last) if *boxed => Ok(Value::Variant(1, vec![heap.alloc(Contents::Boxed(last))])),
            Some(last) => Ok(Value::Variant(1, vec![last])),
        },
        Rvalue::Unary(UnOp::Not, _, a, _) => match read(frame, heap, a)? {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(Stop::Bug(format!("`!` on {other:?}"))),
        },
        // In two's complement, `!n` is `-n - 1` at any width.
        Rvalue::Unary(UnOp::BitNot, ty, a, _) => match read(frame, heap, a)? {
            Value::Int(n) => {
                let ty = int(ty)?;
                Ok(Value::Int(if ty.signed { !n } else { ty.max() - n }))
            }
            other => Err(Stop::Bug(format!("`~` on {other:?}"))),
        },
        Rvalue::Unary(UnOp::Neg, ty, a, _) => match read(frame, heap, a)? {
            Value::Float(x, float) => Ok(Value::Float(-x, float)),
            Value::Int(n) => fit(-n, int(ty)?).ok_or_else(overflow),
            other => Err(Stop::Bug(format!("`-` on {other:?}"))),
        },
        Rvalue::Binary(op, ty, a, b, _) => {
            let (x, y) = (read(frame, heap, a)?, read(frame, heap, b)?);
            let value = binary(*op, ty, &x, &y, heap)?;
            let constants = matches!((a, b), (Operand::Const(_), Operand::Const(_)));
            Ok(if constants {
                folded(value, &x, &y)
            } else {
                value
            })
        }
        Rvalue::Aggregate(kind, ops) => {
            let parts = ops
                .iter()
                .map(|o| read(frame, heap, o))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(match kind {
                Aggregate::Variant { index, boxed, .. } => {
                    // A slot leading back to its enum lives in a box, which
                    // takes over the payload's holder.
                    let payloads = parts
                        .into_iter()
                        .zip(boxed)
                        .map(|(p, b)| {
                            if *b {
                                heap.alloc(Contents::Boxed(p))
                            } else {
                                p
                            }
                        })
                        .collect();
                    Value::Variant(*index, payloads)
                }
                Aggregate::Struct { .. } => Value::Parts(parts),
                Aggregate::Array | Aggregate::Env(..) => heap.alloc(Contents::Items(parts)),
                Aggregate::Union { .. } => unreachable!("refused above"),
            })
        }
        Rvalue::Repeat(value, count, _) => {
            let item = read(frame, heap, value)?;
            match read(frame, heap, count)? {
                Value::Int(n) if n >= 0 => {
                    // Each element is a holder; the operand keeps its own.
                    for _ in 0..n {
                        heap.retain(&item)?;
                    }
                    Ok(heap.alloc(Contents::Items(vec![item; n as usize])))
                }
                Value::Int(_) => Err(Stop::Panic("negative array length".to_string())),
                other => Err(Stop::Bug(format!("a count of {other:?}"))),
            }
        }
        Rvalue::Concat(a, b) => {
            let (x, y) = (read(frame, heap, a)?, read(frame, heap, b)?);
            // Two arrays: a new one whose items are both arrays', each a holder.
            if let (Value::Obj(p), Value::Obj(q)) = (&x, &y)
                && let Contents::Items(first) = heap.get(*p)?
            {
                let mut items = first.clone();
                items.extend(heap.items_of(*q)?);
                for item in &items {
                    heap.retain(item)?;
                }
                return Ok(heap.alloc(Contents::Items(items)));
            }
            let joined = format!("{}{}", heap.text(&x)?, heap.text(&y)?);
            Ok(heap.alloc(Contents::Text(Rc::from(joined))))
        }
        Rvalue::Text(a, ty) => {
            let text = match read(frame, heap, a)? {
                Value::Int(n) if *ty == Ty::Char => char_of(n)?.to_string(),
                Value::Int(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                Value::Float(x, ty) => float_text(x, ty),
                other => return Err(Stop::Bug(format!("`text` of {other:?}"))),
            };
            Ok(heap.alloc(Contents::Text(Rc::from(text))))
        }
        Rvalue::Len(place) => {
            let value = read_place(frame, heap, place)?;
            let len = match &value {
                Value::Obj(r) => match heap.get(*r)? {
                    Contents::Items(items) => items.len(),
                    Contents::Text(text) => text.len(),
                    other => return Err(Stop::Bug(format!("`len` of {other:?}"))),
                },
                Value::Str(text) => text.len(),
                other => return Err(Stop::Bug(format!("`len` of {other:?}"))),
            };
            Ok(Value::Int(len as i128))
        }
    }
}

/// `x op y` for operands of type `ty`.
fn binary(op: BinOp, ty: &Ty, x: &Value, y: &Value, heap: &Heap) -> Result<Value, Stop> {
    let overflow = || Stop::Panic("integer overflow".to_string());
    if let (Value::Bool(x), Value::Bool(y)) = (x, y) {
        return match op {
            BinOp::Eq => Ok(Value::Bool(x == y)),
            BinOp::Ne => Ok(Value::Bool(x != y)),
            _ => Err(Stop::Bug(format!("{op:?} on bools"))),
        };
    }
    if let (Value::Float(x, float), Value::Float(y, _)) = (x, y) {
        return Ok(float_binary(op, *x, *y, *float));
    }
    if *ty == Ty::Str {
        let (x, y) = (heap.text(x)?, heap.text(y)?);
        return compare(op, x.as_bytes().cmp(y.as_bytes()));
    }
    // Characters compare by code point.
    if let (Ty::Char, Value::Int(x), Value::Int(y)) = (ty, x, y) {
        return compare(op, x.cmp(y));
    }
    let (Value::Int(x), Value::Int(y)) = (x, y) else {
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
        // On values held sign-extended, `&`, `|` and `^` stay in range.
        BinOp::BitAnd => return Ok(Value::Int(x & y)),
        BinOp::BitOr => return Ok(Value::Int(x | y)),
        BinOp::BitXor => return Ok(Value::Int(x ^ y)),
        BinOp::Shl | BinOp::Shr => {
            if y < 0 || y >= i128::from(ty.bits) {
                return Err(Stop::Panic("shift out of range".to_string()));
            }
            // `>>` on a sign-extended signed value copies the sign bit; an
            // unsigned value is never negative, so it fills with zeros.
            let shifted = if op == BinOp::Shl { x << y } else { x >> y };
            return Ok(Value::Int(super::interp_numbers::wrap(shifted, ty)));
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
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
            unreachable!("the checker allows bit operators only on integers")
        }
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

/// The character with code point `n`, which a `char` always is.
pub(super) fn char_of(n: i128) -> Result<char, Stop> {
    (u32::try_from(n).ok().and_then(char::from_u32))
        .ok_or_else(|| Stop::Bug(format!("a char with code point {n}")))
}

/// `value`, of an operation on two constants, as compiled code has it:
/// LLVM folds such an operation, giving a NaN it makes the positive sign,
/// where x86 computing it at run time sets the sign bit. A NaN operand's
/// own NaN is kept.
fn folded(value: Value, x: &Value, y: &Value) -> Value {
    let nan = |v: &Value| matches!(v, Value::Float(f, _) if f.is_nan());
    match value {
        Value::Float(r, float) if r.is_nan() && !nan(x) && !nan(y) => Value::Float(f64::NAN, float),
        value => value,
    }
}
