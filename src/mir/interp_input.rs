//! What a program is given in the interpreter: its arguments, which
//! `main` may take as a `string[]`, and its standard input, which a
//! `Console` reads as the runtime does: a line without its `\n` (and a
//! `\r` before it), numbered from 1, an error for one that isn't UTF-8,
//! and everything left as bytes.

use std::rc::Rc;

use super::interp::{Run, Value};
use super::interp_heap::{Contents, Heap};
use super::{Body, Ty};

/// What a run is given: its arguments, the program's path first, and its
/// standard input; and, when it is wanted, where to keep the run's counts.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
    pub tally: Option<Rc<std::cell::Cell<Counts>>>,
}

/// How many objects a run's `retain` and `release` statements touched:
/// what compiled code pays the runtime to keep counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub retains: u64,
    pub releases: u64,
}

/// Standard input, and how far it has been read.
pub(super) struct Stdin {
    bytes: Vec<u8>,
    at: usize,
    /// How many lines `read_line` has read.
    lines: u64,
}

impl Stdin {
    pub(super) fn new(bytes: Vec<u8>) -> Self {
        Stdin {
            bytes,
            at: 0,
            lines: 0,
        }
    }
}

/// `Result`'s and `Option`'s variants.
const OK: u32 = 0;
const ERR: u32 = 1;
const NONE: u32 = 0;
const SOME: u32 = 1;

/// What `main` is handed, by its parameters' types: a `Console`, the root
/// scope (scope 0), or the arguments, kept for the run as a constant's
/// value is, and let go of at its end.
pub(super) fn main_args(heap: &mut Heap, main: &Body, args: Vec<String>) -> Vec<Value> {
    let mut args = Some(args);
    (1..=main.params as usize)
        .map(|i| match &main.locals[i].ty {
            Ty::Scope => Value::Int(0),
            Ty::Array(_) => {
                let words = args.take().unwrap_or_default();
                let items = (words.into_iter())
                    .map(|w| heap.alloc(Contents::Text(Rc::from(w))))
                    .collect();
                let array = heap.alloc(Contents::Items(items));
                heap.globals.insert("$args".into(), array.clone());
                array
            }
            _ => Value::Console,
        })
        .collect()
}

impl Run<'_, '_> {
    /// The next line of stdin (`line`), or all of it that is left.
    pub(super) fn read_stdin(&mut self, line: bool) -> Value {
        let stdin = &mut self.sched.stdin;
        let rest = &stdin.bytes[stdin.at..];
        if !line {
            stdin.at = stdin.bytes.len();
            let items = rest.iter().map(|b| Value::Int(i128::from(*b))).collect();
            let bytes = self.heap.alloc(Contents::Items(items));
            return Value::Variant(OK, vec![bytes]);
        }
        if rest.is_empty() {
            return Value::Variant(OK, vec![Value::Variant(NONE, Vec::new())]);
        }
        let end = rest.iter().position(|&b| b == b'\n');
        stdin.at += end.map_or(rest.len(), |n| n + 1);
        let mut text = &rest[..end.unwrap_or(rest.len())];
        if let [head @ .., b'\r'] = text {
            text = head;
        }
        stdin.lines += 1;
        match std::str::from_utf8(text) {
            Ok(text) => {
                let text = self.heap.alloc(Contents::Text(Rc::from(text)));
                Value::Variant(OK, vec![Value::Variant(SOME, vec![text])])
            }
            Err(_) => {
                let why = format!("line {} is not valid UTF-8", stdin.lines);
                Value::Variant(ERR, vec![self.heap.alloc(Contents::Text(Rc::from(why)))])
            }
        }
    }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
