//! Counting, run on each body once it is lowered. Lowering copies values'
//! bits; this pass adds the holders. A value copied out of a place and
//! stored (into a local, a field, an element, an aggregate) is retained;
//! a store that is a local's last use moves it instead. Every owned local
//! is released right after its last use on each path: after the statement,
//! or at the start of a successor where it is no longer live, an edge to a
//! block with several predecessors getting a block of its own. Writing a
//! field or element first releases what it held. Parameters borrow:
//! nothing releases them.

use std::collections::HashSet;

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
        Ty::Str | Ty::Array(_) => true,
        Ty::Option(inner) => holds_counts(inner, checked),
        Ty::Struct(name) | Ty::Enum(name) => named_counts(name, checked, &mut Vec::new()),
        _ => false,
    }
}

/// [`holds_counts`] for a checked type.
fn type_counts(ty: &Type, checked: &Checked, visiting: &mut Vec<String>) -> bool {
    match ty {
        Type::String | Type::Array(_) => true,
        Type::Option(inner) => type_counts(inner, checked, visiting),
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
    let mut pass = Pass { body, checked };
    pass.split_self_reads();
    let live_in = pass.liveness();
    pass.rewrite(&live_in);
    super::unwind::add_cleanup(body, &live_in);
    super::unwind::renumber(body);
}

struct Pass<'b, 'c> {
    body: &'b mut Body,
    checked: &'c Checked,
}

impl Pass<'_, '_> {
    /// Whether `local` owns what it holds: a counted local, not a parameter.
    fn owned(&self, local: Local) -> bool {
        self.body.locals[local.0 as usize].counted && (local.0 == 0 || local.0 > self.body.params)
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
            (Projection::Index(_), Ty::Array(inner)) => self.ty_in(inner, rest),
            (Projection::Index(_), Ty::Str) => Ty::Int(super::IntTy {
                bits: 8,
                signed: false,
            }),
            (Projection::Payload { .. }, Ty::Option(inner)) => self.ty_in(inner, rest),
            (step, Ty::Struct(name) | Ty::Enum(name)) => self.type_in(self.part(name, step), rest),
            (step, other) => unreachable!("lowering never projects {step:?} into {other:?}"),
        }
    }

    /// [`Self::ty_in`] for a checked type.
    fn type_in(&self, mut at: Type, steps: &[Projection]) -> Ty {
        for step in steps {
            at = match (step, &at) {
                (Projection::Index(_), Type::Array(inner)) => (**inner).clone(),
                (Projection::Index(_), Type::String) => Type::U8,
                (Projection::Payload { .. }, Type::Option(inner)) => (**inner).clone(),
                (step, ty) => self.part(&ty.to_string(), step),
            };
        }
        super::lower::convert(&at, Span { start: 0, end: 0 })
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
            Projection::Index(_) => unreachable!("an index step goes into an array"),
        }
    }

    /// Whether the value at `place` holds counted objects.
    fn place_counts(&self, place: &Place) -> bool {
        holds_counts(&self.place_ty(place), self.checked)
    }

    /// Splits `p = f(p)`, a counted place written with a value computed
    /// from it, into `t = f(p); p = t`, so what `p` held before can be let
    /// go of between the two.
    fn split_self_reads(&mut self) {
        for b in 0..self.body.blocks.len() {
            let statements = std::mem::take(&mut self.body.blocks[b].statements);
            let mut out = Vec::with_capacity(statements.len());
            for statement in statements {
                let Statement::Assign(dst, rvalue) = &statement else {
                    out.push(statement);
                    continue;
                };
                let same_place = matches!(rvalue, Rvalue::Use(Operand::Place(p)) if p == dst);
                if same_place
                    || !rvalue_reads(rvalue).contains(&dst.local)
                    || !self.place_counts(dst)
                {
                    out.push(statement);
                    continue;
                }
                let ty = self.place_ty(dst);
                let counted = holds_counts(&ty, self.checked);
                self.body.locals.push(LocalDecl {
                    ty,
                    name: None,
                    counted,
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
        live.extend(terminator_reads(&block.terminator).filter(|l| self.owned(*l)));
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
        live.extend(
            statement_reads(statement)
                .into_iter()
                .filter(|l| self.owned(*l)),
        );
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
            // What the terminator reads or defines and no successor needs.
            let block = &self.body.blocks[b];
            let mut ending = self.before_terminator(block, live_in);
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
        statement: Statement,
        after: &HashSet<Local>,
        out: &mut Vec<Statement>,
    ) {
        let Statement::Assign(dst, mut rvalue) = statement else {
            out.push(statement);
            return;
        };
        let reads = statement_reads(&Statement::Assign(dst.clone(), rvalue.clone()));
        let mut moved = Vec::new();
        for operand in stored_operands(&mut rvalue) {
            let Operand::Place(p) = operand else {
                continue;
            };
            let local = p.local;
            let last = p.projection.is_empty()
                && self.owned(local)
                && local != dst.local
                && !after.contains(&local)
                && reads.iter().filter(|l| **l == local).count() == 1;
            if last {
                *operand = Operand::Move(local);
                moved.push(local);
            } else if self.place_counts(p) {
                out.push(Statement::Retain(p.clone()));
            }
        }
        if !dst.projection.is_empty() && self.place_counts(&dst) {
            out.push(Statement::Release(dst.clone()));
        }
        let mut ending: Vec<Local> = reads
            .into_iter()
            .chain(dst.projection.is_empty().then_some(dst.local))
            .filter(|l| l.0 != 0 && self.owned(*l) && !after.contains(l) && !moved.contains(l))
            .collect();
        ending.sort();
        ending.dedup();
        out.push(Statement::Assign(dst, rvalue));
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

/// What `block`'s unwind block needs live, if it has one.
fn unwind_live<'l>(block: &Block, live_in: &'l [HashSet<Local>]) -> Option<&'l HashSet<Local>> {
    block.unwind.map(|u| &live_in[u.0 as usize])
}

/// The operands a store keeps: a copied value or an aggregate's parts.
fn stored_operands(rvalue: &mut Rvalue) -> Vec<&mut Operand> {
    match rvalue {
        Rvalue::Use(operand) => vec![operand],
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
        Terminator::Call { next, .. } => swap(next),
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

/// The local a statement assigns whole, if any.
fn defined(statement: &Statement) -> Option<Local> {
    match statement {
        Statement::Assign(place, _) if place.projection.is_empty() => Some(place.local),
        _ => None,
    }
}

/// Every local a statement reads, once per mention.
pub(super) fn statement_reads(statement: &Statement) -> Vec<Local> {
    match statement {
        Statement::Assign(place, rvalue) => {
            let mut reads = rvalue_reads(rvalue);
            // Writing into part of a local reads the rest of it.
            if !place.projection.is_empty() {
                reads.extend(place_reads(place));
            }
            reads
        }
        Statement::Retain(place) | Statement::Release(place) => place_reads(place).collect(),
    }
}

/// Every local an rvalue reads, once per mention.
pub(super) fn rvalue_reads(rvalue: &Rvalue) -> Vec<Local> {
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, _, a) | Rvalue::Cast(a, _) | Rvalue::Text(a, _) => {
            operand_reads(a).collect()
        }
        Rvalue::Binary(_, _, a, b) | Rvalue::Repeat(a, b) | Rvalue::Concat(a, b) => {
            operand_reads(a).chain(operand_reads(b)).collect()
        }
        Rvalue::Aggregate(_, operands) => operands.iter().flat_map(operand_reads).collect(),
        Rvalue::Len(place) => place_reads(place).collect(),
    }
}

/// The locals an operand reads.
pub(super) fn operand_reads(operand: &Operand) -> Box<dyn Iterator<Item = Local> + '_> {
    match operand {
        Operand::Place(place) => Box::new(place_reads(place)),
        Operand::Move(local) => Box::new(std::iter::once(*local)),
        Operand::Const(_) => Box::new(std::iter::empty()),
    }
}

/// A place's local, then the locals its indexes read.
pub(super) fn place_reads(place: &Place) -> impl Iterator<Item = Local> + '_ {
    std::iter::once(place.local).chain(index_reads(place))
}

/// The locals a place's indexes read.
fn index_reads(place: &Place) -> impl Iterator<Item = Local> + '_ {
    place.projection.iter().filter_map(|step| match step {
        Projection::Index(at) => Some(*at),
        _ => None,
    })
}

/// The locals a terminator reads.
pub(super) fn terminator_reads(terminator: &Terminator) -> Box<dyn Iterator<Item = Local> + '_> {
    match terminator {
        Terminator::Branch { cond, .. } => operand_reads(cond),
        Terminator::Call { args, .. } => Box::new(args.iter().flat_map(operand_reads)),
        Terminator::SwitchVariant { place, .. } => Box::new(place_reads(place)),
        Terminator::Return => Box::new(std::iter::once(Local(0))),
        Terminator::Panic(message) => operand_reads(message),
        Terminator::Goto(_) | Terminator::Unreachable | Terminator::Resume => {
            Box::new(std::iter::empty())
        }
    }
}

#[cfg(test)]
#[path = "count_tests.rs"]
mod tests;
