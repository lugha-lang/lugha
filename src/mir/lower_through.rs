//! Writing through an element a type's `index` gives (`g[i].x = v`,
//! `g[i] += v`, `g[i].push(x)`, `for x of mut g[i]`, `swap(g[i], y)`,
//! `f(out g[i])`): the place's indexes are evaluated once, into hidden
//! locals; the element is read with `index` into another; the write
//! happens on that copy; then `set_index` (the call the checker recorded
//! at the `[ ]`'s write id) takes the copy back. A `[ ]` further in is
//! handled the same way, by `set_index`'s own `mut self` receiver.

use super::lower::Lowerer;
use super::lower_expr::Value;
use super::{Rvalue, Unsupported};
use crate::ast::{Block, Expr, ExprId, ExprKind, ForIter, Ident, Stmt, StmtKind};
use crate::check::Type;
use std::collections::HashMap;

/// The hidden locals' names and the ids keying them.
#[derive(Default)]
pub(super) struct Hidden {
    /// The types of the ids made here, past the checker's last.
    pub types: Vec<Type>,
    /// A copy standing for a whole place, by its id: the id its compound
    /// operator method was recorded at.
    pub rekeyed: HashMap<ExprId, ExprId>,
}

impl Lowerer<'_> {
    /// The type of `id`, one of the checker's or one made here.
    pub(super) fn id_type(&self, id: ExprId) -> &Type {
        let at = id.0 as usize;
        let checked = &self.checked.types;
        checked
            .get(at)
            .unwrap_or_else(|| &self.hidden.types[at - checked.len()])
    }

    /// The `[ ]` nearest `place` itself through which the checker said
    /// `place` is written, if any.
    pub(super) fn write_link(&self, place: &Expr) -> Option<Expr> {
        if !self.checked.through_index.contains(&place.id) {
            return None;
        }
        let mut at = place;
        loop {
            match &at.kind {
                ExprKind::Index(base, _, _) if self.indexes_by_method(base) => {
                    return Some(at.clone());
                }
                ExprKind::Field(base, _) | ExprKind::Index(base, _, _) => at = base,
                _ => return None,
            }
        }
    }

    /// Runs `write` on `place` with its outermost `[ ]` through `index`
    /// replaced by a copy of the element, then hands the copy to
    /// `set_index`; gives what `write` gave.
    pub(super) fn through_index<T>(
        &mut self,
        place: &Expr,
        write: impl FnOnce(&mut Self, &Expr) -> Result<Option<T>, Unsupported>,
    ) -> Result<Option<T>, Unsupported> {
        let Some((inner, hand_back)) = self.copy_out(place)? else {
            return Ok(None);
        };
        let Some(out) = write(self, &inner)? else {
            return Ok(None);
        };
        if self.expr(&hand_back)?.is_none() {
            return Ok(None);
        }
        Ok(Some(out))
    }

    /// A call writing through `index`: on its receiver (`g[i].push(x)`)
    /// or lending it to C (`f(out g[i])`); `None` for any other call.
    pub(super) fn call_through_index(
        &mut self,
        call: &Expr,
        callee: &Expr,
        args: &[Expr],
    ) -> Option<Value> {
        // `g[i].push(x)`: the call changes a copy of the element `index`
        // gave, which `set_index` then takes back.
        if let ExprKind::Field(base, name) = &callee.kind
            && self.write_link(base).is_some()
        {
            return Some(self.through_index(base, |s, inner| {
                let callee = Expr {
                    kind: ExprKind::Field(Box::new(inner.clone()), name.clone()),
                    ..callee.clone()
                };
                s.call(call, &callee, args)
            }));
        }
        // `f(out g[i])`: C fills a copy of the element, handed back after.
        if let Some(i) = args.iter().position(
            |a| matches!(&a.kind, ExprKind::Pass(_, inner) if self.write_link(inner).is_some()),
        ) {
            let ExprKind::Pass(mode, inner) = &args[i].kind else {
                unreachable!("found just above")
            };
            return Some(self.through_index(inner, |s, copy| {
                let mut args = args.to_vec();
                args[i] = Expr {
                    kind: ExprKind::Pass(*mode, Box::new(copy.clone())),
                    ..args[i].clone()
                };
                s.call(call, callee, &args)
            }));
        }
        None
    }

    /// `for var of mut place` where `place` goes through `index`: the loop
    /// runs over a copy, and handing it back is deferred around the loop,
    /// so every way out of it does it.
    pub(super) fn for_through_index(
        &mut self,
        (label, var): (Option<&Ident>, &Ident),
        place: &Expr,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let Some((inner, hand_back)) = self.copy_out(place)? else {
            return Ok(());
        };
        let stmt = |kind| Stmt {
            kind,
            span: body.span,
        };
        let deferred = stmt(StmtKind::Expr {
            expr: hand_back,
            semicolon: true,
        });
        let around = Block {
            stmts: vec![
                stmt(StmtKind::Defer(Box::new(deferred))),
                stmt(StmtKind::For {
                    label: label.cloned(),
                    var: var.clone(),
                    iter: ForIter::MutOf(inner),
                    body: body.clone(),
                }),
            ],
            tail: None,
            span: body.span,
        };
        self.scoped(&around)?;
        Ok(())
    }

    /// Reads the element at `place`'s outermost `[ ]` through `index` into
    /// a hidden local: `place` with that `[ ]` replaced by the copy, and
    /// the `set_index` call that hands it back.
    fn copy_out(&mut self, place: &Expr) -> Result<Option<(Expr, Expr)>, Unsupported> {
        let link = self
            .write_link(place)
            .expect("checked: a write through `index`");
        let ExprKind::Index(base, open, index) = &link.kind else {
            unreachable!("a link is a `[ ]`")
        };
        // Both calls use the base and the index: evaluate them once.
        let Some(base) = self.settled(base)? else {
            return Ok(None);
        };
        let Some(index) = self.hidden(index)? else {
            return Ok(None);
        };
        let read = Expr {
            kind: ExprKind::Index(Box::new(base.clone()), *open, Box::new(index.clone())),
            ..link.clone()
        };
        let Some(element) =
            self.by_method(&read, (&base, "index"), std::slice::from_ref(&index), None)?
        else {
            return Ok(None);
        };
        let copy = self.held(&read, element)?;
        if link.id == place.id {
            self.hidden.rekeyed.insert(copy.id, link.update_id());
        }
        let handed = copy.with_id(link.element_id());
        let callee = Expr {
            id: link.write_id(),
            span: link.span,
            kind: ExprKind::Field(
                Box::new(base),
                Ident {
                    name: "set_index".to_string(),
                    span: link.span,
                },
            ),
            type_args: None,
        };
        let hand_back = Expr {
            id: link.write_id(),
            span: link.span,
            kind: ExprKind::Call(Box::new(callee), vec![index, handed]),
            type_args: None,
        };
        Ok(Some((replaced(place, link.id, &copy), hand_back)))
    }

    /// `place` with each of its indexes evaluated now into a hidden local.
    fn settled(&mut self, place: &Expr) -> Result<Option<Expr>, Unsupported> {
        let kind = match &place.kind {
            ExprKind::Field(base, field) => {
                let Some(base) = self.settled(base)? else {
                    return Ok(None);
                };
                ExprKind::Field(Box::new(base), field.clone())
            }
            ExprKind::Index(base, open, index) => {
                let Some(base) = self.settled(base)? else {
                    return Ok(None);
                };
                let Some(index) = self.hidden(index)? else {
                    return Ok(None);
                };
                ExprKind::Index(Box::new(base), *open, Box::new(index))
            }
            kind => kind.clone(),
        };
        Ok(Some(Expr {
            kind,
            ..place.clone()
        }))
    }

    /// `e`'s value, evaluated now into a hidden local, as a name with an
    /// id of its own: `e`'s id may key a call or a constant, which a plain
    /// name must not pick up.
    fn hidden(&mut self, e: &Expr) -> Result<Option<Expr>, Unsupported> {
        let Some(value) = self.expr(e)? else {
            return Ok(None);
        };
        self.held(e, value).map(Some)
    }

    /// A hidden local holding `value`, of `e`'s type, as a name.
    fn held(&mut self, e: &Expr, value: super::Operand) -> Result<Expr, Unsupported> {
        let ty = self.checked_ty(e);
        let id = ExprId(
            u32::try_from(self.checked.types.len() + self.hidden.types.len())
                .expect("ids fit in u32"),
        );
        self.hidden.types.push(ty);
        // `$` can't start a name a program writes.
        let name = format!("$held{}", id.0);
        let local = self.local(self.value_ty(e)?, Some(name.clone()));
        self.assign_local(local, Rvalue::Use(value));
        self.bind(&name, local);
        Ok(Expr {
            id,
            span: e.span,
            kind: ExprKind::Name(name),
            type_args: None,
        })
    }
}

/// `place` with the expression whose id is `id` replaced by `by`.
fn replaced(place: &Expr, id: ExprId, by: &Expr) -> Expr {
    if place.id == id {
        return by.clone();
    }
    let kind = match &place.kind {
        ExprKind::Field(base, field) => {
            ExprKind::Field(Box::new(replaced(base, id, by)), field.clone())
        }
        ExprKind::Index(base, open, index) => {
            ExprKind::Index(Box::new(replaced(base, id, by)), *open, index.clone())
        }
        kind => kind.clone(),
    };
    Expr {
        kind,
        ..place.clone()
    }
}

#[cfg(test)]
#[path = "through_tests.rs"]
mod tests;
