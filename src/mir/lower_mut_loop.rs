//! Lowering `for x of mut xs` over an array: `x` names the element where
//! it is, `xs[i]`, so reading, writing and lending `x` act on the array.
//! The body can't change `xs` itself (the checker rejects that), so the
//! element's place stays valid for the whole turn.

use super::lower::{Lowerer, unsupported};
use super::lower_operators::I64;
use super::{BinOp, Const, IntTy, Operand, Place, Projection, Rvalue, Terminator, Ty, Unsupported};
use crate::ast::{Block, Expr, Ident};
use crate::check::Type;

impl Lowerer<'_> {
    /// `for var of mut array { body }`.
    pub(super) fn for_of_mut(
        &mut self,
        label: Option<&Ident>,
        var: &Ident,
        array: &Expr,
        body: &Block,
    ) -> Result<(), Unsupported> {
        if let Some(iteration) = self.checked.iterations.get(&array.id) {
            if iteration.default.is_some() {
                return Err(unsupported("`for … of mut` over a map", array.span));
            }
            let element = iteration.element.clone();
            return self.for_of_iterator(label, var, (array, true), &element, body);
        }
        if !matches!(self.checked_ty(array), Type::Array(_)) {
            return Err(unsupported("`for … of mut` over a map", array.span));
        }
        let Some(items) = self.place_of(array)? else {
            return Ok(());
        };
        let int = IntTy {
            bits: 64,
            signed: true,
        };
        let counter = self.local(I64, None);
        self.assign_local(counter, Rvalue::Use(Operand::Const(Const::Int(0, int))));
        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let len = self.temp(I64, Rvalue::Len(items.clone()));
        let more = self.temp(
            Ty::Bool,
            Rvalue::Binary(BinOp::Lt, I64, Operand::local(counter), len, 0),
        );
        let (inside, step, exit) = (self.block(), self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond: more,
            then: inside,
            else_: exit,
        });

        self.enter(inside);
        self.scopes.push(Vec::new());
        let element = items.project(Projection::Index(counter, 0, 0));
        let depth = self.scopes.len() - 1;
        self.aliases.push((var.name.clone(), element, depth));
        let looped = self.in_loop(label, step, exit, None, body);
        self.aliases.pop();
        self.scopes.pop();
        looped?;

        self.enter(step);
        let one = Operand::Const(Const::Int(1, int));
        self.assign_local(
            counter,
            Rvalue::Binary(BinOp::Add, I64, Operand::local(counter), one, 0),
        );
        self.goto(head);
        self.enter(exit);
        Ok(())
    }

    /// The place `name` stands for when a `for … of mut` loop names an
    /// element by it, unless a local declared inside the loop hides it.
    pub(super) fn alias(&self, name: &str) -> Option<Place> {
        let (_, place, depth) = self.aliases.iter().rev().find(|(n, ..)| n == name)?;
        let inner = (self.scopes.iter().enumerate().skip(depth + 1))
            .any(|(_, s)| s.iter().any(|(n, _)| n == name));
        (!inner).then(|| place.clone())
    }
}

#[cfg(test)]
#[path = "gaps_tests.rs"]
mod tests;
