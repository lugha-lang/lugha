//! An experimental mid-level IR: each function as a control-flow graph of
//! basic blocks, built from the checked program beside codegen.
//!
//! Nothing on the build path reads it: its only outputs are a printout
//! (`--emit=mir`) and an interpreter the tests compare with compiled
//! programs. It takes every type from the checker, as codegen does, and
//! anything it can't lower yet stops it with [`Unsupported`].

mod interp;
mod lower;
mod lower_control;
mod lower_expr;
mod print;
mod verify;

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
}

/// A local's type, and the name it was written with, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalDecl {
    pub ty: Ty,
    pub name: Option<String>,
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
}

/// The types the MIR knows so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Int(IntTy),
    Bool,
    Unit,
    /// A string literal, only ever printed.
    Str,
    /// `main`'s `Console`.
    Console,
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
    /// `local = rvalue`: an arithmetic rvalue may panic instead.
    Assign(Local, Rvalue),
}

/// A value computed by an assignment.
#[derive(Debug, Clone, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Arithmetic panics on overflow and division by zero, as compiled
    /// code does; comparisons give a `bool`.
    Binary(BinOp, Operand, Operand),
    Unary(UnOp, Operand),
    /// `x as T` between integer types: the checker allows only casts that
    /// keep every value, so only the type changes.
    Cast(Operand, IntTy),
}

/// An input to an rvalue, a branch or a call.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Local(Local),
    Const(Const),
}

/// A constant.
#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    Int(i128, IntTy),
    Bool(bool),
    Unit,
    Str(String),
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
    /// integer, a `bool` or a literal: the interpreter prints it itself.
    Print { newline: bool },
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
    },
    /// Returns `_0`.
    Return,
}

impl Terminator {
    /// The blocks control may go to next.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Terminator::Goto(b) => vec![*b],
            Terminator::Branch { then, else_, .. } => vec![*then, *else_],
            Terminator::Call { next, .. } => vec![*next],
            Terminator::Return => Vec::new(),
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
