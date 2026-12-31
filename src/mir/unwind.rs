//! Cleanup for panics, the counting pass's last step. At each place that
//! can panic, the owned locals holding a value are what a compiled frame
//! lets go of as it unwinds. A block is split where that set changes, so
//! every place in a block that can panic holds the same; each distinct set
//! gets one cleanup block, `release …; resume`, which those blocks name as
//! their unwind block.

use std::collections::{HashMap, HashSet};

use super::{
    BinOp, Block, BlockId, Body, Conversion, Local, NumberOp, Operand, Place, Projection, Rvalue,
    Statement, Terminator, Ty, UnOp,
};

/// Whether `statement` can panic: integer arithmetic (overflow, division
/// by zero), an index (out of bounds), or `[v; n]` (a negative count).
pub fn may_panic(statement: &Statement) -> bool {
    match statement {
        Statement::Assign(place, rvalue) => indexes(place) || rvalue_may_panic(rvalue),
        Statement::Retain(place)
        | Statement::Release(place)
        | Statement::ReleaseExcept(_, place)
        | Statement::Clear(place, _) => indexes(place),
        Statement::Push(place, value, _) | Statement::Set(place, value) => {
            indexes(place) || matches!(value, Operand::Place(p) if indexes(p))
        }
        Statement::Swap(a, b) => indexes(a) || indexes(b),
    }
}

/// Whether `terminator` can panic: a call, `panic` itself, or a
/// preemption point, where a cancelled task starts unwinding.
pub fn terminator_may_panic(terminator: &Terminator) -> bool {
    matches!(
        terminator,
        Terminator::Call { .. } | Terminator::Panic(_) | Terminator::Tick { .. }
    )
}

fn rvalue_may_panic(rvalue: &Rvalue) -> bool {
    let operand = |o: &Operand| matches!(o, Operand::Place(p) if indexes(p));
    match rvalue {
        Rvalue::Binary(op, Ty::Int(_), a, b, _) => {
            matches!(
                op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::Rem
                    | BinOp::Shl
                    | BinOp::Shr
            ) || operand(a)
                || operand(b)
        }
        // An out-of-range `slice` panics.
        Rvalue::Unary(UnOp::Neg, Ty::Int(_), ..) | Rvalue::Repeat(..) | Rvalue::Slice(..) => true,
        // A view's checks, and `copy_from`'s lengths, panic.
        Rvalue::ViewOf(..) | Rvalue::CopyFrom(..) => true,
        Rvalue::Use(a)
        | Rvalue::Unary(_, _, a, _)
        | Rvalue::Cast(a, _)
        | Rvalue::Text(a, _)
        | Rvalue::Debug(a, ..) => operand(a),
        Rvalue::Binary(_, _, a, b, _)
        | Rvalue::Concat(a, b)
        | Rvalue::Same(a, b)
        | Rvalue::HashChunk(a, b) => operand(a) || operand(b),
        Rvalue::Aggregate(_, operands) => operands.iter().any(operand),
        // Rounding to a type that can't hold the result panics.
        Rvalue::Number(NumberOp::Convert(how, _), _, operands, _) => {
            matches!(
                how,
                Conversion::Round | Conversion::Floor | Conversion::Ceil
            ) || operands.iter().any(operand)
        }
        Rvalue::Number(_, _, operands, _) => operands.iter().any(operand),
        Rvalue::ParseInt(a)
        | Rvalue::ParseFloat(a)
        | Rvalue::FromUtf8(a)
        | Rvalue::Closure(_, a)
        | Rvalue::Box(a, _)
        | Rvalue::Upcast(a, _)
        | Rvalue::Holds(a, _)
        | Rvalue::Bytes(a)
        | Rvalue::FromBytes(a)
        | Rvalue::CharOf(a)
        | Rvalue::Address(a)
        | Rvalue::ViewArray(a)
        | Rvalue::ToFloat(a, _)
        | Rvalue::RefNew(a, _)
        | Rvalue::RefGet(a)
        | Rvalue::Format(a, ..)
        | Rvalue::WeakNew(a)
        | Rvalue::WeakGet(a) => operand(a),
        Rvalue::Len(place) | Rvalue::Pop(place, _, _) => indexes(place),
        // Every constant was computed before `main` started.
        Rvalue::Global(_) | Rvalue::Included(_) | Rvalue::HashKey(_) => false,
    }
}

/// Whether reaching `place` goes through an index.
fn indexes(place: &Place) -> bool {
    place
        .projection
        .iter()
        .any(|step| matches!(step, Projection::Index(..)))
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
        Statement::ReleaseExcept(local, _) => held[local.0 as usize] = false,
        Statement::Push(_, Operand::Move(local), _) | Statement::Set(_, Operand::Move(local)) => {
            held[local.0 as usize] = false
        }
        Statement::Retain(_)
        | Statement::Release(_)
        | Statement::Push(..)
        | Statement::Set(..)
        | Statement::Clear(..)
        | Statement::Swap(..) => {}
    }
}

/// The locals an rvalue moves.
fn moved(rvalue: &Rvalue) -> Vec<Local> {
    let operands: Vec<&Operand> = match rvalue {
        Rvalue::Use(a)
        | Rvalue::Closure(_, a)
        | Rvalue::Box(a, _)
        | Rvalue::Upcast(a, _)
        | Rvalue::RefNew(a, _) => vec![a],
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

/// Adds cleanup to `body`, whose counting is done; `live_in` is what is
/// live on entry to each block before the counting added its releases.
/// A block whose lowering named an unwind chain keeps going there, through
/// a block releasing what the chain doesn't need.
pub(super) fn add_cleanup(body: &mut Body, live_in: &[HashSet<Local>]) {
    let owns: Vec<bool> = (0..body.locals.len())
        .map(|i| body.owns(Local(i as u32)))
        .collect();
    let owned = |l: Local| owns[l.0 as usize];
    let mut cleanup: HashMap<(Vec<Local>, Option<BlockId>), BlockId> = HashMap::new();
    let mut seen = vec![false; body.blocks.len()];
    seen[0] = true;
    // An owning instance holds the parameters it takes over.
    let mut start = vec![false; body.locals.len()];
    body.owned.iter().for_each(|l| start[l.0 as usize] = true);
    let mut work: Vec<(usize, Vec<bool>)> = vec![(0, start)];
    while let Some((b, mut held)) = work.pop() {
        let chain = body.blocks[b].unwind;
        let mut set: Option<Vec<Local>> = None;
        let mut split = None;
        for (i, statement) in body.blocks[b].statements.iter().enumerate() {
            if may_panic(statement) {
                let here = holding(&held);
                match &set {
                    None => set = Some(here),
                    Some(s) if *s != here => {
                        split = Some(i);
                        break;
                    }
                    Some(_) => {}
                }
            }
            step_held(statement, owned, &mut held);
        }
        // What a call hands over is the callee's, whether it panics or not.
        if split.is_none() {
            handed(&body.blocks[b].terminator).for_each(|l| held[l.0 as usize] = false);
        }
        if split.is_none() && terminator_may_panic(&body.blocks[b].terminator) {
            let here = holding(&held);
            match &set {
                None => set = Some(here),
                Some(s) if *s != here => split = Some(body.blocks[b].statements.len()),
                Some(_) => {}
            }
        }
        let mut reach = |work: &mut Vec<(usize, Vec<bool>)>, n: usize, state: Vec<bool>| {
            if n >= seen.len() {
                seen.resize(n + 1, false);
            }
            if !seen[n] {
                seen[n] = true;
                work.push((n, state));
            }
        };
        if let Some(at) = split {
            let rest = body.blocks[b].statements.split_off(at);
            let next = BlockId(body.blocks.len() as u32);
            let terminator =
                std::mem::replace(&mut body.blocks[b].terminator, Terminator::Goto(next));
            body.blocks.push(Block {
                statements: rest,
                terminator,
                unwind: chain,
            });
            reach(&mut work, next.0 as usize, held);
        } else {
            if let Terminator::Call { dest, .. } = &body.blocks[b].terminator
                && owned(*dest)
            {
                held[dest.0 as usize] = true;
            }
            for next in body.blocks[b].terminator.successors() {
                reach(&mut work, next.0 as usize, held.clone());
            }
        }
        body.blocks[b].unwind = None;
        let Some(set) = set else { continue };
        // What the chain reads it lets go of itself; the rest goes here.
        let needed = |l: &Local| chain.is_some_and(|c| live_in[c.0 as usize].contains(l));
        let (kept, released): (Vec<Local>, Vec<Local>) = set.into_iter().partition(needed);
        if let Some(c) = chain {
            let mut state = vec![false; body.locals.len()];
            kept.iter().for_each(|l| state[l.0 as usize] = true);
            reach(&mut work, c.0 as usize, state);
        }
        body.blocks[b].unwind = match (released.is_empty(), chain) {
            (true, chain) => chain,
            (false, chain) => Some(*cleanup.entry((released.clone(), chain)).or_insert_with(
                || {
                    body.blocks.push(Block {
                        statements: released
                            .iter()
                            .map(|l| Statement::Release(Place::local(*l)))
                            .collect(),
                        terminator: chain.map_or(Terminator::Resume, Terminator::Goto),
                        unwind: None,
                    });
                    BlockId(body.blocks.len() as u32 - 1)
                },
            )),
        };
    }
}

/// The locals a call of an owning instance moves into it.
pub(super) fn handed(terminator: &Terminator) -> impl Iterator<Item = Local> + '_ {
    let args = match terminator {
        Terminator::Call {
            callee: super::Callee::Own { .. },
            args,
            ..
        } => args.as_slice(),
        _ => &[],
    };
    args.iter().filter_map(|a| match a {
        Operand::Move(l) => Some(*l),
        _ => None,
    })
}

/// The locals `held` marks, in order.
fn holding(held: &[bool]) -> Vec<Local> {
    (0..held.len())
        .filter(|&i| held[i])
        .map(|i| Local(i as u32))
        .collect()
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
            // Past the ordinary edges, a chain's own blocks follow it.
            let next = if unwind_pass {
                block.successors()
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
        Terminator::Call { next, .. }
        | Terminator::Tick { next }
        | Terminator::Catch { next, .. } => *next = new(*next),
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
