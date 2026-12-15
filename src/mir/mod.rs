//! An experimental mid-level IR: each function as a control-flow graph of
//! basic blocks, built from the checked program beside codegen.
//!
//! Nothing on the build path reads it: its only outputs are a printout
//! (`--emit=mir`) and an interpreter the tests compare with compiled
//! programs. It takes every type from the checker, as codegen does, and
//! anything it can't lower yet stops it with [`Unsupported`].

mod count;
mod interp;
mod interp_debug;
mod interp_eval;
mod interp_heap;
mod interp_numbers;
mod interp_place;
mod interp_text;
mod lower;
mod lower_builtins;
mod lower_calls;
mod lower_closures;
mod lower_control;
mod lower_data;
mod lower_defer;
mod lower_expr;
mod lower_match;
mod lower_methods;
mod lower_numbers;
mod lower_text;
mod print;
mod reads;
mod unwind;
mod verify;
mod verify_own;

pub use interp::{Stop, run};
pub use lower::lower;
pub use print::print;
pub use verify::{Invalid, verify};

use crate::span::Span;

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
    /// A closure body's environment fields, its captures, which its first
    /// parameter holds.
    pub env: Vec<(String, Ty)>,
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

/// The types the MIR knows so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int(IntTy),
    Bool,
    Unit,
    Float(FloatTy),
    /// `string`: immutable UTF-8 bytes.
    Str,
    /// `main`'s `Console`.
    Console,
    /// A struct or tuple, by its type as the checker shows it (`Pair<i64>`).
    Struct(String),
    /// An enum, by its type as the checker shows it.
    Enum(String),
    /// `Option<T>`: `None` is variant 0, `Some` variant 1.
    Option(Box<Ty>),
    Array(Box<Ty>),
    /// A function value: its code, and a closure's environment.
    Fun(Vec<Ty>, Box<Ty>),
    /// A closure's counted environment: the named closure's, whose fields
    /// are its captures, or any closure's, opaque, where none is named.
    Env(Option<String>),
}

/// A float type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatTy {
    F32,
    F64,
}

impl FloatTy {
    /// The type as Lugha writes it: `f32` or `f64`.
    pub fn name(self) -> &'static str {
        match self {
            FloatTy::F32 => "f32",
            FloatTy::F64 => "f64",
        }
    }
}

/// An integer type: its width in bits and whether it is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntTy {
    pub bits: u8,
    pub signed: bool,
}

impl IntTy {
    /// The smallest value of the type.
    pub fn min(self) -> i128 {
        if self.signed {
            -(1i128 << (self.bits - 1))
        } else {
            0
        }
    }

    /// The largest value of the type.
    pub fn max(self) -> i128 {
        if self.signed {
            (1i128 << (self.bits - 1)) - 1
        } else {
            (1i128 << self.bits) - 1
        }
    }

    /// The type as Lugha writes it: `i64`, `u8`.
    pub fn name(self) -> String {
        format!("{}{}", if self.signed { 'i' } else { 'u' }, self.bits)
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
    /// `xs.push(v)`: the array at the place, made unique, gets `v` at its
    /// end, holder and all.
    Push(Place, Operand),
    /// `xs.clear()`: the array at the place, made unique, lets go of every
    /// element.
    Clear(Place),
    /// `swap(a, b)`: the two places, each made unique, exchange values.
    Swap(Place, Place),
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
    /// An array's element at the index a local holds; out of bounds panics.
    Index(Local),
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

/// A value computed by an assignment.
#[derive(Debug, Clone, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Integer arithmetic panics on overflow and division by zero, as
    /// compiled code does, and float arithmetic follows IEEE 754;
    /// comparisons give a `bool`, strings compared byte by byte. The type is
    /// the operands'.
    Binary(BinOp, Ty, Operand, Operand),
    /// The type is the operand's.
    Unary(UnOp, Ty, Operand),
    /// `x as T` between integer types: the checker allows only casts that
    /// keep every value, so only the type changes.
    Cast(Operand, IntTy),
    /// A struct (tuples are structs), variant or array built from its parts.
    Aggregate(Aggregate, Vec<Operand>),
    /// `[value; count]`: a negative count panics.
    Repeat(Operand, Operand),
    /// An array's length, or a string's in bytes, an `i64`.
    Len(Place),
    /// Two strings joined into a new one.
    Concat(Operand, Operand),
    /// An integer, `bool` or float of the given type as text, as
    /// `to_string` gives it.
    Text(Operand, Ty),
    /// `x.debug()`: the debug form of a value of the given type, with the
    /// named types it reaches.
    Debug(Operand, Ty, Shapes),
    /// `xs.pop()`: the last element taken out of the array at the place,
    /// made unique, as `Some`, or `None`; `true` when `Some` boxes its slot.
    Pop(Place, bool),
    /// A number's built-in method on the operands, the receiver first, whose
    /// type is given: `x.truncate<u8>()`, `a.wrapping_add(b)`.
    Number(NumberOp, Ty, Vec<Operand>),
    /// A closure: the named body's code with the environment given.
    Closure(String, Operand),
    /// `parse_i64(s)`: `Some` for an optional `-` and digits that fit.
    ParseInt(Operand),
    /// `string_from_utf8(bytes)`: a `Result<string, string>`.
    FromUtf8(Operand),
}

/// A number's built-in method.
#[derive(Debug, Clone, PartialEq)]
pub enum NumberOp {
    /// A conversion to the given type.
    Convert(Conversion, Ty),
    /// `wrapping_add` and kin: the result modulo 2^width; never panics.
    Wrapping(BinOp),
    /// `checked_add` and kin: `None` where the operator would panic.
    Checked(BinOp),
    /// `saturating_add` and kin: the result clamped to the type's range.
    Saturating(BinOp),
    /// `rotate_left` when `true`, else `rotate_right`, by an `i64` count
    /// taken modulo the width.
    Rotate(bool),
    CountOnes,
    LeadingZeros,
    TrailingZeros,
    /// A float's IEEE 754 bits.
    ToBits,
    /// `f64.from_bits(b)`: the float of the given type with those bits.
    FromBits(FloatTy),
}

/// How a conversion method converts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Conversion {
    /// `Some` exactly when the target holds the value exactly.
    TryInto,
    /// Integers' low bits, two's complement.
    Truncate,
    /// The nearest value in the target's range; NaN to an integer is 0.
    Saturate,
    /// Halves away from zero; these three panic where the target can't
    /// hold the result.
    Round,
    Floor,
    Ceil,
}

/// The structs and enums a debug form reaches, by type name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shapes(pub std::collections::BTreeMap<String, Shape>);

/// What a debug form shows of a named type.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A struct, by its bare name, or a tuple, with its fields' names and
    /// types.
    Struct {
        bare: String,
        tuple: bool,
        fields: Vec<(String, Ty)>,
    },
    /// An enum's variants, with their payloads' types.
    Enum(Vec<(String, Vec<Ty>)>),
}

/// What an aggregate builds.
#[derive(Debug, Clone, PartialEq)]
pub enum Aggregate {
    /// A struct or tuple of type `name`: one operand per field, in
    /// declaration order.
    Struct {
        name: String,
        fields: Vec<String>,
    },
    /// Variant `index` (`variant`) of enum type `name`, with its payloads.
    /// `boxed` says, per payload, whether its slot lives in a counted box.
    Variant {
        name: String,
        variant: String,
        index: u32,
        boxed: Vec<bool>,
    },
    Array,
    /// Closure `name`'s environment: a counted object of its captures.
    Env(String, Vec<(String, Ty)>),
}

/// An input to an rvalue, a branch or a call.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    /// A copy of what a place holds: its holders stay where they are.
    Place(Place),
    /// What a local holds, its holder handed over with it: the local is
    /// not read or released after.
    Move(Local),
    Const(Const),
}

impl Operand {
    /// A copy of the whole of `local`.
    pub fn local(local: Local) -> Operand {
        Operand::Place(Place::local(local))
    }
}

/// A constant.
#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    Int(i128, IntTy),
    Bool(bool),
    /// A float; an `f32`'s value is already rounded to `f32`.
    Float(f64, FloatTy),
    Unit,
    Str(String),
    /// A function as a value, by its body's name: no captures.
    Fn(String),
}

/// The binary operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// The unary operations: `neg` panics on the smallest signed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

/// What a call calls.
#[derive(Debug, Clone, PartialEq)]
pub enum Callee {
    /// A function lowered in the same set of bodies, by key.
    Fn(String),
    /// `console.print(x)` (`false`) or `console.println(x)` (`true`) of an
    /// integer, a `bool`, a float or a string: the interpreter prints it
    /// itself.
    Print { newline: bool },
    /// The function value at the place: its body, its captures first.
    Value(Place),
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
}

impl Terminator {
    /// The blocks control may go to next.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Terminator::Goto(b) => vec![*b],
            Terminator::Branch { then, else_, .. } => vec![*then, *else_],
            Terminator::Call { next, .. } => vec![*next],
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
mod test_util;
