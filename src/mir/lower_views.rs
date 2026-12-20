//! Views of C's memory and `extern union`s. `p.view(n, f)` makes a view of
//! `n` elements at C's pointer `p`, checked, and calls `f` with it; a
//! view's methods are operations of their own, and its elements are a
//! place's index steps, as an array's are. A union's literal writes one
//! field of zeroed bytes. Compiled code reads and writes C's memory at C's
//! own widths; the interpreter runs neither.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Aggregate, Callee, Operand, Rvalue};
use crate::ast::{Expr, Ident};
use crate::check::Type;

impl Lowerer<'_> {
    /// `base.name(args)` on a view or C's pointer, when it is one lowered
    /// here, else `None`.
    pub(super) fn view_method(
        &mut self,
        call: &Expr,
        base: &Expr,
        name: &Ident,
        args: &[Expr],
    ) -> Option<Value> {
        let at = name.span.start;
        let base_ty = self.checked_ty(base);
        if self.checked.callees.get(&call.id).map(String::as_str) == Some(crate::check::VIEW_OF) {
            return Some(self.cptr_view(call, base, args, at));
        }
        let Type::View(..) = base_ty else {
            return None;
        };
        let make: super::lower_methods::Make = match (name.name.as_str(), args.len()) {
            ("slice", 2) => |o, at| {
                let [v, from, to] = <[Operand; 3]>::try_from(o).expect("three operands");
                Rvalue::Slice(v, from, to, at)
            },
            ("to_array", 0) => |o, _| {
                let [v] = <[Operand; 1]>::try_from(o).expect("one operand");
                Rvalue::ViewArray(v)
            },
            ("copy_from", 1) => {
                // The array's place is where a C integer too big panics.
                let from = args[0].span.start;
                return Some(self.copy_from(call, base, &args[0], (at, from)));
            }
            _ => return Some(Err(unsupported("this method of a view", call.span))),
        };
        Some(self.runtime_method(call, base, args, (make, at)))
    }

    /// `m.copy_from(xs)`, its length checked at `at.0` and its elements'
    /// widths at `at.1`.
    fn copy_from(&mut self, call: &Expr, base: &Expr, array: &Expr, at: (usize, usize)) -> Value {
        let ty = self.value_ty(call)?;
        let Some(view) = self.expr(base)? else {
            return Ok(None);
        };
        let Some(items) = self.expr(array)? else {
            return Ok(None);
        };
        Ok(Some(
            self.temp(ty, Rvalue::CopyFrom(view, items, at.0, at.1)),
        ))
    }

    /// `p.view(n, f)`: `f` called with a view of `n` elements at `p`,
    /// whose checks panic at `at`.
    fn cptr_view(&mut self, call: &Expr, base: &Expr, args: &[Expr], at: usize) -> Value {
        let [count, f] = args else {
            unreachable!("checked: a length and a function")
        };
        let Type::Fun(params, _) = self.checked_ty(f) else {
            unreachable!("checked: a function of one view")
        };
        let view_ty = self.convert_value(&params[0], f.span)?;
        let Some(pointer) = self.expr(base)? else {
            return Ok(None);
        };
        let pointer = self.settle(pointer, &[count, f], self.value_ty(base)?);
        let Some(n) = self.expr(count)? else {
            return Ok(None);
        };
        let n = self.settle(n, &[f], self.value_ty(count)?);
        let Some(value) = self.expr(f)? else {
            return Ok(None);
        };
        let f_ty = self.value_ty(f)?;
        let place = match self.settle(value, &[], f_ty.clone()) {
            Operand::Place(place) => place,
            other => match self.temp(f_ty, Rvalue::Use(other)) {
                Operand::Place(place) => place,
                _ => unreachable!("a temporary is a place"),
            },
        };
        let view = self.temp(view_ty, Rvalue::ViewOf(pointer, n, at));
        self.finish_call(call, Callee::Value(place), vec![view], Vec::new())
    }

    /// `U { field: value }` for an `extern union` `U`: its one field.
    pub(super) fn union_literal(&mut self, expr: &Expr, field: &Ident, value: &Expr) -> Value {
        let ty = self.checked_ty(expr);
        let fields = self.fields(&ty, expr.span)?;
        let (_, field_ty) = (fields.iter())
            .find(|(name, _)| *name == field.name)
            .expect("checked: the union's field");
        let op_ty = self.convert_value(field_ty, value.span)?;
        let Some(op) = self.expr(value)? else {
            return Ok(None);
        };
        let op = self.settle(op, &[], op_ty);
        let aggregate = Aggregate::Union {
            name: ty.to_string(),
            field: field.name.clone(),
        };
        let mir_ty = self.value_ty(expr)?;
        Ok(Some(
            self.temp(mir_ty, Rvalue::Aggregate(aggregate, vec![op])),
        ))
    }
}

#[cfg(test)]
#[path = "views_tests.rs"]
mod tests;
