//! Interpreting a program's MIR, for the test that compares it with the
//! compiled program.

use std::path::Path;

use super::pipeline;
use crate::mir::{self, Stop};
use crate::modules::fetch::Mode;

/// What interpreting a program's MIR gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interpreted {
    /// It ran to the end: what it printed, and its exit code (101 for a panic).
    Ran { stdout: Vec<u8>, code: i32 },
    /// It ran longer than the interpreter allows.
    TooLong,
    /// It uses something the MIR can't lower yet: what.
    Unsupported(String),
    /// It lowers, but would reach the system, which the interpreter never
    /// does: what reaches it. Nothing of it ran.
    NeedsSystem(String),
    /// It doesn't load or type-check.
    Rejected,
    /// Lowering broke one of the MIR's rules, or running found it broken:
    /// a bug in lughac.
    Broken(String),
}

/// Checks `path` (fetching nothing), lowers it to MIR and interprets it,
/// with no arguments and an empty stdin.
pub fn interpret(path: &Path) -> Interpreted {
    interpret_with(path, mir::Input::default())
}

/// `interpret`, the program given `input`: its arguments, its own path
/// first, and its stdin.
pub fn interpret_with(path: &Path, input: mir::Input) -> Interpreted {
    interpret_counting(path, input).0
}

/// [`interpret_with`], and how many objects its `retain` and `release`
/// statements touched (none unless it ran).
pub fn interpret_counting(path: &Path, mut input: mir::Input) -> (Interpreted, mir::Counts) {
    let tally = std::rc::Rc::new(std::cell::Cell::new(mir::Counts::default()));
    input.tally = Some(tally.clone());
    let interpreted = interpret_inner(path, input);
    (interpreted, tally.get())
}

/// [`interpret_with`]'s work.
fn interpret_inner(path: &Path, input: mir::Input) -> Interpreted {
    let mode = Mode {
        offline: true,
        update: false,
    };
    let Ok(front) = pipeline::front(path, mode) else {
        return Interpreted::Rejected;
    };
    let units = pipeline::units(&front.modules);
    let bodies = match mir::lower(&units, pipeline::checked(&front), &front.modules) {
        Ok(bodies) => bodies,
        Err(e) => return Interpreted::Unsupported(e.what),
    };
    for body in bodies.iter() {
        if let Err(invalid) = mir::verify(body) {
            return Interpreted::Broken(format!("{}: {invalid:?}", body.name));
        }
    }
    if let Some(what) = mir::needs_system(&bodies) {
        return Interpreted::NeedsSystem(what);
    }
    let mut stdout = Vec::new();
    match mir::run(&bodies, &mut stdout, input) {
        Ok(code) => Interpreted::Ran { stdout, code },
        Err(Stop::Panic(_)) => Interpreted::Ran { stdout, code: 101 },
        Err(Stop::TooLong) => Interpreted::TooLong,
        Err(Stop::Bug(why)) => Interpreted::Broken(why),
    }
}
