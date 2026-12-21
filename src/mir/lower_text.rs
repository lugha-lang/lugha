//! Lowering text and floats: float literals, string operators,
//! interpolation, which joins its pieces left to right as compiled code
//! does, and a value's `Display` text, which printing shares.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{BinOp, Callee, Const, FloatTy, Op, Operand, Rvalue, Terminator, Ty};
use crate::ast::{Expr, Part};
use crate::check::{DEBUG, DISPLAY, Type};

impl Lowerer<'_> {
    /// A float literal of the type the checker gave it; an `f32` rounded
    /// to `f32`, as compiled code stores it.
    pub fn float_literal(&mut self, expr: &Expr, x: f64) -> Value {
        match self.ty_of(expr)? {
            Some(Ty::Float(ty)) => Ok(Some(Operand::Const(float(x, ty)))),
            _ => Err(unsupported("a float literal of this type", expr.span)),
        }
    }

    /// `a + b` on strings, which joins them; the other operators compare.
    pub fn string_binary(&mut self, op: BinOp, a: Operand, b: Operand) -> Operand {
        match op {
            BinOp::Add => self.temp(Ty::Str, Rvalue::Concat(a, b)),
            _ => self.temp(Ty::Bool, Rvalue::Binary(op, Ty::Str, a, b, 0)),
        }
    }

    /// `"a {x} b"`: each piece as text, joined left to right.
    pub fn interpolation(&mut self, parts: &[Part]) -> Value {
        let mut joined: Option<Operand> = None;
        for part in parts {
            let piece = match part {
                Part::Text(text) if text.is_empty() => continue,
                Part::Text(text) => Operand::Const(Const::Str(text.clone())),
                Part::Expr(e, Some(format)) => match self.formatted(e, &format.text)? {
                    Some(text) => text,
                    None => return Ok(None),
                },
                Part::Expr(e, None) => match self.display_text(e, "interpolating")? {
                    Some(text) => text,
                    None => return Ok(None),
                },
            };
            joined = Some(match joined {
                None => piece,
                Some(left) => self.temp(Ty::Str, Rvalue::Concat(left, piece)),
            });
        }
        Ok(Some(joined.unwrap_or_else(|| {
            Operand::Const(Const::Str(String::new()))
        })))
    }
}

impl Lowerer<'_> {
    /// `{e:spec}`: a number formatted by the specifier, or anything else's
    /// text padded by it.
    fn formatted(&mut self, e: &Expr, spec: &str) -> Value {
        let ty = self.value_ty(e)?;
        let value = match ty {
            Ty::Int(_) | Ty::Float(_) => self.expr(e)?,
            _ => self.display_text(e, "formatting")?,
        };
        let Some(value) = value else {
            return Ok(None);
        };
        let of = match ty {
            Ty::Int(_) | Ty::Float(_) => ty,
            _ => Ty::Str,
        };
        Ok(Some(self.temp(
            Ty::Str,
            Rvalue::Format(value, of, spec.to_string()),
        )))
    }

    /// `e`'s `Display` text, as printing and interpolation write it: a
    /// number's, `bool`'s or `char`'s text, the string itself, or `show`'s,
    /// through the table for an interface value, else the type's own.
    /// `doing` names the use in an unsupported case.
    pub(super) fn display_text(&mut self, e: &Expr, doing: &str) -> Value {
        let checked = self.checked_ty(e);
        if Self::is_interface_value(&checked) {
            return self.shown(e);
        }
        let ty = self.value_ty(e)?;
        if let Ty::Struct(_) | Ty::Enum(_) = ty {
            return self.own_show(e, &checked, doing);
        }
        if !matches!(
            ty,
            Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Float(_) | Ty::Str
        ) {
            return Err(unsupported(
                &format!("{doing} a value of this type"),
                e.span,
            ));
        }
        let Some(value) = self.expr(e)? else {
            return Ok(None);
        };
        Ok(Some(match ty {
            Ty::Str => value,
            _ => self.temp(Ty::Str, Rvalue::Text(value, ty)),
        }))
    }

    /// `e.show()` for a struct or enum whose type implements `Display`.
    fn own_show(&mut self, e: &Expr, ty: &Type, doing: &str) -> Value {
        let Some(item) = self.item_of(ty, DISPLAY, &[], "show") else {
            return Err(unsupported(
                &format!("{doing} a value of this type"),
                e.span,
            ));
        };
        self.call_text_item(e, item)
    }

    /// `e.debug()` in Lugha, when `e`'s type's debug form reaches a
    /// hand-written `impl Debug`: the MIR's built-in debug form can't call
    /// Lugha partway through.
    pub(super) fn own_debug(&mut self, e: &Expr) -> Option<Value> {
        let ty = self.checked_ty(e);
        if let Some(item) = self.debug_item(&ty) {
            return Some(self.call_text_item(e, item));
        }
        if !self.ref_reaching_own_debug(&ty) {
            return None;
        }
        let lowered = (|| {
            let Some(value) = self.expr(e)? else {
                return Ok(None);
            };
            let of = self.value_ty(e)?;
            let value = self.settle(value, &[], of);
            self.debug_value(value, &ty, e.span.start)
        })();
        Some(lowered)
    }

    /// Whether `ty` is a `Ref` whose contents' debug form reaches a
    /// hand-written `impl Debug`.
    pub(super) fn ref_reaching_own_debug(&self, ty: &Type) -> bool {
        matches!(ty, Type::Ref(inner)
            if self.own_debug_of(inner) || self.reaches_own_debug(inner, &mut Vec::new()))
    }

    /// The debug form of `value`, of type `ty`, whose form reaches a
    /// hand-written `impl Debug`: its item called, or for a `Ref`,
    /// `Ref(<contents>)`, as compiled code writes it, or `Ref(…)` for a
    /// box this task is already printing further out (a cycle), so
    /// printing always ends. `at` is the source offset it was written at.
    pub(super) fn debug_value(&mut self, value: Operand, ty: &Type, at: usize) -> Value {
        if let Some(item) = self.debug_item(ty) {
            return self.call_value_item(value, item);
        }
        let Type::Ref(inner) = ty else {
            unreachable!("only a `Ref` reaching a hand-written `impl Debug` comes here")
        };
        let span = crate::span::Span { start: at, end: at };
        let Some(inner_ty) = super::lower_types::convert(inner, span)? else {
            return Ok(None);
        };
        let fresh = self.rt(Op::ShowEnter, vec![value.clone()], Ty::Bool, at);
        let (show, cut, done) = (self.block(), self.block(), self.block());
        let out = self.local(Ty::Str, None);
        self.terminate(Terminator::Branch {
            cond: fresh,
            then: show,
            else_: cut,
        });
        self.enter(show);
        let contents = self.temp(inner_ty, Rvalue::RefGet(value));
        let Some(part) = self.debug_value(contents, inner, at)? else {
            return Ok(None);
        };
        let open = Operand::Const(Const::Str("Ref(".into()));
        let text = self.temp(Ty::Str, Rvalue::Concat(open, part));
        let close = Operand::Const(Const::Str(")".into()));
        self.assign_local(out, Rvalue::Concat(text, close));
        self.rt(Op::ShowLeave, Vec::new(), Ty::Unit, at);
        self.goto(done);
        self.enter(cut);
        let short = Operand::Const(Const::Str("Ref(…)".into()));
        self.assign_local(out, Rvalue::Use(short));
        self.goto(done);
        self.enter(done);
        Ok(Some(Operand::local(out)))
    }

    /// The item giving `ty`'s debug form in Lugha, if its form reaches a
    /// hand-written `impl Debug`: that impl, or else the prelude's block
    /// for `ty`, whose parts' `debug()` come back here.
    pub(super) fn debug_item(&self, ty: &Type) -> Option<(String, Vec<Type>)> {
        if self.own_debug_of(ty) {
            return self.item_of(ty, DEBUG, &[], "debug");
        }
        if !self.reaches_own_debug(ty, &mut Vec::new()) {
            return None;
        }
        let t = (self.checked.derives).target_at(DEBUG, Some(&[]), "debug", ty, |_| false)?;
        self.funs.contains_key(&t.key).then_some((t.key, t.args))
    }

    /// Whether a part of `ty`, at any depth, has a hand-written
    /// `impl Debug`; `seen` stops a type reaching itself.
    fn reaches_own_debug(&self, ty: &Type, seen: &mut Vec<String>) -> bool {
        match ty {
            Type::Array(inner) | Type::Option(inner) | Type::Ref(inner) => {
                self.own_debug_of(inner) || self.reaches_own_debug(inner, seen)
            }
            Type::Struct(..) | Type::Enum(..) => {
                if seen.contains(&ty.to_string()) {
                    return false;
                }
                seen.push(ty.to_string());
                let span = crate::span::Span { start: 0, end: 0 };
                let parts: Vec<Type> = match self.fields(ty, span) {
                    Ok(fields) => fields.into_iter().map(|(_, t)| t).collect(),
                    Err(_) => (self.variants(ty, span).unwrap_or_default().into_iter())
                        .flat_map(|(_, payloads)| payloads)
                        .collect(),
                };
                (parts.iter()).any(|t| self.own_debug_of(t) || self.reaches_own_debug(t, seen))
            }
            _ => false,
        }
    }

    /// Whether `ty` is a struct or enum with a hand-written `impl Debug`.
    pub(super) fn own_debug_of(&self, ty: &Type) -> bool {
        let (Type::Struct(key, _) | Type::Enum(key, _)) = ty else {
            return false;
        };
        (self.checked.impls.get(key)).is_some_and(|blocks| blocks.iter().any(|b| b.key == DEBUG))
    }

    /// A call of `item`, a method taking `e` and giving a `string`.
    fn call_text_item(&mut self, e: &Expr, item: (String, Vec<Type>)) -> Value {
        let Some(value) = self.expr(e)? else {
            return Ok(None);
        };
        let ty = self.value_ty(e)?;
        let value = self.settle(value, &[], ty);
        self.call_value_item(value, item)
    }

    /// A call of `item`, a method taking `value` and giving a `string`.
    pub(super) fn call_value_item(
        &mut self,
        value: Operand,
        (key, args): (String, Vec<Type>),
    ) -> Value {
        let name = super::lower_calls::body_name(&key, &self.funs[&key], &args);
        let instance = (key, args);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        let dest = self.local(Ty::Str, None);
        self.fixed.insert(dest);
        let next = self.block();
        self.terminate(Terminator::Call {
            callee: Callee::Fn(name),
            args: vec![value],
            dest,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
        Ok(Some(Operand::local(dest)))
    }
}

/// `x` as a constant of float type `ty`.
pub(super) fn float(x: f64, ty: FloatTy) -> Const {
    match ty {
        FloatTy::F32 => Const::Float(f64::from(x as f32), ty),
        FloatTy::F64 => Const::Float(x, ty),
    }
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod format_tests;
