//! Which parameters a function keeps, and which `match` arms can borrow.
//!
//! A function *keeps* a parameter when it stores it (into a local, a field,
//! an element or its result) or hands it to a keeping parameter, on its
//! last use. The MIR lowers a keeping function a second time, its owning
//! instance, which takes its kept parameters as its own; only direct calls
//! reach it. The rule is deliberately simple and errs towards copying: a
//! parameter's last use is never inside a loop or a closure, and never
//! while an earlier argument or operand holds it (in `f(p, g(p))` the first
//! `p` is read before `g` runs but used only when `f` does).

use std::collections::{HashMap, HashSet};

mod walk;

use walk::Walk;

use super::Binding;
use super::modules::{Unit, qualify};
use crate::ast::{Expr, ExprId, ExprKind, FunDecl, Item};
use crate::span::Span;

/// A `Name` expression that resolved to a local.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mention {
    /// The binding's declaration, unique per binding.
    pub decl: Span,
    pub binding: Binding,
    /// Where the mention starts.
    pub at: usize,
}

/// What liveness found, for `Checked`.
#[derive(Debug, Default)]
pub(super) struct Liveness {
    /// Per function or method key, which parameters holding counts it
    /// keeps (receiver first for a method); only keys with at least one.
    pub keeps: HashMap<String, Vec<bool>>,
    /// The bodies (by span) of `match` arms whose bindings can borrow:
    /// the matched value is a plain local nothing in the arm mentions, so
    /// it outlives the arm unchanged.
    pub borrowing_arms: HashSet<Span>,
}

/// One function's parameters while it is walked.
pub(super) struct Frame {
    /// Each slot's declaration (receiver first); `None` for `mut self`.
    pub params: Vec<Option<Span>>,
    /// The slots it keeps itself, before spreading through hand-ons.
    pub kept: Vec<bool>,
    /// Parameter slots handed on: (slot, callee key, callee slot, what its
    /// value holds).
    pub passed: Vec<(usize, String, usize, Holds)>,
}

/// What a value may hold: a parameter holding counts can be kept; one
/// holding arrays, handed on, no longer holds its place for a later
/// argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Holds {
    /// A number, `bool`, `char` or `()`: nothing counted.
    Nothing,
    /// Possibly counted objects, but no array.
    Counts,
    /// Possibly arrays.
    Arrays,
}

/// How a value read from a place ends its root's life.
pub(super) enum Dead {
    No,
    /// The current function's parameter in this slot, on its last use,
    /// and what the value read holds.
    Param(usize, Holds),
}

/// True if a value of type `ty` may hold arrays: deep, or
/// mentioning a type parameter, which some instance may make deep.
pub(super) fn maybe_deep(ty: &crate::check::Type, structs: &crate::check::Structs) -> bool {
    use crate::check::Type;
    match ty {
        Type::Param(_) => true,
        Type::Struct(_, args) | Type::Enum(_, args) | Type::Interface(_, args)
            if args.iter().any(|a| maybe_deep(a, structs)) =>
        {
            true
        }
        _ => ty.is_deep(structs),
    }
}

/// What the checker recorded that the walk reads: each name's mention, each
/// call's callee, and the chosen calls of brace literals built as collections.
pub(super) type Tables<'a> = (
    &'a HashMap<ExprId, Mention>,
    &'a HashMap<ExprId, String>,
    &'a std::collections::HashSet<ExprId>,
);

/// Liveness of every function, method and derive item in `units`.
pub(super) fn analyse(
    units: &[Unit],
    (mentions, callees, collections): Tables<'_>,
    holds: &dyn Fn(ExprId) -> Holds,
) -> Liveness {
    let mut positions: HashMap<Span, Vec<usize>> = HashMap::new();
    for mention in mentions.values() {
        positions.entry(mention.decl).or_default().push(mention.at);
    }
    for list in positions.values_mut() {
        list.sort_unstable();
    }
    let mut walk = Walk {
        mentions,
        positions,
        callees,
        collections,
        holds,
        loops: Vec::new(),
        closures: 0,
        frame: None,
        block_ends: Vec::new(),
        held: Vec::new(),
        handed: HashSet::new(),
        out: Liveness::default(),
    };
    let mut frames: Vec<(String, Frame)> = Vec::new();
    for unit in units {
        for item in &unit.program.items {
            match item {
                Item::Fun(f) => {
                    frames.push((qualify(unit.path, &f.name.name), walk.function(f)));
                }
                Item::Impl(i) => {
                    let owner = qualify(unit.path, &i.ty.name);
                    for f in &i.methods {
                        frames.push((format!("{owner}.{}", f.name.name), walk.function(f)));
                    }
                }
                // Derive items are reached through bounds and blocks: they
                // move their own locals, but never keep a parameter.
                Item::Derive(d) => d.methods.iter().for_each(|f| {
                    walk.function(f);
                }),
                _ => {}
            }
        }
    }
    let mut out = walk.out;
    // Keeping spreads backwards through handed-on parameters, to a fixed point.
    let mut keeps = spread(&frames);
    keeps.retain(|_, k| k.iter().any(|&b| b));
    out.keeps = keeps;
    out
}

/// Which parameters each frame keeps, from its own `kept` spread backwards
/// through hand-ons of values holding counts, to a fixed point.
fn spread(frames: &[(String, Frame)]) -> HashMap<String, Vec<bool>> {
    let mut keeps: HashMap<String, Vec<bool>> = frames
        .iter()
        .map(|(k, f)| (k.clone(), f.kept.clone()))
        .collect();
    loop {
        let mut changed = false;
        for (key, frame) in frames {
            for (slot, callee, at, holds) in &frame.passed {
                if *holds < Holds::Counts {
                    continue;
                }
                let theirs = keeps
                    .get(callee)
                    .is_some_and(|k| k.get(*at).copied().unwrap_or(false));
                let mine = keeps.get_mut(key).expect("every frame has an entry");
                if theirs && !mine[*slot] {
                    mine[*slot] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            return keeps;
        }
    }
}

impl Walk<'_> {
    /// Walks one function's body with its parameters in scope.
    fn function(&mut self, f: &FunDecl) -> Frame {
        let mut params: Vec<Option<Span>> = f
            .receiver
            .iter()
            .map(|r| (!r.mutable).then_some(r.span))
            .collect();
        // A `mut` parameter is its caller's place, never moved from, as
        // `mut self` isn't.
        params.extend(f.params.iter().map(|p| {
            let mutable = matches!(p.mode, Some((crate::ast::PassMode::Mut, _)));
            (!mutable).then_some(p.name.span)
        }));
        self.frame = Some(Frame {
            kept: vec![false; params.len()],
            params,
            passed: Vec::new(),
        });
        self.block(&f.body);
        // The body's result is stored by the caller, as `return` values are.
        if let Some(tail) = &f.body.tail {
            self.result(tail);
        }
        self.frame.take().expect("set above")
    }

    /// How reading `value` ends its root's life, if it does.
    pub(super) fn dead_after(&self, value: &Expr) -> Dead {
        let Some(root) = root(value) else {
            return Dead::No;
        };
        let Some(mention) = self.mentions.get(&root.id) else {
            return Dead::No;
        };
        // An earlier argument or operand still holds it: the call or
        // operator it waits for reads it after this.
        if self.held.contains(&mention.decl) {
            return Dead::No;
        }
        let later = |end: usize| {
            self.positions
                .get(&mention.decl)
                .is_some_and(|ps| ps.last().is_some_and(|&last| last >= end))
        };
        match mention.binding {
            // Inside a closure a parameter is a capture, never moved.
            Binding::Param if self.closures == 0 && self.loops.is_empty() => {
                let slot = self
                    .frame
                    .as_ref()
                    .and_then(|f| f.params.iter().position(|p| *p == Some(mention.decl)));
                match slot {
                    Some(slot) if !later(value.span.end) => {
                        Dead::Param(slot, (self.holds)(value.id))
                    }
                    _ => Dead::No,
                }
            }
            _ => Dead::No,
        }
    }
}

/// The `Name` at the root of a place chain (`p`, `w.data`, `g[i][j]`).
pub(super) fn root(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::Name(_) => Some(expr),
        ExprKind::Field(base, _) | ExprKind::Index(base, _, _) => root(base),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
