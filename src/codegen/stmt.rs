//! Statements: `let`, assignment, expression statements, loops and jumps.

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use super::scope::Local;
use super::value::Value;
use crate::ast::{AssignOp, BinOp, Expr, ForIter, Ident, Stmt, StmtKind, Type as Annotation};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// Lowers a statement and reports whether it diverges.
    pub(super) fn stmt(&mut self, stmt: &Stmt) -> Result<bool, CodegenError> {
        self.rc_statement_start();
        let diverges = self.stmt_inner(stmt);
        self.rc_statement_end();
        diverges
    }

    fn stmt_inner(&mut self, stmt: &Stmt) -> Result<bool, CodegenError> {
        // A labelled loop's label, for `push_loop` when its body is entered.
        if let StmtKind::While {
            label: Some(label),
            body,
            ..
        }
        | StmtKind::For {
            label: Some(label),
            body,
            ..
        } = &stmt.kind
        {
            self.loop_labels.insert(body.span.start, label.name.clone());
        }
        if let StmtKind::WhileLet {
            label: Some(label),
            body,
            ..
        } = &stmt.kind
        {
            self.loop_labels.insert(body.span.start, label.name.clone());
        }
        match &stmt.kind {
            StmtKind::Let { name, ty, init, .. } => self.let_stmt(name, ty.as_ref(), init)?,
            StmtKind::Assign {
                op,
                op_span,
                place,
                value,
            } => self.assign(*op, op_span.start, place, value)?,
            StmtKind::Expr { expr, .. } => return Ok(matches!(self.expr(expr)?, Value::Never)),
            // Loops never definitely return, whatever their body does.
            StmtKind::While { cond, body, .. } => self.while_loop(cond, body)?,
            StmtKind::WhileLet {
                label: _,
                pattern,
                scrutinee,
                body,
            } => self.while_let(pattern, scrutinee, body)?,
            StmtKind::LetElse {
                pattern,
                init,
                else_,
            } => self.let_else(pattern, init, else_.as_deref())?,
            StmtKind::For {
                var,
                iter:
                    ForIter::Range {
                        start,
                        end,
                        inclusive,
                    },
                body,
                ..
            } => self.for_range(var, (start, end, *inclusive), body)?,
            StmtKind::For {
                var,
                iter: ForIter::Array(iter),
                body,
                ..
            } => self.for_of(var, iter, body, false)?,
            // Over an element a type's `index` gives: a copy, handed back.
            StmtKind::For {
                label,
                var,
                iter: ForIter::MutOf(iter),
                body,
            } if self.write_link(iter).is_some() => {
                self.for_through_index((label, var), iter, body)?
            }
            StmtKind::For {
                var,
                iter: ForIter::MutOf(iter),
                body,
                ..
            } => self.for_of(var, iter, body, true)?,
            StmtKind::Defer(inner) => self.defer_stmt(inner),
            StmtKind::Return(value) => {
                self.return_stmt(value.as_ref())?;
                return Ok(true);
            }
            StmtKind::Break { label, value } => {
                self.jump(true, label.as_ref(), value.as_ref())?;
                return Ok(true);
            }
            StmtKind::Continue { label } => {
                self.jump(false, label.as_ref(), None)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `let name [: ty] = init;` — the slot has the initialiser's checked
    /// type; `init` is evaluated before `name` is in scope.
    fn let_stmt(
        &mut self,
        name: &Ident,
        annotation: Option<&Annotation>,
        init: &Expr,
    ) -> Result<(), CodegenError> {
        let ty = match (self.ty(init), annotation) {
            (Type::Never | Type::Error, Some(annotation)) => self.annotation_type(annotation),
            // Dead code after a diverging initialiser: any slot type keeps the IR valid.
            (Type::Never | Type::Error, None) => Type::I64,
            (ty, _) => ty,
        };
        let value = self.value_for_store(init, &ty)?;
        let ptr = self.entry_alloca(&ty, &name.name);
        self.builder.build_store(ptr, value).expect(POSITIONED);
        self.rc_own_local(ptr, &ty);
        self.scopes.declare(
            &name.name,
            Local {
                ptr,
                ty,
                borrowed: false,
            },
        );
        Ok(())
    }

    /// `name op value;` — the checker guarantees a mutable local of a fitting type.
    /// `at` is the compound operator, where an overflow panic points.
    fn assign(
        &mut self,
        op: AssignOp,
        at: usize,
        place: &Expr,
        value: &Expr,
    ) -> Result<(), CodegenError> {
        let plain = op == AssignOp::Assign;
        // `v[i] = x` through a `MutView`: C's memory, no array to own.
        if let crate::ast::ExprKind::Index(base, open, index) = &place.kind
            && matches!(self.ty(base), Type::View(..))
        {
            let ops = (op, compound_op(op));
            return self.view_assign(ops, (at, open.start), (base, index), value);
        }
        // `m[k] = v` on a map: the `insert` the checker recorded at the place.
        if let crate::ast::ExprKind::Index(base, _, key) = &place.kind
            && plain
            && self.is_map(base)
        {
            return self
                .map_method(place, base, "insert", &[(**key).clone(), value.clone()])
                .map(|_| ());
        }
        // `a[i] = v` on a type with `set_index`: that `mut self` call.
        if let crate::ast::ExprKind::Index(base, _, key) = &place.kind
            && plain
            && self.indexes_by_method(base)
        {
            return self
                .map_method(place, base, "set_index", &[(**key).clone(), value.clone()])
                .map(|_| ());
        }
        // `g[i].x = v`, `g[i] += v`: on a copy of the element `index` gave,
        // which `set_index` then takes back.
        if let Some(link) = self.write_link(place) {
            // `g[i] += v` itself: the operator is keyed at the `[ ]`'s own id.
            let key = (link.id == place.id).then(|| link.with_id(link.update_id()));
            return self.through_index(place, |s, inner| {
                let key = key.unwrap_or_else(|| inner.clone());
                s.assign_at(op, at, (inner, &key), value)
            });
        }
        let key = self.update_key(place);
        self.assign_at(op, at, (place, &key), value)
    }

    /// `place op value;` into a variable, field, element or map entry;
    /// a compound operator method is the one the checker recorded at `key`.
    fn assign_at(
        &mut self,
        op: AssignOp,
        at: usize,
        (place, key): (&Expr, &Expr),
        value: &Expr,
    ) -> Result<(), CodegenError> {
        // The place's indexes are evaluated once, before the value;
        // the arrays on its path are made unique after the value, so a
        // value that shares one of them is never written through.
        let plan = self.place_plan(place)?;
        let ty = self.ty(place);
        let new = match compound_op(op) {
            None => self.value_for_store(value, &ty)?,
            // `a += b` on a struct or enum: `a = a.add(b)`.
            Some(op) if matches!(ty, Type::Struct(..) | Type::Enum(..)) => {
                let current = self.place_read(place, &plan);
                let name = super::arith::method_of(op).expect("compound operators are arithmetic");
                self.operator_on(key, (current, &ty), name, std::slice::from_ref(value))?
            }
            // `s += t` and `xs += ys` join.
            Some(BinOp::Add) if matches!(ty, Type::String | Type::Array(_)) => {
                let current = self.place_read(place, &plan);
                let rhs = self.get(value, &ty)?;
                match ty {
                    Type::String => self.string_binary(BinOp::Add, current, rhs),
                    _ => self.join_arrays(current, rhs, &ty),
                }
            }
            Some(op) => {
                // `x op= e` reads `x` once, then evaluates `e`.
                // Compound operators need a numeric type, which has no `bool` widening.
                let current = self.place_read(place, &plan);
                let rhs = self.get(value, &ty)?;
                self.arithmetic(op, ty.clone(), current, rhs, at)
            }
        };
        // A local's slot holds its value as is; fields and elements are
        // stored in element layout (`bool` as `i8`).
        let (address, ty, element) = self.place_commit(place, &plan);
        // The place lets go of what it held.
        let old = if element {
            self.load_element(address, &ty)
        } else {
            let llvm = super::value::llvm_type(self.context, &ty);
            self.builder
                .build_load(llvm, address, "old")
                .expect(POSITIONED)
        };
        self.rc_release(old, &ty);
        // C's own integer field: narrowed here, where a value too big panics.
        let new = self.c_int_out(new, &ty, value.span);

        if element {
            self.store_element(address, &ty, new);
        } else {
            self.builder.build_store(address, new).expect(POSITIONED);
        }
        Ok(())
    }
}

fn compound_op(op: AssignOp) -> Option<BinOp> {
    match op {
        AssignOp::Assign => None,
        AssignOp::Add => Some(BinOp::Add),
        AssignOp::Sub => Some(BinOp::Sub),
        AssignOp::Mul => Some(BinOp::Mul),
        AssignOp::Div => Some(BinOp::Div),
        AssignOp::Rem => Some(BinOp::Rem),
        AssignOp::BitAnd => Some(BinOp::BitAnd),
        AssignOp::BitOr => Some(BinOp::BitOr),
        AssignOp::BitXor => Some(BinOp::BitXor),
        AssignOp::Shl => Some(BinOp::Shl),
        AssignOp::Shr => Some(BinOp::Shr),
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn locals_live_in_the_entry_block_at_their_type() {
        let ir = ir("fun main(): i32 { let mut x: i32 = 1; while x < 5 { let y = x; x += y; } x }");
        let body = &ir[ir.find("define i32 @lugha_fn_main").unwrap()..];
        let first_branch = body.find("br ").unwrap();
        assert_eq!(
            body.matches("alloca").count(),
            body[..first_branch].matches("alloca").count(),
            "{ir}"
        );
        assert!(body.contains("alloca i32"), "{ir}");
    }

    #[test]
    fn compound_assignment_uses_the_local_type() {
        let ir =
            ir("fun main() { let mut b: u8 = 250; b += 10; b /= 2; let mut f = 1.5; f *= 2.0; }");
        assert!(ir.contains("@llvm.uadd.with.overflow.i8"), "{ir}");
        assert!(ir.contains("udiv i8"), "{ir}");
        assert!(ir.contains("fmul double"), "{ir}");
    }
}
