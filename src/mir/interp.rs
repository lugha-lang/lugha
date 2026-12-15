//! Running MIR: one block at a time, calls on a stack of frames kept on
//! the heap and measured in bytes, so a program recursing deeply stops
//! with a stack overflow near where a compiled one does, instead of
//! overflowing the interpreter's own stack or memory.
//! Places and rvalues are evaluated in `interp_eval`.

use std::io::Write;
use std::rc::Rc;

use super::interp_eval::evaluate;
use super::interp_heap::{Heap, ObjRef};
use super::interp_place::{items, lend, read, read_place, take, write};
use super::lower_consts::CONST_PREFIX;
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
    /// A function value: its body, and a closure's captures, an object
    /// holding them as an array holds its items.
    Fun(Rc<str>, Option<ObjRef>),
}

/// A call in progress.
pub(super) struct Frame<'a> {
    pub body: &'a Body,
    pub locals: Vec<Value>,
    block: usize,
    /// Where the value of the call this frame is waiting on goes.
    waiting: Option<Local>,
    /// Where a panic in that call goes on unwinding in this frame.
    unwind: Option<super::BlockId>,
    /// The places that lent their values to that call's `mut` parameters,
    /// each with the parameter that gives it back.
    lent: Vec<(Place, Local)>,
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
    // The constants, in the order they are computed, then `main`.
    let mut starts: Vec<(&Body, Vec<Value>)> = (bodies.iter())
        .filter(|b| b.name.starts_with(CONST_PREFIX))
        .map(|b| (b, Vec::new()))
        .collect();
    starts.push((main, args));
    starts.reverse();
    let (first, args) = starts.pop().expect("`main` starts");
    let mut run = Run {
        bodies,
        out,
        heap: Heap::default(),
        stack: vec![frame(first, args)],
        stack_bytes: first.frame_bytes,
        panicking: None,
    };
    let mut steps = 0u64;
    loop {
        let top = run
            .stack
            .last()
            .expect("main's frame is there until it ends");
        steps += top.body.blocks[top.block].statements.len() as u64 + 1;
        if steps + run.heap.copied > MAX_STEPS {
            return Err(Stop::TooLong);
        }
        match run.block() {
            Ok(Flow::Next) => {}
            Ok(Flow::Start) => {
                let (body, args) = starts.pop().expect("`main` comes after the constants");
                run.stack_bytes = body.frame_bytes;
                run.stack.push(frame(body, args));
            }
            Ok(Flow::Exit(code)) => return run.finish().map(|()| code),
            Ok(Flow::Resume) => {
                if let Some(stop) = run.leave() {
                    return stop;
                }
            }
            Err(Stop::Panic(message)) => {
                // A panic while unwinding ends the program at once, as a
                // compiled one's second panic does.
                if let Some(first) = run.panicking.take() {
                    return Err(Stop::Panic(first));
                }
                run.panicking = Some(message);
                let top = run.stack.last_mut().expect("the panicking frame is live");
                match top.body.blocks[top.block].unwind {
                    Some(cleanup) => top.block = cleanup.0 as usize,
                    None => {
                        if let Some(stop) = run.leave() {
                            return stop;
                        }
                    }
                }
            }
            Err(other) => return Err(other),
        }
    }
}

/// How running a block ended.
enum Flow {
    /// Go on with the top frame's block.
    Next,
    /// `main` returned this exit code.
    Exit(i32),
    /// A constant's value is kept: the next constant, or `main`, starts.
    Start,
    /// A cleanup block finished: unwinding goes on in the caller.
    Resume,
}

/// A run in progress.
struct Run<'a, 'o> {
    bodies: &'a [Body],
    out: &'o mut dyn Write,
    heap: Heap,
    stack: Vec<Frame<'a>>,
    stack_bytes: u64,
    /// The message of the panic being unwound, if any.
    panicking: Option<String>,
}

impl<'a> Run<'a, '_> {
    /// Runs the top frame's block: its statements, then its terminator.
    fn block(&mut self) -> Result<Flow, Stop> {
        let heap = &mut self.heap;
        let top = self.stack.last_mut().expect("a frame runs while live");
        let body: &'a Body = top.body;
        let block = &body.blocks[top.block];
        for statement in &block.statements {
            match statement {
                Statement::Assign(place, rvalue) => {
                    let value = evaluate(top, heap, rvalue)?;
                    write(top, heap, place, value)?;
                }
                Statement::Retain(place) => heap.retain(&read_place(top, heap, place)?)?,
                Statement::Release(place) => {
                    let value = take(top, heap, place)?;
                    heap.release(value)?;
                }
                Statement::Push(place, value) => {
                    let value = read(top, heap, value)?;
                    items(top, heap, place)?.push(value);
                }
                Statement::Swap(a, b) => {
                    let first = lend(top, heap, a)?;
                    let second = lend(top, heap, b)?;
                    write(top, heap, a, second)?;
                    write(top, heap, b, first)?;
                }
                Statement::Clear(place) => {
                    for item in std::mem::take(items(top, heap, place)?) {
                        heap.release(item)?;
                    }
                }
            }
        }
        match &block.terminator {
            Terminator::Goto(b) => top.block = b.0 as usize,
            Terminator::Branch { cond, then, else_ } => {
                top.block = match read(top, heap, cond)? {
                    Value::Bool(true) => then.0 as usize,
                    _ => else_.0 as usize,
                };
            }
            Terminator::SwitchVariant {
                place,
                targets,
                otherwise,
            } => {
                let Value::Variant(index, _) = read_place(top, heap, place)? else {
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
                mutable,
            } => {
                let mut values = Vec::with_capacity(args.len());
                for (i, arg) in args.iter().enumerate() {
                    values.push(match arg {
                        super::Operand::Place(place) if mutable.contains(&(i as u32)) => {
                            top.lent.push((place.clone(), Local(i as u32 + 1)));
                            lend(top, heap, place)?
                        }
                        _ => read(top, heap, arg)?,
                    });
                }
                let mut args = values;
                // A function value: its code, its environment first, a
                // named function's none.
                let key = match callee {
                    Callee::Value(place) => match read_place(top, heap, place)? {
                        Value::Fun(name, env) => {
                            args.insert(0, env.map_or(Value::Unit, Value::Obj));
                            Some(name)
                        }
                        other => return Err(Stop::Bug(format!("a call of {other:?}"))),
                    },
                    _ => None,
                };
                match callee {
                    Callee::Value(_) | Callee::Fn(_) => {
                        let key = match (callee, &key) {
                            (Callee::Fn(key), _) => key.as_str(),
                            (_, Some(name)) => name,
                            _ => unreachable!("a value's key was read above"),
                        };
                        let callee = find(self.bodies, key);
                        if self.stack_bytes + callee.frame_bytes > STACK_BYTES {
                            return Err(Stop::Panic("stack overflow".to_string()));
                        }
                        self.stack_bytes += callee.frame_bytes;
                        top.waiting = Some(*dest);
                        top.unwind = block.unwind;
                        top.block = next.0 as usize;
                        self.stack.push(frame(callee, args));
                    }
                    Callee::Print { newline } => {
                        print(self.out, heap, &args[1], *newline)?;
                        write(top, heap, &Place::local(*dest), Value::Unit)?;
                        top.block = next.0 as usize;
                    }
                }
            }
            Terminator::Panic(message) => {
                let message = read(top, heap, message)?;
                return Err(Stop::Panic(heap.text(&message)?.to_string()));
            }
            Terminator::Resume => return Ok(Flow::Resume),
            Terminator::Unreachable => {
                return Err(Stop::Bug(format!("`{}` reached `unreachable`", body.name)));
            }
            Terminator::Return => {
                let done = self.stack.pop().expect("a frame returns only while live");
                self.stack_bytes -= done.body.frame_bytes;
                // A compiled frame's slots go with it: the MIR let go of
                // every owned value before `return`.
                let value = done.locals[0].clone();
                match self.stack.last_mut() {
                    Some(caller) => {
                        give_back(caller, &mut self.heap, &done)?;
                        let dest = caller.waiting.take().expect("a caller waits on its call");
                        caller.unwind = None;
                        caller.locals[dest.0 as usize] = value;
                    }
                    // A constant's body: its value is kept for the run.
                    None if let Some(key) = done.body.name.strip_prefix(CONST_PREFIX) => {
                        self.heap.globals.insert(key.to_string(), value);
                        return Ok(Flow::Start);
                    }
                    None => {
                        return Ok(Flow::Exit(match value {
                            // A process's exit status is the low byte of what `main` returns.
                            Value::Int(code) => (code & 0xff) as i32,
                            _ => 0,
                        }));
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// Leaves the top frame while unwinding and goes on in the first caller
    /// whose call has an unwind block; past `main`, the run ends with the
    /// panic, once nothing is left live.
    fn leave(&mut self) -> Option<Result<i32, Stop>> {
        loop {
            let done = self.stack.pop().expect("a frame unwinds only while live");
            self.stack_bytes -= done.body.frame_bytes;
            let Some(caller) = self.stack.last_mut() else {
                let message = self.panicking.take().unwrap_or_default();
                return Some(self.finish().and(Err(Stop::Panic(message))));
            };
            caller.waiting = None;
            // What a `mut` parameter held when the panic left goes back:
            // the caller's cleanup and `defer`s see the call's changes.
            if let Err(stop) = give_back(caller, &mut self.heap, &done) {
                return Some(Err(stop));
            }
            if let Some(cleanup) = caller.unwind.take() {
                caller.block = cleanup.0 as usize;
                return None;
            }
        }
    }

    /// The end of the run: every object must have been let go of.
    fn finish(&mut self) -> Result<(), Stop> {
        for (_, value) in std::mem::take(&mut self.heap.globals) {
            self.heap.release(value)?;
        }
        match self.heap.live() {
            0 => Ok(()),
            n => Err(Stop::Bug(format!("{n} objects leaked"))),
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
        unwind: None,
        lent: Vec::new(),
    }
}

/// Writes each `mut` parameter of the call `done` made back into the
/// caller's place that lent it. The place's old value went to the call,
/// so nothing is released.
fn give_back(caller: &mut Frame, heap: &mut Heap, done: &Frame) -> Result<(), Stop> {
    for (place, param) in std::mem::take(&mut caller.lent) {
        write(caller, heap, &place, done.locals[param.0 as usize].clone())?;
    }
    Ok(())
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
