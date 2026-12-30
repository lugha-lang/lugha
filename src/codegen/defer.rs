//! `defer`. A `defer` statement emits no
//! code where it is written: it joins its block's list of pending
//! statements, with the names in scope there. Every way out of the block
//! lowers the pending ones inline, innermost block first and last first:
//! the block's end (after its tail), `return` and a failing `?` (every block
//! of the function), `break` and `continue` (the blocks inside the loop).
//! A statement reached by several exits is lowered at each, as Swift and Zig
//! do; its types come from the checker's side table, so each copy agrees.

use inkwell::values::BasicValueEnum;

use crate::ast::Stmt;
use crate::check::Type;
use crate::codegen::CodegenError;
use crate::codegen::lower::Lowerer;
use crate::codegen::scope::Scopes;

/// A `defer` statement reached in the current block.
pub(in crate::codegen) struct Deferred<'ctx> {
    stmt: Stmt,
    /// The names in scope at the `defer`: a later `let` may shadow one
    /// before the statement runs.
    scopes: Scopes<'ctx>,
}

impl<'ctx> Lowerer<'ctx> {
    /// `defer e;`: remembered in the innermost block, lowered at its exits.
    pub(in crate::codegen) fn defer_stmt(&mut self, stmt: &Stmt) {
        let deferred = Deferred {
            stmt: stmt.clone(),
            scopes: self.scopes.clone(),
        };
        self.defers
            .last_mut()
            .expect("a statement is lowered inside a block")
            .push(deferred);
    }

    /// Whether leaving the blocks from depth `to` up runs anything.
    pub(in crate::codegen) fn defers_pending(&self, to: usize) -> bool {
        (to..self.defers.len()).any(|depth| self.defers_live(depth) > 0)
    }

    /// How many of the statements deferred at `depth` are still pending:
    /// while a deferred statement runs at an exit, it and the ones run
    /// before it in that exit are not (each runs once, even if it panics).
    fn defers_live(&self, depth: usize) -> usize {
        let all = self.defers[depth].len();
        (self.defer_cuts.iter()).fold(all, |live, &(cut, before, blocks)| {
            if depth == cut {
                live.min(before)
            } else if cut < depth && depth < blocks {
                0
            } else {
                live
            }
        })
    }

    /// Lowers the statements deferred in the blocks from depth `to` up,
    /// innermost first and last first, leaving them pending: code after an
    /// exit is dead, and the block's own end still runs them. While each
    /// is lowered, only those before it are pending, so a panic in it
    /// (its calls' landing pad) runs each of the rest once.
    /// A scope's body left on the way waits for the scope's tasks before
    /// the body's own `defer`s run.
    pub(in crate::codegen) fn run_defers(&mut self, to: usize) -> Result<(), CodegenError> {
        let left = self.scopes_left(to);
        let end = std::mem::take(&mut self.pads.block_end);
        let mut next = left.len();
        for depth in (to..self.defers.len()).rev() {
            // Into the next scope's body, once out of the one inside it.
            while next > 0
                && left[next - 1].0 <= depth
                && left.get(next).is_none_or(|inner| depth < inner.0)
            {
                let (body, rec, close) = left[next - 1];
                self.scope_left(rec, (end && body == to).then_some(close));
                next -= 1;
            }
            let live = self.defers_live(depth);
            let pending: Vec<_> = self.defers[depth][..live]
                .iter()
                .map(|d| (d.stmt.clone(), d.scopes.clone()))
                .collect();
            let blocks = self.defers.len();
            for (before, (stmt, scopes)) in pending.into_iter().enumerate().rev() {
                let saved = std::mem::replace(&mut self.scopes, scopes);
                self.defer_cuts.push((depth, before, blocks));
                let lowered = self.stmt(&stmt);
                self.defer_cuts.pop();
                self.scopes = saved;
                lowered?;
            }
        }
        // Leaving the function's own block is leaving the function.
        if to == 0 {
            self.rc_exit_function();
        } else {
            self.rc_leave_blocks(to);
        }
        Ok(())
    }

    /// The value leaving the blocks from depth `to` up, held apart from the
    /// locals the deferred statements may still change: `defer xs.push(4);
    /// xs` gives `xs` as it was. A copy only marks arrays shared.
    pub(in crate::codegen) fn hold(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
        to: usize,
    ) -> BasicValueEnum<'ctx> {
        if self.defers_pending(to) {
            // One more holder, released with the statement's temporaries.
            self.rc_retain(value, ty);
            self.rc_temporary(None, value, ty);
            value
        } else if self.defers_pending(to) {
            self.deep_copy(value, ty)
        } else {
            value
        }
    }
}
