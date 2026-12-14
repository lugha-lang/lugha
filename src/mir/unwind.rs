//! Cleanup for panics, the counting pass's last step. At each place that
//! can panic, the owned locals holding a value are what a compiled frame
//! lets go of as it unwinds. A block is split where that set changes, so
//! every place in a block that can panic holds the same; each distinct set
//! gets one cleanup block, `release …; resume`, which those blocks name as
//! their unwind block.

use std::collections::HashMap;

use super::{
    BinOp, Block, BlockId, Body, Local, Operand, Place, Projection, Rvalue, Statement, Terminator,
    Ty, UnOp,
};

/// Whether `statement` can panic: integer arithmetic (overflow, division
/// by zero), an index (out of bounds), or `[v; n]` (a negative count).
pub(super) fn may_panic(statement: &Statement) -> bool {
    match statement {
        Statement::Assign(place, rvalue) => indexes(place) || rvalue_may_panic(rvalue),
        Statement::Retain(place) | Statement::Release(place) => indexes(place),
    }
}

/// Whether `terminator` can panic: a call, or `panic` itself.
pub(super) fn terminator_may_panic(terminator: &Terminator) -> bool {
    matches!(terminator, Terminator::Call { .. } | Terminator::Panic(_))
}

fn rvalue_may_panic(rvalue: &Rvalue) -> bool {
    let operand = |o: &Operand| matches!(o, Operand::Place(p) if indexes(p));
    match rvalue {
        Rvalue::Binary(op, Ty::Int(_), a, b) => {
            matches!(
                op,
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem
            ) || operand(a)
                || operand(b)
        }
        Rvalue::Unary(UnOp::Neg, Ty::Int(_), _) | Rvalue::Repeat(..) => true,
        Rvalue::Use(a) | Rvalue::Unary(_, _, a) | Rvalue::Cast(a, _) | Rvalue::Text(a, _) => {
            operand(a)
        }
        Rvalue::Binary(_, _, a, b) | Rvalue::Concat(a, b) => operand(a) || operand(b),
        Rvalue::Aggregate(_, operands) => operands.iter().any(operand),
        Rvalue::Len(place) => indexes(place),
    }
}

/// Whether reaching `place` goes through an index.
fn indexes(place: &Place) -> bool {
    place
        .projection
        .iter()
        .any(|step| matches!(step, Projection::Index(_)))
}

/// What a statement does to the set of owned locals holding a value.
pub(super) fn step_held(statement: &Statement, owned: impl Fn(Local) -> bool, held: &mut [bool]) {
    match statement {
        Statement::Assign(place, rvalue) => {
            for operand in moved(rvalue) {
                held[operand.0 as usize] = false;
            }
            if place.projection.is_empty() && owned(place.local) {
                held[place.local.0 as usize] = true;
            }
        }
        Statement::Release(place) if place.projection.is_empty() => {
            held[place.local.0 as usize] = false;
        }
        Statement::Retain(_) | Statement::Release(_) => {}
    }
}

/// The locals an rvalue moves.
fn moved(rvalue: &Rvalue) -> Vec<Local> {
    let operands: Vec<&Operand> = match rvalue {
        Rvalue::Use(a) => vec![a],
        Rvalue::Aggregate(_, operands) => operands.iter().collect(),
        _ => Vec::new(),
    };
    operands
        .into_iter()
        .filter_map(|o| match o {
            Operand::Move(local) => Some(*local),
            _ => None,
        })
        .collect()
}

/// Adds unwind blocks to `body`, whose counting is done.
pub(super) fn add_cleanup(body: &mut Body) {
    let owned = |locals: &[super::LocalDecl], params: u32, l: Local| {
        locals[l.0 as usize].counted && (l.0 == 0 || l.0 > params)
    };
    let (locals, params) = (body.locals.clone(), body.params);
    let owned = |l: Local| owned(&locals, params, l);
    let entry = held_on_entry(body, owned);
    let mut cleanup: HashMap<Vec<Local>, BlockId> = HashMap::new();
    let mut work: Vec<(usize, Vec<bool>)> = entry
        .into_iter()
        .enumerate()
        .filter_map(|(b, e)| e.map(|e| (b, e)))
        .collect();
    while let Some((b, mut held)) = work.pop() {
        let mut set: Option<Vec<Local>> = None;
        let mut split = None;
        for (i, statement) in body.blocks[b].statements.iter().enumerate() {
            if may_panic(statement) {
                let here = holding(&held);
                match &set {
                    None => set = Some(here),
                    Some(s) if *s != here => {
                        split = Some((i, held.clone()));
                        break;
                    }
                    Some(_) => {}
                }
            }
            step_held(statement, owned, &mut held);
        }
        if split.is_none() && terminator_may_panic(&body.blocks[b].terminator) {
            let here = holding(&held);
            match &set {
                None => set = Some(here),
                Some(s) if *s != here => {
                    split = Some((body.blocks[b].statements.len(), held.clone()))
                }
                Some(_) => {}
            }
        }
        if let Some((at, held_there)) = split {
            let rest = body.blocks[b].statements.split_off(at);
            let next = BlockId(body.blocks.len() as u32);
            let terminator =
                std::mem::replace(&mut body.blocks[b].terminator, Terminator::Goto(next));
            body.blocks.push(Block {
                statements: rest,
                terminator,
                unwind: None,
            });
            work.push((next.0 as usize, held_there));
        }
        if let Some(set) = set.filter(|s| !s.is_empty()) {
            let target = *cleanup.entry(set.clone()).or_insert_with(|| {
                body.blocks.push(Block {
                    statements: set
                        .iter()
                        .map(|l| Statement::Release(Place::local(*l)))
                        .collect(),
                    terminator: Terminator::Resume,
                    unwind: None,
                });
                BlockId(body.blocks.len() as u32 - 1)
            });
            body.blocks[b].unwind = Some(target);
        }
    }
}

/// The locals `held` marks, in order.
fn holding(held: &[bool]) -> Vec<Local> {
    (0..held.len())
        .filter(|&i| held[i])
        .map(|i| Local(i as u32))
        .collect()
}

/// Which owned locals hold a value on entry to each block control reaches;
/// every path into a block agrees, as counting leaves it.
fn held_on_entry(body: &Body, owned: impl Fn(Local) -> bool) -> Vec<Option<Vec<bool>>> {
    let mut entry: Vec<Option<Vec<bool>>> = vec![None; body.blocks.len()];
    entry[0] = Some(vec![false; body.locals.len()]);
    let mut work = vec![0usize];
    while let Some(b) = work.pop() {
        let mut held = entry[b].clone().expect("a block is worked on once reached");
        for statement in &body.blocks[b].statements {
            step_held(statement, &owned, &mut held);
        }
        if let Terminator::Call { dest, .. } = &body.blocks[b].terminator
            && owned(*dest)
        {
            held[dest.0 as usize] = true;
        }
        for next in body.blocks[b].terminator.successors() {
            let n = next.0 as usize;
            if entry[n].is_none() {
                entry[n] = Some(held.clone());
                work.push(n);
            }
        }
    }
    entry
}

/// Renumbers `body`'s blocks in the order control first reaches them from
/// `bb0`, so split-off blocks sit after the block they came from and
/// cleanup blocks come last.
pub(super) fn renumber(body: &mut Body) {
    let count = body.blocks.len();
    let mut order: Vec<usize> = vec![0];
    let mut index: Vec<Option<u32>> = vec![None; count];
    index[0] = Some(0);
    let mut i = 0;
    // Ordinary edges first, then unwind edges, so cleanup comes last.
    for unwind_pass in [false, true] {
        if unwind_pass {
            i = 0;
        }
        while i < order.len() {
            let block = &body.blocks[order[i]];
            let next = if unwind_pass {
                block.unwind.into_iter().collect()
            } else {
                block.terminator.successors()
            };
            for n in next {
                let n = n.0 as usize;
                if index[n].is_none() {
                    index[n] = Some(order.len() as u32);
                    order.push(n);
                }
            }
            i += 1;
        }
    }
    let new = |b: BlockId| BlockId(index[b.0 as usize].expect("every block is reached"));
    let mut old: Vec<Option<Block>> = std::mem::take(&mut body.blocks)
        .into_iter()
        .map(Some)
        .collect();
    body.blocks = order
        .iter()
        .map(|&b| {
            let mut block = old[b].take().expect("each block is placed once");
            block.unwind = block.unwind.map(new);
            renumber_terminator(&mut block.terminator, &new);
            block
        })
        .collect();
}

/// Points every edge of `terminator` at its block's new number.
fn renumber_terminator(terminator: &mut Terminator, new: &impl Fn(BlockId) -> BlockId) {
    match terminator {
        Terminator::Goto(b) => *b = new(*b),
        Terminator::Branch { then, else_, .. } => {
            *then = new(*then);
            *else_ = new(*else_);
        }
        Terminator::Call { next, .. } => *next = new(*next),
        Terminator::SwitchVariant {
            targets, otherwise, ..
        } => {
            targets.iter_mut().for_each(|(_, _, b)| *b = new(*b));
            *otherwise = new(*otherwise);
        }
        Terminator::Return
        | Terminator::Unreachable
        | Terminator::Resume
        | Terminator::Panic(_) => {}
    }
}
