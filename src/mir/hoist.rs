//! Owning arrays once per loop.
//!
//! A write through an array tests whether the array is shared first, and
//! copies it if so: copy-on-write. When nothing in a loop can share an
//! array the loop writes through, it can be made unique once, before the
//! loop, and the loop's writes then skip the test: it can't fail.
//!
//! An array can't be shared again inside a loop when the loop never
//! copies it whole (a read, a `retain`, an argument), moves it, lends it
//! whole, replaces it, or does any of these to a value holding it (the
//! struct a field path goes through). Reading, writing, counting or
//! lending its elements, its length, and pushing to it, popping from it
//! or clearing it all leave it unique. An array inside another, `grid[i]`,
//! is hoisted too when its index is a local the loop never changes and
//! every array on its way is kept as well; any two indexes are taken to
//! name the same element, so a row copied whole through another index
//! stops it.

use std::collections::HashSet;

use super::{
    Block, BlockId, Body, Callee, Operand, Place, Projection, Rvalue, Statement, Terminator,
};

/// An array made unique before a loop, whose writes then need no test.
#[derive(Debug, Clone, PartialEq)]
pub struct Hoist {
    /// The block control enters the loop from, at whose end the array is
    /// made unique.
    pub before: BlockId,
    /// The array: a local, a field path into one, or an element of such
    /// an array at an index the loop never changes.
    pub place: Place,
    /// The loop's blocks, in which writes through it skip the test.
    pub blocks: Vec<BlockId>,
    /// The source offset of the loop's first write through it, its
    /// index's `[`: where a copy made before the loop is reported.
    pub at: usize,
}

/// The arrays `body`'s loops can own once each; `is_array` says whether a
/// place holds an array. Inner loops come before the loops around them.
pub fn hoists(body: &Body, mut is_array: impl FnMut(&Place) -> bool) -> Vec<Hoist> {
    let mut found = Vec::new();
    for (head, blocks) in loops(body) {
        let Some(before) = entry(body, head, &blocks) else {
            continue;
        };
        let mut candidates: Vec<(Place, usize)> = Vec::new();
        let mut in_order: Vec<BlockId> = blocks.iter().copied().collect();
        in_order.sort_by_key(|b| b.0);
        for b in &in_order {
            for place in written(&body.blocks[b.0 as usize]) {
                for (path, at) in array_paths(place) {
                    let known = candidates.iter().any(|(p, _)| same_array(p, &path));
                    if !known && is_array(&path) {
                        candidates.push((path, at));
                    }
                }
            }
        }
        let loop_blocks = || blocks.iter().map(|b| &body.blocks[b.0 as usize]);
        for (place, at) in candidates {
            // Every array on the way kept, each index the same throughout.
            let kept = (array_paths(&place).into_iter().map(|(p, _)| p))
                .chain(std::iter::once(place.clone()))
                .all(|array| loop_blocks().all(|b| keeps(b, &array)));
            let steady = (place.projection.iter()).all(|step| match step {
                Projection::Index(i, _, _) => loop_blocks().all(|b| !assigns(b, *i)),
                _ => true,
            });
            if kept && steady {
                found.push(Hoist {
                    before,
                    place,
                    blocks: in_order.clone(),
                    at,
                });
            }
        }
    }
    found
}

/// Each loop: its head, and its blocks (the head included). A loop is
/// found by an edge back to a block that dominates where it comes from.
fn loops(body: &Body) -> Vec<(BlockId, HashSet<BlockId>)> {
    let n = body.blocks.len();
    let preds = predecessors(body);
    let dom = dominators(body, &preds);
    let mut found: Vec<(BlockId, HashSet<BlockId>)> = Vec::new();
    for (from, block) in body.blocks.iter().enumerate() {
        for to in block.terminator.successors() {
            if !dom[from].contains(&(to.0 as usize)) {
                continue;
            }
            // Every block reaching `from` without passing the head.
            let mut blocks: HashSet<BlockId> = HashSet::from([to, BlockId(from as u32)]);
            let mut work = vec![from];
            while let Some(b) = work.pop() {
                if b == to.0 as usize {
                    continue;
                }
                for &p in &preds[b] {
                    if p < n && blocks.insert(BlockId(p as u32)) {
                        work.push(p);
                    }
                }
            }
            match found.iter_mut().find(|(head, _)| *head == to) {
                Some((_, all)) => all.extend(blocks),
                None => found.push((to, blocks)),
            }
        }
    }
    found.sort_by_key(|(_, blocks)| blocks.len());
    found
}

/// Each block's predecessors, by index, through terminators only: a
/// cleanup block never leads back into a loop.
fn predecessors(body: &Body) -> Vec<Vec<usize>> {
    let mut preds = vec![Vec::new(); body.blocks.len()];
    for (b, block) in body.blocks.iter().enumerate() {
        for s in block.terminator.successors() {
            preds[s.0 as usize].push(b);
        }
    }
    preds
}

/// Each block's dominators, by index, itself included; a block control
/// never reaches is dominated by nothing.
fn dominators(body: &Body, preds: &[Vec<usize>]) -> Vec<HashSet<usize>> {
    let n = body.blocks.len();
    let all: HashSet<usize> = (0..n).collect();
    let mut dom = vec![all; n];
    dom[0] = HashSet::from([0]);
    let mut changed = true;
    while changed {
        changed = false;
        for b in 1..n {
            let mut new: Option<HashSet<usize>> = None;
            for &p in &preds[b] {
                new = Some(match new {
                    None => dom[p].clone(),
                    Some(set) => set.intersection(&dom[p]).copied().collect(),
                });
            }
            let mut new = new.unwrap_or_default();
            new.insert(b);
            if new != dom[b] {
                dom[b] = new;
                changed = true;
            }
        }
    }
    dom
}

/// The one block outside the loop that enters it, by a `goto` to its
/// head: where the arrays are made unique. `None` when there are others.
fn entry(body: &Body, head: BlockId, blocks: &HashSet<BlockId>) -> Option<BlockId> {
    let mut outside = body.blocks.iter().enumerate().filter(|(b, block)| {
        !blocks.contains(&BlockId(*b as u32)) && block.terminator.successors().contains(&head)
    });
    let (b, block) = outside.next()?;
    if outside.next().is_some() || block.terminator != Terminator::Goto(head) {
        return None;
    }
    Some(BlockId(b as u32))
}

/// The places a block writes through.
fn written(block: &Block) -> Vec<&Place> {
    let mut places = Vec::new();
    for statement in &block.statements {
        match statement {
            Statement::Assign(place, _)
            | Statement::Push(place, _, _)
            | Statement::Clear(place, _) => places.push(place),
            Statement::Swap(a, b) => places.extend([a, b]),
            _ => {}
        }
    }
    if let Terminator::Call { args, mutable, .. } = &block.terminator {
        for &i in mutable {
            if let Some(Operand::Place(place)) = args.get(i as usize) {
                places.push(place);
            }
        }
    }
    places
}

/// The arrays a write to `place` goes through, outermost first, each
/// reached by fields and indexes alone, with where a copy of it is
/// reported: its index's `[`, or for an array inside another, where the
/// written expression starts, as a copy made at the write names it.
fn array_paths(place: &Place) -> Vec<(Place, usize)> {
    let mut paths = Vec::new();
    for (n, step) in place.projection.iter().enumerate() {
        match step {
            Projection::Field { .. } => {}
            Projection::Index(_, open, start) => {
                let path = Place {
                    local: place.local,
                    projection: place.projection[..n].to_vec(),
                };
                let inside = paths.is_empty();
                paths.push((path, if inside { *open } else { *start }));
            }
            _ => break,
        }
    }
    paths
}

/// Whether `a` and `b` are the same array's path: the same steps, an
/// index by the same local wherever it was written.
pub fn same_array(a: &Place, b: &Place) -> bool {
    a.local == b.local
        && a.projection.len() == b.projection.len()
        && (a.projection.iter().zip(&b.projection)).all(|pair| match pair {
            (Projection::Index(x, _, _), Projection::Index(y, _, _)) => x == y,
            (x, y) => x == y,
        })
}

/// Whether `block` gives local `local` a new value.
fn assigns(block: &Block, local: super::Local) -> bool {
    let dest = match &block.terminator {
        Terminator::Call { dest, .. } => *dest == local,
        _ => false,
    };
    dest || written(block).iter().any(|p| p.local == local)
}

/// How a place mentioned relates to the array's.
#[derive(PartialEq)]
enum Relation {
    /// The array itself.
    Same,
    /// A value holding the array: the array is part of it.
    Holds,
    /// Part of the array: an element, or inside one.
    Inside,
    /// Somewhere else.
    Apart,
}

fn relation(mentioned: &Place, array: &Place) -> Relation {
    if mentioned.local != array.local {
        return Relation::Apart;
    }
    let (m, a) = (&mentioned.projection, &array.projection);
    // Any two indexes may be equal: `grid[k]` may be `grid[i]`.
    let same = |x: &Projection, y: &Projection| match (x, y) {
        (Projection::Index(..), Projection::Index(..)) => true,
        (x, y) => x == y,
    };
    let common = m.iter().zip(a).take_while(|(x, y)| same(x, y)).count();
    match (common == m.len(), common == a.len()) {
        (true, true) => Relation::Same,
        (true, false) => Relation::Holds,
        (false, true) => Relation::Inside,
        (false, false) => Relation::Apart,
    }
}

/// Whether nothing `block` does can share `array` again.
fn keeps(block: &Block, array: &Place) -> bool {
    // Copied, counted or replaced whole: only its parts may be.
    let parts_only = |p: &Place| matches!(relation(p, array), Relation::Inside | Relation::Apart);
    let read = |o: &Operand| match o {
        Operand::Place(p) => parts_only(p),
        Operand::Move(l) => *l != array.local,
        Operand::Const(_) => true,
    };
    // Its length, or an element popped: it stays unique.
    let whole_ok = |p: &Place| parts_only(p) || relation(p, array) == Relation::Same;
    let statements = block.statements.iter().all(|s| match s {
        Statement::Assign(place, rvalue) => {
            parts_only(place)
                && match rvalue {
                    Rvalue::Len(p) | Rvalue::Pop(p, _, _) => whole_ok(p),
                    other => super::reads::rvalue_operands(other).into_iter().all(read),
                }
        }
        Statement::Retain(p) | Statement::Release(p) => parts_only(p),
        Statement::Swap(a, b) => parts_only(a) && parts_only(b),
        Statement::ReleaseExcept(l, p) => *l != array.local && parts_only(p),
        Statement::Push(p, value, _) => whole_ok(p) && read(value),
        Statement::Clear(p, _) => whole_ok(p),
        Statement::Set(p, value) => parts_only(p) && read(value),
    });
    statements
        && match &block.terminator {
            // Lent or copied whole, the array is the callee's to share; an
            // element lent `mut` is written in place.
            Terminator::Call { callee, args, .. } => {
                let callee_ok = match callee {
                    Callee::Value(p) => parts_only(p),
                    _ => true,
                };
                callee_ok && args.iter().all(read)
            }
            Terminator::Branch { cond, .. } => read(cond),
            Terminator::Panic(o) => read(o),
            Terminator::SwitchVariant { place, .. } => parts_only(place),
            _ => true,
        }
}

#[cfg(test)]
#[path = "hoist_tests.rs"]
mod tests;
