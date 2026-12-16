//! The counting pass's part in handing over and borrowing: a call of an
//! owning instance takes each kept argument the caller is done with as a
//! move, and a retained copy of the others; a borrowing binding's reads
//! keep the local it borrows from live.

use std::collections::HashSet;

use super::Pass;
use crate::mir::reads::terminator_reads;
use crate::mir::{Callee, Local, Operand, Statement, Terminator};

impl Pass<'_, '_> {
    /// The owned locals among `reads`, and the owned locals the borrowing
    /// bindings among them borrow from.
    pub(super) fn live_reads(&self, reads: impl IntoIterator<Item = Local>) -> Vec<Local> {
        let mut out = Vec::new();
        for l in reads {
            let source = self.body.locals[l.0 as usize].borrows;
            for l in std::iter::once(l).chain(source) {
                if self.owned(l) && !out.contains(&l) {
                    out.push(l);
                }
            }
        }
        out
    }

    /// Hands block `b`'s call of an owning instance its kept arguments: a
    /// local the caller is done with moves; anything else is retained just
    /// before the call. Gives the locals moved.
    pub(super) fn hand_over(&mut self, b: usize, live_in: &[HashSet<Local>]) -> Vec<Local> {
        let block = &self.body.blocks[b];
        let Terminator::Call {
            callee: Callee::Own { kept, .. },
            args,
            ..
        } = &block.terminator
        else {
            return Vec::new();
        };
        // Needed after the call, by a successor or by the unwind path.
        let needed: HashSet<Local> = (block.successors().into_iter())
            .flat_map(|s| live_in[s.0 as usize].iter().copied())
            .collect();
        let reads: Vec<Local> = terminator_reads(&block.terminator).collect();
        let mut moves = Vec::new();
        let mut retains = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let Operand::Place(p) = arg else {
                continue;
            };
            if !kept.get(i).copied().unwrap_or(false) {
                continue;
            }
            let last = p.projection.is_empty()
                && self.owned(p.local)
                && !needed.contains(&p.local)
                && reads.iter().filter(|l| **l == p.local).count() == 1;
            if last {
                moves.push((i, p.local));
            } else if self.place_counts(p) {
                retains.push(Statement::Retain(p.clone()));
            }
        }
        let block = &mut self.body.blocks[b];
        block.statements.extend(retains);
        let Terminator::Call { args, .. } = &mut block.terminator else {
            unreachable!("matched as a call above")
        };
        for &(i, local) in &moves {
            args[i] = Operand::Move(local);
        }
        moves.into_iter().map(|(_, l)| l).collect()
    }
}
