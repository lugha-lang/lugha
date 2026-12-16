//! Lowering text and floats: float literals, string operators and
//! interpolation, which joins its pieces left to right as compiled code
//! does.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{BinOp, Const, FloatTy, Operand, Rvalue, Ty};
use crate::ast::{Expr, Part};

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
            _ => self.temp(Ty::Bool, Rvalue::Binary(op, Ty::Str, a, b)),
        }
    }

    /// `"a {x} b"`: each piece as text, joined left to right.
    pub fn interpolation(&mut self, parts: &[Part]) -> Value {
        let mut joined: Option<Operand> = None;
        for part in parts {
            let piece = match part {
                Part::Text(text) if text.is_empty() => continue,
                Part::Text(text) => Operand::Const(Const::Str(text.clone())),
                Part::Expr(_, Some(format)) => {
                    return Err(unsupported("a format spec", format.span));
                }
                Part::Expr(e, None) if Self::is_interface_value(&self.checked_ty(e)) => {
                    match self.shown(e)? {
                        Some(text) => text,
                        None => return Ok(None),
                    }
                }
                Part::Expr(e, None) => {
                    let ty = self.value_ty(e)?;
                    if !matches!(
                        ty,
                        Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Float(_) | Ty::Str
                    ) {
                        return Err(unsupported("interpolating a value of this type", e.span));
                    }
                    let Some(value) = self.expr(e)? else {
                        return Ok(None);
                    };
                    match ty {
                        Ty::Str => value,
                        _ => self.temp(Ty::Str, Rvalue::Text(value, ty)),
                    }
                }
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

/// `x` as a constant of float type `ty`.
pub(super) fn float(x: f64, ty: FloatTy) -> Const {
    match ty {
        FloatTy::F32 => Const::Float(f64::from(x as f32), ty),
        FloatTy::F64 => Const::Float(x, ty),
    }
}
