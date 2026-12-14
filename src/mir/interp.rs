//! Running MIR: one block at a time, calls on a stack of frames kept on
//! the heap and measured in bytes, so a program recursing deeply stops
//! with a stack overflow near where a compiled one does, instead of
//! overflowing the interpreter's own stack or memory.
//! Places and rvalues are evaluated in `interp_eval`.

use std::io::Write;
use std::rc::Rc;

use super::interp_eval::evaluate;
use super::interp_heap::{Heap, ObjRef};
use super::interp_place::{read, read_place, take, write};
use super::{Body, Callee, Local, Place, Statement, Terminator};

/// A task's stack on a 64-bit machine: live frames past this overflow it.
const STACK_BYTES: u64 = 8 * 1024 * 1024;

/// How many statements and terminators a run may take before it is given
/// up as too long for an interpreter.
const MAX_STEPS: u64 = 20_000_000;

/// Why a run ended without `main` returning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The program panicked: a compiled one exits with 101.
    Panic(String),
    /// It ran longer than the interpreter allows.
    TooLong,
    /// The MIR broke its own rules (an `unreachable` reached): a bug in
    /// lughac.
    Bug(String),
}

/// A value held by a local.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Unset,
    Int(i128),
    Bool(bool),
    /// A float of the given type; an `f32` is kept rounded to `f32`.
    Float(f64, super::FloatTy),
    Unit,
    /// A string constant: never counted, as compiled code's constants are
    /// immortal.
    Str(Rc<str>),
    Console,
    /// A struct's fields or a tuple's elements, in order, held inline.
    Parts(Vec<Value>),
    /// An enum's variant by index, with its payloads held inline (a slot
    /// leading back to the enum holds its box).
    Variant(u32, Vec<Value>),
    /// A counted object: an array, a string made while running, a box.
    Obj(ObjRef),
}

/// A call in progress.
pub(super) struct Frame<'a> {
    pub body: &'a Body,
    pub locals: Vec<Value>,
    block: usize,
    /// Where the value of the call this frame is waiting on goes.
    waiting: Option<Local>,
}

/// Runs `main` from `bodies`, printing to `out`, and gives the exit code a
/// compiled program would have.
///
/// # Errors
///
/// [`Stop::Panic`] where a compiled program panics; [`Stop::TooLong`] when
/// the run takes too many steps; [`Stop::Bug`] when the MIR is wrong.
pub fn run(bodies: &[Body], out: &mut dyn Write) -> Result<i32, Stop> {
    let main = find(bodies, "main");
    let mut args = Vec::new();
    if main.params == 1 {
        args.push(Value::Console);
    }
    let mut heap = Heap::default();
    let mut stack = vec![frame(main, args)];
    let mut stack_bytes = main.frame_bytes;
    let mut steps = 0u64;
    loop {
        let top = stack
            .last_mut()
            .expect("main's frame is there until it returns");
        let body: &Body = top.body;
        let block = &body.blocks[top.block];
        steps += block.statements.len() as u64 + 1;
        if steps > MAX_STEPS {
            return Err(Stop::TooLong);
        }
        for statement in &block.statements {
            match statement {
                Statement::Assign(place, rvalue) => {
                    let value = evaluate(top, &mut heap, rvalue)?;
                    write(top, &mut heap, place, value)?;
                }
                Statement::Retain(place) => heap.retain(&read_place(top, &heap, place)?)?,
                Statement::Release(place) => {
                    let value = take(top, &mut heap, place)?;
                    heap.release(value)?;
                }
            }
        }
        match &block.terminator {
            Terminator::Goto(b) => top.block = b.0 as usize,
            Terminator::Branch { cond, then, else_ } => {
                top.block = match read(top, &heap, cond)? {
                    Value::Bool(true) => then.0 as usize,
                    _ => else_.0 as usize,
                };
            }
            Terminator::SwitchVariant {
                place,
                targets,
                otherwise,
            } => {
                let Value::Variant(index, _) = read_place(top, &heap, place)? else {
                    return Err(Stop::Bug("a variant switch on a non-enum".into()));
                };
                top.block = targets
                    .iter()
                    .find(|(i, _, _)| *i == index)
                    .map_or(otherwise.0, |(_, _, b)| b.0) as usize;
            }
            Terminator::Call {
                callee,
                args,
                dest,
                next,
            } => {
                let args: Vec<Value> = args
                    .iter()
                    .map(|a| read(top, &heap, a))
                    .collect::<Result<_, _>>()?;
                top.block = next.0 as usize;
                match callee {
                    Callee::Print { newline } => {
                        print(out, &heap, &args[1], *newline)?;
                        write(top, &mut heap, &Place::local(*dest), Value::Unit)?;
                    }
                    Callee::Fn(key) => {
                        top.waiting = Some(*dest);
                        let callee = find(bodies, key);
                        stack_bytes += callee.frame_bytes;
                        if stack_bytes > STACK_BYTES {
                            return Err(Stop::Panic("stack overflow".to_string()));
                        }
                        stack.push(frame(callee, args));
                    }
                }
            }
            Terminator::Unreachable => {
                return Err(Stop::Bug(format!("`{}` reached `unreachable`", body.name)));
            }
            Terminator::Return => {
                let done = stack.pop().expect("a frame returns only while live");
                stack_bytes -= done.body.frame_bytes;
                let value = done.locals[0].clone();
                // A compiled frame's slots go with it: the MIR let go of
                // every owned value before `return`.
                match stack.last_mut() {
                    Some(caller) => {
                        let dest = caller.waiting.take().expect("a caller waits on its call");
                        caller.locals[dest.0 as usize] = value;
                    }
                    None => {
                        if heap.live() > 0 {
                            return Err(Stop::Bug(format!("{} objects leaked", heap.live())));
                        }
                        return Ok(match value {
                            // A process's exit status is the low byte of what `main` returns.
                            Value::Int(code) => (code & 0xff) as i32,
                            _ => 0,
                        });
                    }
                }
            }
        }
    }
}

/// The body named `key`; lowering lowers every function a body calls.
fn find<'a>(bodies: &'a [Body], key: &str) -> &'a Body {
    bodies
        .iter()
        .find(|b| b.name == key)
        .expect("lowering lowers every function a body calls")
}

/// A new frame for `body`, its parameters set to `args`.
fn frame(body: &Body, args: Vec<Value>) -> Frame<'_> {
    let mut locals = vec![Value::Unset; body.locals.len()];
    for (i, arg) in args.into_iter().enumerate() {
        locals[i + 1] = arg;
    }
    Frame {
        body,
        locals,
        block: 0,
        waiting: None,
    }
}

/// Prints `value` as `Display` shows it.
fn print(out: &mut dyn Write, heap: &Heap, value: &Value, newline: bool) -> Result<(), Stop> {
    let text = match value {
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Str(_) | Value::Obj(_) => heap.text(value)?.to_string(),
        Value::Float(x, ty) => super::interp_text::float_text(*x, *ty),
        other => unreachable!("lowering prints only numbers, bools and strings, not {other:?}"),
    };
    // The output is the tests' buffer: a failed write shows as a mismatch.
    let _ = if newline {
        writeln!(out, "{text}")
    } else {
        write!(out, "{text}")
    };
    Ok(())
}

#[cfg(test)]
#[path = "interp_tests.rs"]
mod tests;
