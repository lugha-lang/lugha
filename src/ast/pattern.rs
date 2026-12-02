//! `match` arms, their patterns and guards.

use super::{Expr, Ident};
use crate::span::Span;

/// One `pattern => body` arm of a `match`.
#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    /// What the arm matches.
    pub pattern: Pattern,
    /// `if cond` before `=>`.
    pub guard: Option<Expr>,
    /// The arm's value.
    pub body: Expr,
    /// From the pattern to the end of the body.
    pub span: Span,
}

/// A pattern and where it was written.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    /// Which pattern.
    pub kind: PatternKind,
    /// Its source location.
    pub span: Span,
}

/// The pattern forms; payload slots nest.
#[derive(Debug, Clone, PartialEq)]
pub enum PatternKind {
    /// `_`.
    Wildcard,
    /// `.Name` or `.Name(p, …)`: a variant of the matched enum. The name's
    /// span excludes the dot.
    Variant(Ident, Option<Vec<Pattern>>),
    /// A bare name: always a new binding.
    Binding(Ident),
    /// An integer literal, `negative` for a leading `-`.
    Int { value: u64, negative: bool },
    /// A string literal.
    Str(String),
    /// `true` or `false`.
    Bool(bool),
    /// `name: T` or `_: T` (`None`): the interface value holds a `T`.
    Type(Option<Ident>, super::Type),
    /// `(p, q, …)`: a tuple's elements; two or more.
    Tuple(Vec<Pattern>),
    /// `p | q | …`: matches when any alternative does; two or more.
    Or(Vec<Pattern>),
    /// `mut name` or `mut name: T`: the binding is the arm's own mutable
    /// copy.
    Mut(Box<Pattern>),
    /// A character literal, as its scalar value.
    Char(u32),
    /// `lo..=hi` (`inclusive`) or `lo..hi`: integers or characters between
    /// two ends, each an `Int` or `Char` pattern.
    Range {
        /// The first value matched.
        lo: Box<Pattern>,
        /// The last value matched, or the one after it when not inclusive.
        hi: Box<Pattern>,
        /// `..=` rather than `..`.
        inclusive: bool,
    },
    /// `== NAME` or `== m.NAME`: equal to a constant. The expression is the
    /// name, checked as a read of it.
    Const(Box<Expr>),
}

impl Pattern {
    /// An integer or character literal's value, wide enough for every
    /// integer type; `None` for any other pattern.
    pub fn literal_value(&self) -> Option<i128> {
        match self.kind {
            PatternKind::Int {
                value,
                negative: true,
            } => Some(-i128::from(value)),
            PatternKind::Int { value, .. } => Some(i128::from(value)),
            PatternKind::Char(c) => Some(i128::from(c)),
            _ => None,
        }
    }
}
