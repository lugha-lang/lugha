//! Borrowed copies, found before counting: a local assigned once by a copy
//! of a place (`w = l.words[i]`) borrows from the local the place is in
//! when neither changes while the copy is alive. The source still holds
//! the value then, so the copy needs no holder of its own: counting gives
//! it no `retain` and no `release`, and keeps the source live while the
//! copy is read, as for a `match` arm's borrowing bindings. Storing the
//! copy elsewhere still retains.

use super::reads::{statement_reads, terminator_reads};
use super::{Block, Body, Local, Operand, Place, Projection, Rvalue, Statement, Terminator, Ty};

/// Marks every copy in `body` that may borrow (`LocalDecl::borrows`).
pub(super) fn borrow_copies(body: &mut Body) {
    let mut found = Vec::new();
    for block in &body.blocks {
        for statement in &block.statements {
            if let Statement::Assign(dst, Rvalue::Use(Operand::Place(src))) = statement
                && dst.projection.is_empty()
                && let Some(from) = source(body, dst.local, src)
                && writes(body, dst.local) == 1
                && !lent(body, dst.local)
                && unchanged_while_read(body, dst.local, from)
            {
                found.push((dst.local, from));
            }
        }
    }
    // A copy of a copy that borrows would need that one's source kept
    // live too: the outer one holds its own.
    let copies: Vec<Local> = found.iter().map(|(c, _)| *c).collect();
    for (copy, from) in found {
        if !copies.contains(&from) {
            body.locals[copy.0 as usize].borrows = Some(from);
        }
    }
}

/// The local `copy`, a counted local of its own, may borrow from: the one
/// `src` is in, when that is a local or parameter whose value stays put.
fn source(body: &Body, copy: Local, src: &Place) -> Option<Local> {
    let from = src.local;
    let decl = &body.locals[copy.0 as usize];
    let ok = decl.counted
        && decl.borrows.is_none()
        && copy.0 > body.params
        && from != copy
        && from.0 != 0
        // Not one borrowing already, nor one a binding borrows from: a
        // source must own what it holds, so reading it keeps it.
        && body.locals[from.0 as usize].borrows.is_none()
        && !body.locals.iter().any(|l| l.borrows == Some(copy))
        // A lent parameter gives its value back changed.
        && !body.mutable.contains(&from)
        // Captures are never written, and a closure's own environment,
        // its parameter, is held by its caller for the whole call; any
        // other environment is an object some other value may let go of.
        && (from.0 <= body.params && !body.owns(from)
            || !matches!(body.locals[from.0 as usize].ty, Ty::Env(_))
                && !src.projection.iter().any(|p| matches!(p, Projection::Capture { .. })));
    ok.then_some(from)
}

/// How many statements and calls write into `local` or a place inside it.
fn writes(body: &Body, local: Local) -> usize {
    let mut n = 0;
    for block in &body.blocks {
        n += block
            .statements
            .iter()
            .filter(|s| writes_into(s, local))
            .count();
        n += usize::from(call_writes(&block.terminator, local));
    }
    n
}

/// Whether some call lends `local`, or a place inside it, as `mut`.
fn lent(body: &Body, local: Local) -> bool {
    body.blocks.iter().any(|b| match &b.terminator {
        Terminator::Call { args, mutable, .. } => mutable
            .iter()
            .any(|&i| matches!(args.get(i as usize), Some(Operand::Place(p)) if p.local == local)),
        _ => false,
    })
}

/// Whether `statement` writes into `local` or a place inside it.
fn writes_into(statement: &Statement, local: Local) -> bool {
    match statement {
        Statement::Assign(place, rvalue) => {
            place.local == local || matches!(rvalue, Rvalue::Pop(p, _, _) if p.local == local)
        }
        Statement::Push(place, _, _) | Statement::Set(place, _) | Statement::Clear(place, _) => {
            place.local == local
        }
        Statement::Swap(a, b) => a.local == local || b.local == local,
        // Counting adds these later; none is here yet.
        Statement::Retain(_) | Statement::Release(_) | Statement::ReleaseExcept(..) => false,
    }
}

/// Whether `terminator` is a call writing `local`: its result, or a `mut`
/// argument inside it.
fn call_writes(terminator: &Terminator, local: Local) -> bool {
    let Terminator::Call {
        dest,
        args,
        mutable,
        ..
    } = terminator
    else {
        return false;
    };
    *dest == local
        || mutable
            .iter()
            .any(|&i| matches!(args.get(i as usize), Some(Operand::Place(p)) if p.local == local))
}

/// Whether nothing writes `from` at a point after which `copy` is still
/// read, and, when `from` owns what it holds, whether it is itself still
/// read there: borrowing never makes a source live longer, since letting
/// go of it may let go of something else a program can see go, such as a
/// channel's last receiving end.
fn unchanged_while_read(body: &Body, copy: Local, from: Local) -> bool {
    let copy_in = live(body, copy);
    let from_in = live(body, from);
    let owns = body.owns(from);
    body.blocks.iter().all(|block| {
        let mut later = live_out(block, &copy_in);
        let mut kept = live_out(block, &from_in);
        let outlived = |later: bool, kept: bool| later && owns && !kept;
        if (call_writes(&block.terminator, from) && later) || outlived(later, kept) {
            return false;
        }
        later |= terminator_reads(&block.terminator).any(|l| l == copy);
        kept |= terminator_reads(&block.terminator).any(|l| l == from);
        if outlived(later, kept) {
            return false;
        }
        for statement in block.statements.iter().rev() {
            if writes_into(statement, from) && later {
                return false;
            }
            if defines(statement, copy) {
                later = false;
            }
            if defines(statement, from) {
                kept = false;
            }
            later |= statement_reads(statement).contains(&copy);
            kept |= statement_reads(statement).contains(&from);
            if outlived(later, kept) {
                return false;
            }
        }
        true
    })
}

/// Whether `statement` assigns `local` whole.
fn defines(statement: &Statement, local: Local) -> bool {
    matches!(statement, Statement::Assign(p, _) if p.local == local && p.projection.is_empty())
}

/// Whether `copy` is read after `block`, on some path.
fn live_out(block: &Block, live_in: &[bool]) -> bool {
    block.successors().iter().any(|s| live_in[s.0 as usize])
}

/// For each block, whether `copy` is read on some path from its start
/// before it is assigned again.
fn live(body: &Body, copy: Local) -> Vec<bool> {
    let mut live_in = vec![false; body.blocks.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for (b, block) in body.blocks.iter().enumerate().rev() {
            let mut live = live_out(block, &live_in);
            if matches!(&block.terminator, Terminator::Call { dest, .. } if *dest == copy) {
                live = false;
            }
            live |= terminator_reads(&block.terminator).any(|l| l == copy);
            for statement in block.statements.iter().rev() {
                if defines(statement, copy) {
                    live = false;
                }
                live |= statement_reads(statement).contains(&copy);
            }
            if live != live_in[b] {
                live_in[b] = live;
                changed = true;
            }
        }
    }
    live_in
}

#[cfg(test)]
#[path = "borrow_tests.rs"]
mod tests;
