//! Lowering `defer`. A `defer` emits nothing where it is written: it joins
//! its block's pending list, with the names in scope there. Every way out
//! of the block lowers the pending ones inline, innermost block first and
//! last first. A panic runs them too: each `defer` reached gets an unwind
//! chain, its statement followed by a jump to the chain of the one before
//! it (or `resume`), and code lowered while it is pending names that chain
//! as its unwind block.

use super::lower::Lowerer;
use super::lower_expr::Value;
use super::{BlockId, Local, Operand, Rvalue, Terminator, Unsupported};
use crate::ast::{Expr, Stmt};

/// A `defer` reached in a block being lowered.
#[derive(Clone)]
pub(super) struct Deferred {
    stmt: Stmt,
    /// The names in scope at the `defer`: a later `let` may shadow one.
    scopes: Vec<Vec<(String, Local)>>,
    /// The head of this `defer`'s unwind chain; `None` inside a chain.
    chain: Option<BlockId>,
    /// Where a panic went before this `defer` was reached: a panic in its
    /// own statement runs only the defers reached before it.
    before: Option<BlockId>,
}

impl Lowerer<'_> {
    /// `defer stmt`: remembered in the innermost block, with its chain.
    pub fn defer_stmt(&mut self, stmt: &Stmt) -> Result<(), Unsupported> {
        let before = self.unwind;
        let chain = if self.unwinding {
            None
        } else {
            let saved = (self.current.take(), self.unwind);
            let head = self.block();
            self.enter(head);
            // A panic in the chain is a panic while unwinding: it ends the
            // run, so nothing in the chain has an unwind block.
            self.unwinding = true;
            self.unwind = None;
            let lowered = self.stmt(stmt);
            if lowered.is_ok() && self.current.is_some() {
                self.terminate(before.map_or(Terminator::Resume, Terminator::Goto));
            }
            self.unwinding = false;
            (self.current, self.unwind) = saved;
            lowered?;
            Some(head)
        };
        let deferred = Deferred {
            stmt: stmt.clone(),
            scopes: self.scopes.clone(),
            chain,
            before,
        };
        self.defers
            .last_mut()
            .expect("a statement is lowered inside a block")
            .push(deferred);
        self.set_unwind(chain);
        Ok(())
    }

    /// Lowers the defers pending in the blocks from depth `to` up, innermost
    /// first and last first, leaving them pending: code after an exit is
    /// dead, and the block's own end still runs them.
    pub fn run_defers(&mut self, to: usize) -> Result<(), Unsupported> {
        let saved = self.unwind;
        for depth in (to..self.defers.len()).rev() {
            // A scope's body left early: its tasks first, then its defers.
            self.leave_scopes_at(depth);
            let pending: Vec<Deferred> = self.defers[depth].iter().rev().cloned().collect();
            for deferred in pending {
                if self.current.is_none() {
                    return Ok(());
                }
                self.set_unwind(deferred.before);
                let scopes = std::mem::replace(&mut self.scopes, deferred.scopes);
                let lowered = self.stmt(&deferred.stmt);
                self.scopes = scopes;
                lowered?;
            }
        }
        self.set_unwind(saved);
        Ok(())
    }

    /// The end of a block: its value, held apart from what its defers may
    /// change, then its defers; the block's pending list goes.
    pub fn close_defers(
        &mut self,
        value: Result<Option<(Operand, Option<&Expr>)>, Unsupported>,
    ) -> Value {
        let ended = self.end_block(value);
        self.defers.pop();
        self.set_unwind(self.unwind_here());
        ended
    }

    /// Where a panic goes from the innermost block lowered: the chain of
    /// its innermost pending `defer`, else the catch of the innermost
    /// scope whose body it is in.
    fn unwind_here(&self) -> Option<BlockId> {
        for depth in (0..self.defers.len()).rev() {
            if let Some(deferred) = self.defers[depth].last() {
                return deferred.chain;
            }
            if let Some(catch) = self.catch_at(depth) {
                return Some(catch);
            }
        }
        None
    }

    fn end_block(&mut self, value: Result<Option<(Operand, Option<&Expr>)>, Unsupported>) -> Value {
        let Some((value, tail)) = value? else {
            return Ok(None);
        };
        if self.defers.last().is_none_or(|block| block.is_empty()) {
            return Ok(Some(value));
        }
        // `defer xs.push(4); xs` gives `xs` as it was.
        let value = match (value, tail) {
            (Operand::Place(place), Some(tail)) if !self.is_fixed(&place) => {
                let ty = self.value_ty(tail)?;
                self.temp(ty, Rvalue::Use(Operand::Place(place)))
            }
            (value, _) => value,
        };
        self.run_defers(self.defers.len() - 1)?;
        Ok(self.current.is_some().then_some(value))
    }

    /// Makes `unwind` where a panic goes from here on, starting a new block
    /// if code already lowered into this one panics elsewhere.
    pub(super) fn set_unwind(&mut self, unwind: Option<BlockId>) {
        let unwind = if self.unwinding { None } else { unwind };
        if unwind == self.unwind {
            return;
        }
        if let Some(current) = self.current
            && !self.blocks[current.0 as usize].0.is_empty()
        {
            let next = self.block();
            self.terminate(Terminator::Goto(next));
            self.enter(next);
        }
        self.unwind = unwind;
    }
}

#[cfg(test)]
#[path = "defer_tests.rs"]
mod tests;
