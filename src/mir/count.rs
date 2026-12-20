//! Counting, run on each body once it is lowered. Lowering copies values'
//! bits; this pass adds the holders. A value copied out of a place and
//! stored (into a local, a field, an element, an aggregate) is retained;
//! a store that is a local's last use moves it instead. Every owned local
//! is released right after its last use on each path: after the statement,
//! or at the start of a successor where it is no longer live, an edge to a
//! block with several predecessors getting a block of its own. Writing a
//! field or element first releases what it held. Parameters borrow:
//! nothing releases them; a `mut` parameter replaced whole releases what
//! it held, as a field does.

use std::collections::HashSet;

use super::reads::{defined, rvalue_reads, statement_reads, terminator_reads};
use super::unwind::{may_panic, terminator_may_panic};
use super::{
    Block, BlockId, Body, Local, LocalDecl, Operand, Place, Projection, Rvalue, Statement,
    Terminator, Ty,
};
use crate::check::{Checked, Type};
use crate::span::Span;

/// Whether a value of type `ty` holds counted objects: strings, arrays,
/// and the boxes a recursive enum keeps its slots in.
pub(super) fn holds_counts(ty: &Ty, checked: &Checked) -> bool {
    match ty {
        // A closure's environment is counted; a named function's is none.
        Ty::Str
        | Ty::Array(_)
        | Ty::Fun(..)
        | Ty::Env(_)
        | Ty::Task(_)
        | Ty::Actor(_)
        | Ty::Sender(_)
        | Ty::Receiver(_)
        | Ty::Ref(_)
        // A `Weak` holds its box's weak cell, as compiled code counts it.
        | Ty::Weak(_)
        | Ty::Resource
        | Ty::Interface(_) => true,
        Ty::Option(inner) => holds_counts(inner, checked),
        Ty::Struct(name) | Ty::Enum(name) => named_counts(name, checked, &mut Vec::new()),
        _ => false,
    }
}

/// [`holds_counts`] for a checked type.
fn type_counts(ty: &Type, checked: &Checked, visiting: &mut Vec<String>) -> bool {
    match ty {
        Type::String
        | Type::Array(_)
        | Type::Fun(..)
        | Type::Task(_)
        | Type::Actor(..)
        | Type::Chan(..)
        | Type::Ref(_)
        | Type::Weak(_) => true,
        // A folder or a socket's cell, as compiled code counts it.
        Type::Handle(key) => key == crate::check::RESOURCE,
        Type::Option(inner) => type_counts(inner, checked, visiting),
        // An interface value's box; `Console` is no object.
        Type::Interface(key, _) => key != super::lower::CONSOLE,
        Type::Struct(..) | Type::Enum(..) => named_counts(&ty.to_string(), checked, visiting),
        _ => false,
    }
}

/// Whether the struct or enum `name` holds counted objects. Reaching a
/// type already being looked into means a slot leads back to it through
/// values held inline, so it is boxed, and a box is counted.
fn named_counts(name: &str, checked: &Checked, visiting: &mut Vec<String>) -> bool {
    if visiting.iter().any(|v| v == name) {
        return true;
    }
    visiting.push(name.to_string());
    let parts: Vec<&Type> = match (checked.structs.get(name), checked.enums.get(name)) {
        (Some(fields), _) => fields.iter().map(|(_, t)| t).collect(),
        (None, Some(variants)) => variants.iter().flat_map(|(_, ps)| ps).collect(),
        (None, None) => Vec::new(),
    };
    let counts = parts.into_iter().any(|t| type_counts(t, checked, visiting));
    visiting.pop();
    counts
}

/// Adds `retain`, `release` and `move` to `body`.
pub(super) fn count(body: &mut Body, checked: &Checked) {
    super::borrow::borrow_copies(body);
    let mut pass = Pass { body, checked };
    pass.split_self_reads();
    let live_in = pass.liveness();
    pass.rewrite(&live_in);
    super::unwind::add_cleanup(body, &live_in);
    super::except::fuse(body);
    super::unwind::renumber(body);
}

struct Pass<'b, 'c> {
    body: &'b mut Body,
    checked: &'c Checked,
}

impl Pass<'_, '_> {
    /// Whether `local` owns what it holds: a counted local, not a parameter
    /// (unless an owning instance takes it over) or a borrowing binding.
    fn owned(&self, local: Local) -> bool {
        self.body.owns(local)
    }

    /// The type of the value at `place`.
    fn place_ty(&self, place: &Place) -> Ty {
        let local_ty = &self.body.locals[place.local.0 as usize].ty;
        self.ty_in(local_ty, &place.projection)
    }

    /// The type at the end of `steps` into a value of type `ty`.
    fn ty_in(&self, ty: &Ty, steps: &[Projection]) -> Ty {
        let Some((first, rest)) = steps.split_first() else {
            return ty.clone();
        };
        match (first, ty) {
            (Projection::Index(..), Ty::Array(inner) | Ty::View(_, inner)) => {
                self.ty_in(inner, rest)
            }
            (Projection::Index(..), Ty::Str) => Ty::Int(super::IntTy {
                bits: 8,
                signed: false,
            }),
            (Projection::Payload { .. }, Ty::Option(inner)) => self.ty_in(inner, rest),
            (Projection::Inside(inside), Ty::Interface(_)) => self.ty_in(inside, rest),
            (Projection::Capture { index, .. }, Ty::Env(_)) => {
                self.ty_in(&self.body.env[*index as usize].1, rest)
            }
            (step, Ty::Struct(name) | Ty::Enum(name)) => self.type_in(self.part(name, step), rest),
            (step, other) => unreachable!("lowering never projects {step:?} into {other:?}"),
        }
    }

    /// [`Self::ty_in`] for a checked type.
    fn type_in(&self, mut at: Type, steps: &[Projection]) -> Ty {
        for (i, step) in steps.iter().enumerate() {
            at = match (step, &at) {
                // The value inside has the MIR type the step names.
                (Projection::Inside(inside), _) => return self.ty_in(inside, &steps[i + 1..]),
                (Projection::Index(..), Type::Array(inner) | Type::View(_, inner)) => {
                    (**inner).clone()
                }
                (Projection::Index(..), Type::String) => Type::U8,
                (Projection::Payload { .. }, Type::Option(inner)) => (**inner).clone(),
                (step, ty) => self.part(&ty.to_string(), step),
            };
        }
        super::lower_types::convert(&at, Span { start: 0, end: 0 })
            .ok()
            .flatten()
            .expect("lowering converted the type of every place it reads or writes")
    }

    /// The type of field or payload `step` of struct or enum `name`.
    fn part(&self, name: &str, step: &Projection) -> Type {
        match step {
            Projection::Field { index, .. } => {
                self.checked.structs[name][*index as usize].1.clone()
            }
            Projection::Payload { variant, index, .. } => {
                let variants = &self.checked.enums[name];
                let (_, payloads) = variants
                    .iter()
                    .find(|(v, _)| v == variant)
                    .expect("a payload's variant is its enum's");
                payloads[*index as usize].clone()
            }
            Projection::Index(..) => unreachable!("an index step goes into an array"),
            Projection::Capture { .. } => unreachable!("a capture step goes into an environment"),
            Projection::Inside(_) => unreachable!("an inside step goes into an interface value"),
        }
    }

    /// Whether the value at `place` holds counted objects.
    fn place_counts(&self, place: &Place) -> bool {
        holds_counts(&self.place_ty(place), self.checked)
    }

    /// Splits `p = f(p)`, a counted place written with a value computed
    /// from it, into `t = f(p); p = t`, so what `p` held before can be let
    /// go of between the two; drops `p = p`.
    fn split_self_reads(&mut self) {
        for b in 0..self.body.blocks.len() {
            let statements = std::mem::take(&mut self.body.blocks[b].statements);
            let mut out = Vec::with_capacity(statements.len());
            for statement in statements {
                let Statement::Assign(dst, rvalue) = &statement else {
                    out.push(statement);
                    continue;
                };
                // `p = p` (`xs = { xs.push(4); xs }`) changes nothing: it
                // goes, as filling a place still holding its value would
                // break the counting.
                if matches!(rvalue, Rvalue::Use(Operand::Place(p)) if p == dst) {
                    continue;
                }
                if !rvalue_reads(rvalue).contains(&dst.local) || !self.place_counts(dst) {
                    out.push(statement);
                    continue;
                }
                let ty = self.place_ty(dst);
                let counted = holds_counts(&ty, self.checked);
                self.body.locals.push(LocalDecl {
                    ty,
                    name: None,
                    counted,
                    borrows: None,
                });
                let temp = Local(self.body.locals.len() as u32 - 1);
                let Statement::Assign(dst, rvalue) = statement else {
                    unreachable!("matched as an assignment above")
                };
                out.push(Statement::Assign(Place::local(temp), rvalue));
                out.push(Statement::Assign(dst, Rvalue::Use(Operand::local(temp))));
            }
            self.body.blocks[b].statements = out;
        }
    }

    /// The owned locals live on entry to each block.
    fn liveness(&self) -> Vec<HashSet<Local>> {
        let blocks = &self.body.blocks;
        let mut live_in: Vec<HashSet<Local>> = vec![HashSet::new(); blocks.len()];
        let mut changed = true;
        while changed {
            changed = false;
            for b in (0..blocks.len()).rev() {
                let live = self.live_on_entry(&blocks[b], &live_in);
                if live != live_in[b] {
                    live_in[b] = live;
                    changed = true;
                }
            }
        }
        live_in
    }

    /// What is live on entry to `block`, given what is live on entry to
    /// its successors.
    fn live_on_entry(&self, block: &Block, live_in: &[HashSet<Local>]) -> HashSet<Local> {
        let mut live = self.before_terminator(block, live_in);
        let unwinding = unwind_live(block, live_in);
        for statement in block.statements.iter().rev() {
            self.step_back(statement, &mut live, unwinding);
        }
        live
    }

    /// What is live just before `block`'s terminator.
    fn before_terminator(&self, block: &Block, live_in: &[HashSet<Local>]) -> HashSet<Local> {
        let mut live: HashSet<Local> = block
            .terminator
            .successors()
            .iter()
            .flat_map(|s| live_in[s.0 as usize].iter().copied())
            .collect();
        if let Terminator::Call { dest, .. } = &block.terminator {
            live.remove(dest);
        }
        live.extend(self.live_reads(terminator_reads(&block.terminator)));
        if terminator_may_panic(&block.terminator) {
            live.extend(unwind_live(block, live_in).into_iter().flatten());
        }
        live
    }

    /// Liveness across `statement`, backwards. One that can panic may go
    /// to the unwind block before it assigns anything, so what that block
    /// needs is live before it.
    fn step_back(
        &self,
        statement: &Statement,
        live: &mut HashSet<Local>,
        unwinding: Option<&HashSet<Local>>,
    ) {
        if let Some(def) = defined(statement) {
            live.remove(&def);
        }
        live.extend(self.live_reads(statement_reads(statement)));
        if may_panic(statement) {
            live.extend(unwinding.into_iter().flatten());
        }
    }

    /// Adds the counting to every block.
    fn rewrite(&mut self, live_in: &[HashSet<Local>]) {
        let mut edges: Vec<(usize, BlockId, Vec<Local>)> = Vec::new();
        for b in 0..self.body.blocks.len() {
            let block = &self.body.blocks[b];
            let mut after = self.before_terminator(block, live_in);
            let mut afters = vec![HashSet::new(); block.statements.len()];
            let unwinding = unwind_live(block, live_in);
            for (i, statement) in block.statements.iter().enumerate().rev() {
                afters[i] = after.clone();
                self.step_back(statement, &mut after, unwinding);
            }
            let statements = std::mem::take(&mut self.body.blocks[b].statements);
            let mut out = Vec::new();
            for (statement, after) in statements.into_iter().zip(afters) {
                self.count_statement(statement, &after, &mut out);
            }
            self.body.blocks[b].statements = out;
            let handed = self.hand_over(b, live_in);
            // What the terminator reads or defines and no successor needs.
            let block = &self.body.blocks[b];
            let mut ending = self.before_terminator(block, live_in);
            ending.retain(|l| !handed.contains(l));
            if let Terminator::Call { dest, .. } = &block.terminator
                && self.owned(*dest)
            {
                ending.insert(*dest);
            }
            for next in block.terminator.successors() {
                let mut dead: Vec<Local> = ending
                    .iter()
                    .filter(|l| l.0 != 0 && !live_in[next.0 as usize].contains(l))
                    .copied()
                    .collect();
                dead.sort();
                if !dead.is_empty() {
                    edges.push((b, next, dead));
                }
            }
        }
        self.place_edge_releases(edges);
    }

    /// Counts one statement into `out`; `after` is what is live after it.
    fn count_statement(
        &self,
        mut statement: Statement,
        after: &HashSet<Local>,
        out: &mut Vec<Statement>,
    ) {
        let reads = statement_reads(&statement);
        // The local written into, whether whole, and what is stored there:
        // a `push` stores its value as an aggregate stores a part.
        let (target, whole, stored) = match &mut statement {
            Statement::Assign(dst, rvalue) => (
                dst.local,
                dst.projection.is_empty(),
                stored_operands(rvalue),
            ),
            Statement::Push(place, value) | Statement::Set(place, value) => {
                (place.local, false, vec![value])
            }
            Statement::Clear(place) => (place.local, false, Vec::new()),
            // A swap exchanges what two places hold: no holder changes.
            Statement::Retain(_)
            | Statement::Release(_)
            | Statement::ReleaseExcept(..)
            | Statement::Swap(..) => {
                out.push(statement);
                return;
            }
        };
        let mut moved = Vec::new();
        // A borrowing binding takes its value without a holder.
        let borrows = whole && self.body.locals[target.0 as usize].borrows.is_some();
        for operand in stored.into_iter().filter(|_| !borrows) {
            let Operand::Place(p) = operand else {
                continue;
            };
            let local = p.local;
            let last = p.projection.is_empty()
                && self.owned(local)
                && local != target
                && !after.contains(&local)
                && reads.iter().filter(|l| **l == local).count() == 1;
            if last {
                *operand = Operand::Move(local);
                moved.push(local);
            } else if self.place_counts(p) {
                out.push(Statement::Retain(p.clone()));
            }
        }
        // A `mut` parameter replaced whole lets go of what it held first,
        // as a field does: nothing releases it at its last use.
        let lent = self.body.mutable.contains(&target);
        if let Statement::Assign(dst, _) = &statement
            && (!whole || lent)
            && self.place_counts(dst)
        {
            out.push(Statement::Release(dst.clone()));
        }
        // A borrowing binding's last read may be its source's.
        let mut ending: Vec<Local> = self
            .live_reads(reads)
            .into_iter()
            .chain(whole.then_some(target))
            .filter(|l| l.0 != 0 && self.owned(*l) && !after.contains(l) && !moved.contains(l))
            .collect();
        ending.sort();
        ending.dedup();
        out.push(statement);
        out.extend(
            ending
                .into_iter()
                .map(|l| Statement::Release(Place::local(l))),
        );
    }

    /// Releases on edges: at the start of a block with one predecessor, or
    /// in a new block on the edge.
    fn place_edge_releases(&mut self, edges: Vec<(usize, BlockId, Vec<Local>)>) {
        let mut preds = vec![0usize; self.body.blocks.len()];
        // An unwind edge counts: a release at the start of a block an
        // unwind path enters would let go of what that path doesn't hold.
        for block in &self.body.blocks {
            for next in block.successors() {
                preds[next.0 as usize] += 1;
            }
        }
        for (from, to, dead) in edges {
            let releases = dead
                .into_iter()
                .map(|l| Statement::Release(Place::local(l)));
            if preds[to.0 as usize] == 1 {
                let target = &mut self.body.blocks[to.0 as usize].statements;
                let mut start: Vec<Statement> = releases.collect();
                start.append(target);
                *target = start;
                continue;
            }
            let edge = BlockId(self.body.blocks.len() as u32);
            self.body.blocks.push(Block {
                statements: releases.collect(),
                terminator: Terminator::Goto(to),
                unwind: None,
            });
            retarget(&mut self.body.blocks[from].terminator, to, edge);
        }
    }
}

#[path = "count_own.rs"]
mod own;

/// What `block`'s unwind block needs live, if it has one.
fn unwind_live<'l>(block: &Block, live_in: &'l [HashSet<Local>]) -> Option<&'l HashSet<Local>> {
    block.unwind.map(|u| &live_in[u.0 as usize])
}

/// The operands a store keeps: a copied value or an aggregate's parts.
fn stored_operands(rvalue: &mut Rvalue) -> Vec<&mut Operand> {
    match rvalue {
        // A closure keeps its environment as a copy keeps its value.
        Rvalue::Use(operand)
        | Rvalue::Closure(_, operand)
        | Rvalue::Box(operand, _)
        | Rvalue::RefNew(operand)
        | Rvalue::Upcast(operand, _) => vec![operand],
        Rvalue::Aggregate(_, operands) => operands.iter_mut().collect(),
        _ => Vec::new(),
    }
}

/// Points `terminator`'s edges to `old` at `new`.
fn retarget(terminator: &mut Terminator, old: BlockId, new: BlockId) {
    let swap = |b: &mut BlockId| {
        if *b == old {
            *b = new;
        }
    };
    match terminator {
        Terminator::Goto(b) => swap(b),
        Terminator::Branch { then, else_, .. } => {
            swap(then);
            swap(else_);
        }
        Terminator::Call { next, .. }
        | Terminator::Tick { next }
        | Terminator::Catch { next, .. } => swap(next),
        Terminator::SwitchVariant {
            targets, otherwise, ..
        } => {
            targets.iter_mut().for_each(|(_, _, b)| swap(b));
            swap(otherwise);
        }
        Terminator::Return
        | Terminator::Unreachable
        | Terminator::Resume
        | Terminator::Panic(_) => {}
    }
}

#[cfg(test)]
#[path = "count_tests.rs"]
mod tests;
