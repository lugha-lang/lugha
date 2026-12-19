//! Fusing a part's `retain` with the release of the value it is in:
//! `retain _3.Cons.1; _5 = _3.Cons.1; release _3` becomes
//! `_5 = _3.Cons.1; release _3 except _3.Cons.1`. The two mean the same,
//! but the one step can free a cell held by nothing else without counting
//! the part at all, which is how walking an unshared list counts nothing.

use super::{Body, Local, Operand, Place, Projection, Rvalue, Statement};

/// Fuses, in every block of `body`, each `retain P` with a later
/// `release R` of the local `P` is in, when nothing between them can
/// panic, count, or change `R`.
pub(super) fn fuse(body: &mut Body) {
    for block in &mut body.blocks {
        let mut i = 0;
        while i < block.statements.len() {
            if let Statement::Retain(part) = &block.statements[i]
                && along_boxes(part)
                && let Some(end) = release_of(&block.statements[i + 1..], part.local)
            {
                let part = part.clone();
                let local = part.local;
                block.statements[i + 1 + end] = Statement::ReleaseExcept(local, part);
                block.statements.remove(i);
                continue;
            }
            i += 1;
        }
    }
}

/// Whether `part` is inside its local by fields, payloads and interface
/// values only: an element moves with its index, and a capture is shared
/// with other closures.
fn along_boxes(part: &Place) -> bool {
    !part.projection.is_empty()
        && part.projection.iter().all(|p| {
            matches!(
                p,
                Projection::Field { .. } | Projection::Payload { .. } | Projection::Inside(_)
            )
        })
}

/// Where `release local` is in `rest`, if every statement before it is a
/// copy that can't panic and leaves `local` alone.
fn release_of(rest: &[Statement], local: Local) -> Option<usize> {
    for (at, statement) in rest.iter().enumerate() {
        match statement {
            Statement::Release(p) if p.local == local && p.projection.is_empty() => {
                return Some(at);
            }
            Statement::Assign(dst, rvalue)
                if dst.local != local && plain(dst) && copies(rvalue, local) => {}
            _ => return None,
        }
    }
    None
}

/// Whether `rvalue` only copies places without an index, and moves
/// nothing out of `local`: a use, or an aggregate or variant built so.
fn copies(rvalue: &Rvalue, local: Local) -> bool {
    let operand = |o: &Operand| match o {
        Operand::Const(_) => true,
        Operand::Place(p) => plain(p),
        Operand::Move(l) => *l != local,
    };
    match rvalue {
        Rvalue::Use(o) => operand(o),
        Rvalue::Aggregate(_, operands) => operands.iter().all(operand),
        _ => false,
    }
}

/// Whether reading `place` can't panic: it has no index.
fn plain(place: &Place) -> bool {
    !place
        .projection
        .iter()
        .any(|p| matches!(p, Projection::Index(..)))
}

#[cfg(test)]
#[path = "except_tests.rs"]
mod tests;
