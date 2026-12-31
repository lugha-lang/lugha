//! Places in the interpreter: reading a value through fields, elements and
//! payloads, and writing one, which first copies each array or box on the
//! way that something else still holds, as copy on write does. An index
//! out of bounds panics, as compiled code does.

use std::rc::Rc;

use super::interp::{Frame, Stop, Value};
use super::interp_heap::{Contents, Heap, ObjRef};
use super::{Const, Operand, Place, Projection};

/// An operand's value: a copy of a place's bits, or a local's value moved
/// out of it.
pub(super) fn read(frame: &mut Frame, heap: &Heap, operand: &Operand) -> Result<Value, Stop> {
    match operand {
        Operand::Place(place) => read_place(frame, heap, place),
        Operand::Move(local) => {
            let value = std::mem::replace(&mut frame.locals[local.0 as usize], Value::Unset);
            match value {
                Value::Unset => Err(Stop::Bug(format!(
                    "_{} moved when it holds nothing",
                    local.0
                ))),
                value => Ok(value),
            }
        }
        Operand::Const(c) => Ok(match c {
            Const::Int(n, _) => Value::Int(*n),
            Const::Char(c) => Value::Int(u32::from(*c).into()),
            Const::Bool(b) => Value::Bool(*b),
            Const::Unit => Value::Unit,
            Const::Str(s) => Value::Str(Rc::from(s.as_str())),
            Const::Float(x, ty) => Value::Float(*x, *ty),
            Const::Fn(name) => Value::Fun(Rc::from(name.as_str()), None),
            // A program holding C's pointers needs the system: never run.
            Const::Null => return Err(Stop::Bug("C's NULL interpreted".into())),
        }),
    }
}

/// A copy of what `place` holds: no holder is added.
pub(super) fn read_place(frame: &Frame, heap: &Heap, place: &Place) -> Result<Value, Stop> {
    let mut value = &frame.locals[place.local.0 as usize];
    for step in &place.projection {
        value = match (step, value) {
            (Projection::Field { index, .. }, Value::Parts(parts)) => &parts[*index as usize],
            (Projection::Index(at, ..), Value::Obj(r)) => match heap.get(*r)? {
                Contents::Items(items) => {
                    let i = in_bounds(&frame.locals[at.0 as usize], items.len())?;
                    &items[i]
                }
                // A string's byte, the last step: nothing projects into a `u8`.
                Contents::Text(text) => return byte(frame, text, *at),
                _ => return Err(bug(step, value)),
            },
            (Projection::Index(at, ..), Value::Str(text)) => return byte(frame, text, *at),
            (Projection::Capture { index, .. }, Value::Obj(r)) => match heap.get(*r)? {
                Contents::Items(items) => &items[*index as usize],
                _ => return Err(bug(step, value)),
            },
            (Projection::Payload { index, boxed, .. }, Value::Variant(_, payloads)) => {
                let payload = &payloads[*index as usize];
                match (boxed, payload) {
                    (false, _) => payload,
                    (true, Value::Obj(r)) => match heap.get(*r)? {
                        Contents::Boxed(inner) => inner,
                        _ => return Err(bug(step, payload)),
                    },
                    (true, other) => return Err(bug(step, other)),
                }
            }
            (Projection::Inside(_), Value::Obj(r)) => match heap.get(*r)? {
                Contents::Iface(_, inner) => inner,
                _ => return Err(bug(step, value)),
            },
            (step, other) => return Err(bug(step, other)),
        };
    }
    match value {
        Value::Unset => Err(Stop::Bug(format!(
            "_{} read when it holds nothing, in `{}`",
            place.local.0, frame.body.name
        ))),
        value => Ok(value.clone()),
    }
}

/// Byte `at` of `text`, bounds-checked.
fn byte(frame: &Frame, text: &str, at: super::Local) -> Result<Value, Stop> {
    let i = in_bounds(&frame.locals[at.0 as usize], text.len())?;
    Ok(Value::Int(i128::from(text.as_bytes()[i])))
}

/// Stores `value` into `place`; what it held before is gone without a
/// release, which the MIR placed before.
pub(super) fn write(
    frame: &mut Frame,
    heap: &mut Heap,
    place: &Place,
    value: Value,
) -> Result<(), Stop> {
    *slot(frame, heap, place)? = value;
    Ok(())
}

/// What `place` holds, lent to a call's `mut` parameter: each array and
/// box on the way is made the caller's own first, so what the call
/// changes is never seen through another holder.
pub(super) fn lend(frame: &mut Frame, heap: &mut Heap, place: &Place) -> Result<Value, Stop> {
    Ok(slot(frame, heap, place)?.clone())
}

/// What `place` holds, taken out: the place holds nothing after.
pub(super) fn take(frame: &mut Frame, heap: &mut Heap, place: &Place) -> Result<Value, Stop> {
    let value = std::mem::replace(slot(frame, heap, place)?, Value::Unset);
    match value {
        Value::Unset => Err(Stop::Bug(format!(
            "_{} released when it holds nothing",
            place.local.0
        ))),
        value => Ok(value),
    }
}

/// The elements of the array at `place`, made the writer's own first.
pub(super) fn items<'a>(
    frame: &'a mut Frame,
    heap: &'a mut Heap,
    place: &Place,
) -> Result<&'a mut Vec<Value>, Stop> {
    let r = match slot(frame, heap, place)? {
        Value::Obj(r) => *r,
        other => return Err(Stop::Bug(format!("an array expected, not {other:?}"))),
    };
    let own = heap.unique(r)?;
    *slot(frame, heap, place)? = Value::Obj(own);
    match heap.get_mut(own)? {
        Contents::Items(items) => Ok(items),
        other => Err(Stop::Bug(format!("an array expected, not {other:?}"))),
    }
}

/// Where a write's path starts: a local, or an object entered on the way.
#[derive(Clone, Copy)]
enum Root {
    Local(usize),
    Obj(ObjRef),
}

/// One step inside a root.
#[derive(Clone, Copy)]
enum Step {
    Field(usize),
    Payload(usize),
    /// An array's element.
    Element(usize),
    /// What a box holds.
    Inner,
}

/// The value `place` names, to change: each array or box entered on the
/// way is first made the writer's own.
fn slot<'a>(
    frame: &'a mut Frame,
    heap: &'a mut Heap,
    place: &Place,
) -> Result<&'a mut Value, Stop> {
    let mut root = Root::Local(place.local.0 as usize);
    let mut path = Vec::new();
    for step in &place.projection {
        match step {
            Projection::Field { index, .. } => path.push(Step::Field(*index as usize)),
            Projection::Payload { index, boxed, .. } => {
                path.push(Step::Payload(*index as usize));
                if *boxed {
                    root = Root::Obj(enter(frame, heap, root, &path)?);
                    path = vec![Step::Inner];
                }
            }
            Projection::Index(at, ..) => {
                let r = enter(frame, heap, root, &path)?;
                let len = match heap.get(r)? {
                    Contents::Items(items) => items.len(),
                    other => return Err(Stop::Bug(format!("a write into {other:?}"))),
                };
                let i = in_bounds(&frame.locals[at.0 as usize], len)?;
                root = Root::Obj(r);
                path = vec![Step::Element(i)];
            }
            // The checker rejects a change to a captured name.
            Projection::Capture { .. } => return Err(Stop::Bug("a write into a capture".into())),
            // A box with other holders is copied first: copy on write.
            Projection::Inside(_) => {
                root = Root::Obj(enter(frame, heap, root, &path)?);
                path = vec![Step::Inner];
            }
        }
    }
    at(frame, heap, root, &path)
}

/// The object the value at `root` and `path` refers to, made unique, the
/// value pointed at the copy if one was made.
fn enter(frame: &mut Frame, heap: &mut Heap, root: Root, path: &[Step]) -> Result<ObjRef, Stop> {
    let r = match at(frame, heap, root, path)? {
        Value::Obj(r) => *r,
        other => return Err(Stop::Bug(format!("an object expected, not {other:?}"))),
    };
    let own = heap.unique(r)?;
    *at(frame, heap, root, path)? = Value::Obj(own);
    Ok(own)
}

/// The value at `root` and `path`.
fn at<'a>(
    frame: &'a mut Frame,
    heap: &'a mut Heap,
    root: Root,
    path: &[Step],
) -> Result<&'a mut Value, Stop> {
    let (mut value, rest) = match root {
        Root::Local(i) => (&mut frame.locals[i], path),
        Root::Obj(r) => match (heap.get_mut(r)?, path.split_first()) {
            (Contents::Items(items), Some((Step::Element(i), rest))) => (&mut items[*i], rest),
            (Contents::Boxed(inner) | Contents::Iface(_, inner), Some((Step::Inner, rest))) => {
                (inner, rest)
            }
            _ => return Err(Stop::Bug("a path that doesn't fit its object".into())),
        },
    };
    for step in rest {
        value = match (step, value) {
            (Step::Field(i), Value::Parts(parts))
            | (Step::Payload(i), Value::Variant(_, parts)) => &mut parts[*i],
            _ => return Err(Stop::Bug("a path that doesn't fit its value".into())),
        };
    }
    Ok(value)
}

/// `index` as a position in something `len` long, or the panic compiled
/// code gives.
fn in_bounds(index: &Value, len: usize) -> Result<usize, Stop> {
    match index {
        Value::Int(i) if *i >= 0 && (*i as u128) < len as u128 => Ok(*i as usize),
        Value::Int(_) => Err(Stop::Panic("index out of bounds".to_string())),
        other => Err(Stop::Bug(format!(
            "an index that isn't an integer: {other:?}"
        ))),
    }
}

/// A projection that doesn't fit the value it walks into.
fn bug(step: &Projection, value: &Value) -> Stop {
    Stop::Bug(format!("{step:?} into {value:?}"))
}
