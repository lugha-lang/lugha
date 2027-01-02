//! An experimental mid-level IR: each function as a control-flow graph of
//! basic blocks, built from the checked program beside codegen.
//!
//! Nothing on the build path reads it: its only outputs are a printout
//! (`--emit=mir`) and an interpreter the tests compare with compiled
//! programs. It takes every type from the checker, as codegen does, and
//! anything it can't lower yet stops it with [`Unsupported`].

mod borrow;
mod count;
mod except;
mod hoist;
mod interp;
mod interp_actors;
mod interp_chans;
mod interp_cycles;
mod interp_debug;
mod interp_eval;
mod interp_format;
mod interp_handler;
mod interp_heap;
mod interp_input;
mod interp_interfaces;
mod interp_numbers;
mod interp_place;
mod interp_scopes;
mod interp_spawn;
mod interp_tasks;
mod interp_text;
mod interp_time;
mod lower;
mod lower_actors;
mod lower_builtins;
mod lower_calls;
mod lower_channels;
mod lower_closures;
mod lower_consts;
mod lower_control;
mod lower_data;
mod lower_defer;
mod lower_derive;
mod lower_derive_build;
mod lower_derive_read;
mod lower_expr;
mod lower_externs;
mod lower_interfaces;
mod lower_iterators;
mod lower_maps;
mod lower_match;
mod lower_methods;
mod lower_mut_loop;
mod lower_numbers;
mod lower_operators;
mod lower_own;
mod lower_refs;
mod lower_roots;
mod lower_shields;
mod lower_tasks;
mod lower_text;
mod lower_through;
mod lower_types;
mod lower_views;
mod lower_wrappers;
mod ops;
mod print;
mod reads;
mod rvalue;
mod system;
mod ty;
mod unwind;
mod verify;
mod verify_own;

pub use hoist::{Hoist, hoists, same_array};
pub use interp::{Stop, run};
pub use interp_input::{Counts, Input};
pub use lower::{PLACE, lower};
pub use lower_externs::written_kinds;
pub use ops::{Arm, Deadline, Op};
pub use print::print;
pub use rvalue::{
    Aggregate, BinOp, Const, Conversion, NumberOp, Operand, Rvalue, Shape, Shapes, UnOp,
};
pub use system::needs_system;
pub use ty::{FloatTy, IntTy, Ty, actor_shown};
pub use unwind::{may_panic, terminator_may_panic};
pub use verify::{Invalid, verify};

use crate::span::Span;

/// A lowered program: `main` and every body it reaches, and the dispatch
/// tables its interface values use. It reads as its bodies.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub bodies: Vec<Body>,
    pub tables: Vec<Table>,
}

impl Body {
    /// Whether `local` owns what it holds: a counted local other than a
    /// parameter or a borrowing binding, or a parameter an owning instance
    /// takes over.
    pub fn owns(&self, local: Local) -> bool {
        let decl = &self.locals[local.0 as usize];
        (decl.counted && decl.borrows.is_none() && (local.0 == 0 || local.0 > self.params))
            || self.owned.contains(&local)
    }
}

impl std::ops::Deref for Program {
    type Target = Vec<Body>;

    fn deref(&self) -> &Vec<Body> {
        &self.bodies
    }
}

impl std::ops::DerefMut for Program {
    fn deref_mut(&mut self) -> &mut Vec<Body> {
        &mut self.bodies
    }
}

impl From<Vec<Body>> for Program {
    /// Bodies with no tables.
    fn from(bodies: Vec<Body>) -> Program {
        Program {
            bodies,
            tables: Vec::new(),
        }
    }
}

impl IntoIterator for Program {
    type Item = Body;
    type IntoIter = std::vec::IntoIter<Body>;

    fn into_iter(self) -> Self::IntoIter {
        self.bodies.into_iter()
    }
}

/// The dispatch table of one concrete type as one interface: the body
/// each of the interface's methods runs, in the interface's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// `Circle as Shape`, as conversions name it.
    pub name: String,
    pub concrete: Ty,
    /// The concrete type's debug form, when it has one the MIR shows.
    pub shapes: Option<Shapes>,
    /// Each method's name and the body it runs.
    pub methods: Vec<(String, String)>,
}

/// One function's body.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// The function's key, as the checker names it (`f`, `a.b.f`).
    pub name: String,
    /// How many locals after `_0` are parameters: `_1` to `_n`.
    pub params: u32,
    /// Every local's declaration, `_0` (the return value) first.
    pub locals: Vec<LocalDecl>,
    /// The blocks, `bb0` the entry.
    pub blocks: Vec<Block>,
    /// About how many bytes of stack a call of it takes: its locals' sizes
    /// and a call's own cost. The interpreter overflows where these pass
    /// a task's stack, as compiled code would near there.
    pub frame_bytes: u64,
    /// The parameters taken `mut` (`mut self` among them): each holds the
    /// caller's value, lent for the call, and gives it back at the end.
    pub mutable: Vec<Local>,
    /// The parameters an owning instance (`f.$own`) takes over from its
    /// caller: each is released or moved once, as a `let` local is.
    pub owned: Vec<Local>,
    /// A closure body's environment fields, its captures, which its first
    /// parameter holds.
    pub env: Vec<(String, Ty)>,
    /// What the body was lowered from, which names its compiled symbol.
    pub origin: Origin,
}

impl Origin {
    /// Function or method `key` at type arguments `args`, `(own, receiver)`
    /// as [`Origin::Instance`] gives them.
    pub fn instance(
        key: String,
        args: Vec<crate::check::Type>,
        (own, receiver): (bool, bool),
    ) -> Self {
        let instance = crate::check::Instance { key, args };
        Origin::Instance {
            instance,
            own,
            receiver,
        }
    }
}

/// What a body was lowered from: compiled code names its function by it,
/// as the program's other route does.
#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    /// Function or method `key` at its type arguments.
    Instance {
        instance: crate::check::Instance,
        /// The owning instance, `….$own`.
        own: bool,
        /// A method taking `self`, which compiled code takes by pointer.
        receiver: bool,
    },
    /// Closure `n` written in the body named first.
    Closure(String, u32),
    /// The body named, used as a value: its wrapper taking an environment.
    Ref(String),
    /// Variant `variant` of the type, used as a value.
    Variant(String, String),
    /// A body the MIR makes for itself, named as it prints.
    Made,
}

/// A local's type, the name it was written with, if any, and whether its
/// value holds counted objects (strings, arrays, recursive enums' boxes).
#[derive(Debug, Clone, PartialEq)]
pub struct LocalDecl {
    pub ty: Ty,
    pub name: Option<String>,
    /// A counted local other than a parameter owns what it holds: it is
    /// released or moved exactly once on every path. Parameters borrow.
    pub counted: bool,
    /// A pattern's binding in an arm that leaves the matched local alone:
    /// the local it borrows from, as a parameter does, so it binds without
    /// a retain, is never released, and keeps that local live.
    pub borrows: Option<Local>,
}

/// A local: `_0` is the return value, then the parameters, then the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Local(pub u32);

/// A block, by its index in [`Body::blocks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

/// Statements run in order, then the terminator says where to go.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub terminator: Terminator,
    /// Where a panic in this block goes: a block letting go of what is
    /// held there, ending in `resume`. `None` when nothing is held.
    pub unwind: Option<BlockId>,
}

impl Block {
    /// The blocks control may go to next, the unwind block included.
    pub fn successors(&self) -> Vec<BlockId> {
        let mut next = self.terminator.successors();
        next.extend(self.unwind);
        next
    }
}

/// One statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// `place = rvalue`: an arithmetic rvalue, or a place indexing out of
    /// bounds, may panic instead. It copies the value's bits: holders are
    /// added only by `retain`.
    Assign(Place, Rvalue),
    /// Adds a holder to every counted object the value at the place holds.
    Retain(Place),
    /// Lets one holder of each go, freeing an object whose count reaches
    /// zero; the place holds nothing after.
    Release(Place),
    /// `release _3 except _3.Cons.1`: exactly `retain` of the place, then
    /// `release` of the local it is in, done as one step. At each box on
    /// the way in, one with no other holder is freed without the part
    /// being counted; the local holds nothing after.
    ReleaseExcept(Local, Place),
    /// `xs.push(v)`: the array at the place, made unique, gets `v` at its
    /// end, holder and all. The offset is the place's, where a copy made
    /// to write it is reported.
    Push(Place, Operand, usize),
    /// `xs.clear()`: the array at the place, made unique, lets go of every
    /// element; the offset as `Push`'s.
    Clear(Place, usize),
    /// `swap(a, b)`: the two places, each made unique, exchange values.
    Swap(Place, Place),
    /// `r.set(v)`: the box the place holds, shared and never copied, gets
    /// `v`, holder and all, letting go of what it held.
    Set(Place, Operand),
}

/// Where a value lives: a local, then a path into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub local: Local,
    pub projection: Vec<Projection>,
}

/// One step into a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Projection {
    /// A struct's field or a tuple's element, by index; `name` is for
    /// printing (`x`, or `0` for a tuple).
    Field { index: u32, name: String },
    /// An array's element at the index a local holds; out of bounds panics,
    /// at the first offset given, its `[`'s. The second is where the
    /// indexed array starts, where a copy made to write it is reported.
    Index(Local, usize, usize),
    /// Payload `index` of `variant`, read only where a test chose it;
    /// `boxed` when the slot leads back to its enum and so lives in a
    /// counted box of its own.
    Payload {
        variant: String,
        index: u32,
        boxed: bool,
    },
    /// Capture `index` of a closure's environment, read in its body.
    Capture { index: u32, name: String },
    /// The value an interface value holds, as its concrete type: read only
    /// where a `holds` test chose that type.
    Inside(Ty),
}

impl Place {
    /// The whole of `local`.
    pub fn local(local: Local) -> Place {
        Place {
            local,
            projection: Vec::new(),
        }
    }

    /// This place, one step further in.
    pub fn project(&self, step: Projection) -> Place {
        let mut projection = self.projection.clone();
        projection.push(step);
        Place {
            local: self.local,
            projection,
        }
    }
}

/// What a call calls.
#[derive(Debug, Clone, PartialEq)]
pub enum Callee {
    /// A function lowered in the same set of bodies, by key.
    Fn(String),
    /// A function's owning instance (`insert.$own`), by key: each argument
    /// whose slot `kept` marks is the callee's, moved in or retained first.
    Own { name: String, kept: Vec<bool> },
    /// `console.print(x)` or `console.println(x)` (`newline`) of an
    /// integer, a `bool`, a float or a string, to stdout or (`stderr`,
    /// `eprint`, `eprintln` and `debug(x)`) stderr: the interpreter prints
    /// the last argument itself.
    Print { newline: bool, stderr: bool },
    /// The function value at the place: its body, its captures first.
    Value(Place),
    /// An operation of the runtime's: one that may pause the task. The
    /// source offset of what it was written as, where compiled code says
    /// it panicked or waits.
    Runtime(Op, usize),
    /// Method `name` of the interface value that is the first argument:
    /// the body its table names, called with the value inside as `self`.
    Dynamic(String, usize),
    /// A C function, by its `extern fun`'s key, each argument a plain
    /// value it borrows for the call; `at` is each argument's source
    /// offset, where a C integer too wide for C's type panics.
    Extern { key: String, at: Vec<usize> },
}

/// How a block ends.
#[derive(Debug, Clone, PartialEq)]
pub enum Terminator {
    Goto(BlockId),
    Branch {
        cond: Operand,
        then: BlockId,
        else_: BlockId,
    },
    Call {
        callee: Callee,
        args: Vec<Operand>,
        dest: Local,
        next: BlockId,
        /// The arguments passed `mut`, by index: each a place whose value
        /// goes to the call and comes back when it returns or unwinds.
        mutable: Vec<u32>,
    },
    /// Returns `_0`.
    Return,
    /// Goes on unwinding in the caller: the end of a cleanup block.
    Resume,
    /// `panic(msg)`: starts unwinding with the string the operand holds.
    Panic(Operand),
    /// To the target of the variant `place` holds, else to `otherwise`.
    SwitchVariant {
        place: Place,
        targets: Vec<(u32, String, BlockId)>,
        otherwise: BlockId,
    },
    /// Control never gets here: after a `match` whose arms cover every
    /// value. Reaching it is a bug in lughac.
    Unreachable,
    /// A preemption point, in a program that spawns: at a body's start and
    /// a loop's head. A task whose turn is spent gives way here, and a
    /// cancelled one starts unwinding.
    Tick {
        next: BlockId,
    },
    /// The end of a scope's unwinding, reached only from cleanup: a panic
    /// of the body fails the scope `scope` holds, and unwinding stops.
    Catch {
        scope: Local,
        next: BlockId,
    },
}

impl Terminator {
    /// The blocks control may go to next.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Terminator::Goto(b) => vec![*b],
            Terminator::Branch { then, else_, .. } => vec![*then, *else_],
            Terminator::Call { next, .. }
            | Terminator::Tick { next }
            | Terminator::Catch { next, .. } => vec![*next],
            Terminator::SwitchVariant {
                targets, otherwise, ..
            } => targets
                .iter()
                .map(|(_, _, b)| *b)
                .chain(std::iter::once(*otherwise))
                .collect(),
            Terminator::Return
            | Terminator::Unreachable
            | Terminator::Resume
            | Terminator::Panic(_) => Vec::new(),
        }
    }
}

/// Something the MIR can't lower yet, and where it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    /// What it is: `a struct literal`, `a call of a generic function`.
    pub what: String,
    pub span: Span,
}

#[cfg(test)]
pub(crate) mod test_util;
