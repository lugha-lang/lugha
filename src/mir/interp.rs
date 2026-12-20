//! Running MIR: one block at a time, calls on a stack of frames kept on
//! the heap and measured in bytes, so a program recursing deeply stops
//! with a stack overflow near where a compiled one does, instead of
//! overflowing the interpreter's own stack or memory.
//! Places and rvalues are evaluated in `interp_eval`.

use std::io::Write;
use std::rc::Rc;

use super::interp_eval::evaluate;
use super::interp_heap::{Heap, ObjRef};
use super::interp_input::Input;
use super::interp_place::{items, lend, read, read_place, take, write};
use super::interp_tasks::{Outcome, Sched};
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
    /// A `Weak`: its box's slot and generation, holding nothing.
    Weak(ObjRef),
}

/// A call in progress.
pub(super) struct Frame<'a> {
    pub body: &'a Body,
    pub locals: Vec<Value>,
    pub block: usize,
    /// Where the value of the call this frame is waiting on goes.
    waiting: Option<Local>,
    /// Where a panic in that call goes on unwinding in this frame.
    unwind: Option<super::BlockId>,
    /// The places that lent their values to that call's `mut` parameters,
    /// each with the parameter that gives it back.
    lent: Vec<(Place, Local)>,
}

/// Runs `main` from `program`, printing to `out`, and gives the exit code a
/// compiled program would have.
///
/// # Errors
///
/// [`Stop::Panic`] where a compiled program panics; [`Stop::TooLong`] when
/// the run takes too many steps; [`Stop::Bug`] when the MIR is wrong.
pub fn run(program: &super::Program, out: &mut dyn Write, input: Input) -> Result<i32, Stop> {
    let bodies = &program.bodies[..];
    let main = find(bodies, "main");
    let mut heap = Heap::with_tally(input.tally.clone());
    for table in &program.tables {
        (heap.tables).insert(table.name.clone(), Rc::new(table.clone()));
    }
    let args = super::interp_input::main_args(&mut heap, main, input.args);
    // The constants, in the order they are computed, then `main`.
    // A closure inside a constant shares its prefix but takes its
    // environment: a constant's body takes nothing.
    let mut starts: Vec<(&Body, Vec<Value>)> = (bodies.iter())
        .filter(|b| b.name.starts_with(CONST_PREFIX) && b.params == 0)
        .map(|b| (b, Vec::new()))
        .collect();
    starts.push((main, args));
    starts.reverse();
    let (first, args) = starts.pop().expect("`main` starts");
    let mut run = Run {
        bodies,
        out,
        heap,
        stack: vec![frame(first, args)],
        stack_bytes: first.frame_bytes,
        unwinding: None,
        sched: Sched::new(input.stdin),
    };
    let mut steps = 0u64;
    let mut flow = Ok(Flow::Next);
    loop {
        flow = match flow {
            Ok(Flow::Next) => {
                let top = run.stack.last().expect("a running task has a frame");
                steps += top.body.blocks[top.block].statements.len() as u64 + 1;
                if steps + run.heap.copied > MAX_STEPS {
                    return Err(Stop::TooLong);
                }
                run.block()
            }
            Ok(Flow::Pause) => run.switch(),
            Ok(Flow::Start) => {
                let (body, args) = starts.pop().expect("`main` comes after the constants");
                run.stack_bytes = body.frame_bytes;
                run.stack.push(frame(body, args));
                Ok(Flow::Next)
            }
            Ok(Flow::End(end)) => return end,
            Ok(Flow::Resume) => run.leave(),
            Ok(Flow::Cancel) => run.unwind(Unwinding::Cancel),
            Err(Stop::Panic(message)) => run.unwind(Unwinding::Panic(message)),
            Err(other) => return Err(other),
        };
    }
}

/// Why a task unwinds.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Unwinding {
    /// A panic, with its message.
    Panic(String),
    /// A cancellation: silent, and stopped at the scope that made it.
    Cancel,
}

/// How running a block ended.
pub(super) enum Flow {
    /// Go on with the top frame's block.
    Next,
    /// The run is over: `main` returned this exit code, or it stopped.
    End(Result<i32, Stop>),
    /// The running task waits, yields or has ended: another runs.
    Pause,
    /// The running task starts unwinding from here, cancelled.
    Cancel,
    /// A constant's value is kept: the next constant, or `main`, starts.
    Start,
    /// A cleanup block finished: unwinding goes on in the caller.
    Resume,
}

/// A run in progress: the running task's frames, and every task.
pub(super) struct Run<'a, 'o> {
    pub bodies: &'a [Body],
    out: &'o mut dyn Write,
    pub heap: Heap,
    pub stack: Vec<Frame<'a>>,
    pub stack_bytes: u64,
    /// Why the running task unwinds, if it does.
    pub unwinding: Option<Unwinding>,
    pub sched: Sched<'a>,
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
                Statement::Retain(place) => heap.retain_held(&read_place(top, heap, place)?)?,
                Statement::Release(place) => {
                    let value = take(top, heap, place)?;
                    heap.release_held(value)?;
                }
                Statement::ReleaseExcept(local, place) => {
                    let value = take(top, heap, &Place::local(*local))?;
                    heap.release_except(value, &place.projection)?;
                }
                Statement::Push(place, value) => {
                    let value = read(top, heap, value)?;
                    items(top, heap, place)?.push(value);
                }
                Statement::Set(place, value) => {
                    let value = read(top, heap, value)?;
                    heap.set_cell(&read_place(top, heap, place)?, value)?;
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
        // Every value is in a local here: a safe point to look for cycles.
        heap.maybe_collect()?;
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
                // Through an interface value: the body its table names,
                // and the value inside as `self`.
                let mut dynamic = None;
                for (i, arg) in args.iter().enumerate() {
                    let through = i == 0 && matches!(callee, Callee::Dynamic(_));
                    if through {
                        let receiver = read(top, heap, arg)?;
                        dynamic = Some(super::interp_interfaces::inside(heap, &receiver)?);
                    }
                    values.push(match arg {
                        super::Operand::Place(place) if mutable.contains(&(i as u32)) => {
                            let place = match through {
                                true => place.project(super::Projection::Inside(super::Ty::Unit)),
                                false => place.clone(),
                            };
                            top.lent.push((place.clone(), Local(i as u32 + 1)));
                            lend(top, heap, &place)?
                        }
                        _ if through => dynamic.as_ref().expect("read just above").1.clone(),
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
                    Callee::Dynamic(method) => {
                        let (table, _) = dynamic.expect("a dynamic call has a receiver");
                        Some(super::interp_interfaces::method(&table, method)?)
                    }
                    _ => None,
                };
                match callee {
                    Callee::Value(_) | Callee::Fn(_) | Callee::Own { .. } | Callee::Dynamic(_) => {
                        let key = match (callee, &key) {
                            (Callee::Fn(key) | Callee::Own { name: key, .. }, _) => key.as_str(),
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
                    Callee::Runtime(op, _) => return self.runtime(op, args, *dest, *next, false),
                    // A program calling C needs the system: never run.
                    Callee::Extern { key, .. } => {
                        return Err(Stop::Bug(format!("a call of C's `{key}` interpreted")));
                    }
                    Callee::Print { newline, stderr } => {
                        let value = args.last().expect("a print call has its value");
                        // Stderr isn't compared, as a compiled program's isn't.
                        let out: &mut dyn Write = if *stderr {
                            &mut std::io::sink()
                        } else {
                            self.out
                        };
                        print(out, heap, value, *newline)?;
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
            Terminator::Tick { next } => return self.tick(*next),
            Terminator::Catch { scope, next } => return self.catch(*scope, *next),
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
                    None if self.sched.tasks[self.sched.current].actor.is_some() => {
                        return self.actor_returned(&done, value);
                    }
                    // A spawned task's call returned.
                    None if self.sched.current != 0 => {
                        return self.task_done(Outcome::Returned(value));
                    }
                    // A constant's body: its value is kept for the run.
                    None if let Some(key) = done.body.name.strip_prefix(CONST_PREFIX) => {
                        self.heap.globals.insert(key.to_string(), value);
                        return Ok(Flow::Start);
                    }
                    None => {
                        // A process's exit status is the low byte of what `main` returns.
                        let code = match value {
                            Value::Int(code) => (code & 0xff) as i32,
                            _ => 0,
                        };
                        return self.main_done(Ok(code));
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// The running task starts unwinding from the top frame's block. A
    /// panic while it unwinds ends the program at once, as a compiled
    /// one's second panic does.
    fn unwind(&mut self, why: Unwinding) -> Result<Flow, Stop> {
        self.set_aside_for_cut_off(&why);
        if let Some(first) = self.unwinding.take() {
            let message = match first {
                Unwinding::Panic(message) => message,
                Unwinding::Cancel => message_of(why),
            };
            return Ok(Flow::End(Err(Stop::Panic(message))));
        }
        self.unwinding = Some(why);
        let top = self.stack.last_mut().expect("the unwinding frame is live");
        match top.body.blocks[top.block].unwind {
            Some(cleanup) => {
                top.block = cleanup.0 as usize;
                Ok(Flow::Next)
            }
            None => self.leave(),
        }
    }

    /// Leaves the top frame while unwinding and goes on in the first caller
    /// whose call has an unwind block. Past a spawned task's first frame,
    /// the task has ended; past `main`'s, the run ends with the panic,
    /// once nothing is left live.
    fn leave(&mut self) -> Result<Flow, Stop> {
        loop {
            let done = self.stack.pop().expect("a frame unwinds only while live");
            self.stack_bytes -= done.body.frame_bytes;
            let Some(caller) = self.stack.last_mut() else {
                let why = self.unwinding.take().unwrap_or(Unwinding::Cancel);
                self.actor_unwound(&done);
                if self.sched.current != 0 {
                    return self.task_done(match why {
                        Unwinding::Panic(message) => Outcome::Panicked(message),
                        Unwinding::Cancel => Outcome::Cancelled,
                    });
                }
                return self.main_done(Err(Stop::Panic(message_of(why))));
            };
            caller.waiting = None;
            // What a `mut` parameter held when the panic left goes back:
            // the caller's cleanup and `defer`s see the call's changes.
            give_back(caller, &mut self.heap, &done)?;
            if let Some(cleanup) = caller.unwind.take() {
                caller.block = cleanup.0 as usize;
                return Ok(Flow::Next);
            }
        }
    }

    /// The end of the run: every object must have been let go of.
    pub(super) fn finish(&mut self) -> Result<(), Stop> {
        for (_, value) in std::mem::take(&mut self.heap.globals) {
            self.heap.release(value)?;
        }
        self.heap.collect()?;
        match self.heap.live() {
            0 => Ok(()),
            n => Err(Stop::Bug(format!("{n} objects leaked"))),
        }
    }
}

/// A panic's message; a cancellation has none.
fn message_of(why: Unwinding) -> String {
    match why {
        Unwinding::Panic(message) => message,
        Unwinding::Cancel => String::new(),
    }
}

/// The body named `key`; lowering lowers every function a body calls.
pub(super) fn find<'a>(bodies: &'a [Body], key: &str) -> &'a Body {
    bodies
        .iter()
        .find(|b| b.name == key)
        .expect("lowering lowers every function a body calls")
}

/// A new frame for `body`, its parameters set to `args`.
pub(super) fn frame(body: &Body, args: Vec<Value>) -> Frame<'_> {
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
