//! Lowering a number's built-in methods: the conversions
//! (`x.truncate<u8>()`), the integer methods (`a.wrapping_add(b)`,
//! `x.count_ones()`) and a float's bits (`x.to_bits()`, `f64.from_bits(b)`).
//! Each is one `Number` rvalue; none has a body of its own.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{BinOp, Conversion, FloatTy, NumberOp, Rvalue, Ty};
use crate::ast::{Expr, Ident};

/// The binary operator a `wrapping_`, `checked_` or `saturating_` method's
/// name ends in.
fn operator(name: &str) -> Option<BinOp> {
    Some(match name.rsplit('_').next()? {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        _ => return None,
    })
}

impl Lowerer<'_> {
    /// `base.name(args)` when it calls one of a number's built-in methods;
    /// `None` for anything else, such as a method of the prelude's.
    pub fn number_method(
        &mut self,
        call: &Expr,
        base: &Expr,
        name: &Ident,
        args: &[Expr],
    ) -> Option<Value> {
        if self.checked.callees.contains_key(&call.id) || !self.checked_ty(base).is_numeric() {
            return None;
        }
        let at = name.span.start;
        let name = name.name.as_str();
        let conversion = match name {
            "try_into" => Some(Conversion::TryInto),
            "truncate" => Some(Conversion::Truncate),
            "saturate" => Some(Conversion::Saturate),
            "round" => Some(Conversion::Round),
            "floor" => Some(Conversion::Floor),
            "ceil" => Some(Conversion::Ceil),
            _ => None,
        };
        let op = match (conversion, name) {
            (Some(how), _) => {
                let target = match self.value_ty(call) {
                    Ok(Ty::Option(inner)) if how == Conversion::TryInto => *inner,
                    Ok(ty) => ty,
                    Err(e) => return Some(Err(e)),
                };
                NumberOp::Convert(how, target)
            }
            (None, "count_ones") => NumberOp::CountOnes,
            (None, "leading_zeros") => NumberOp::LeadingZeros,
            (None, "trailing_zeros") => NumberOp::TrailingZeros,
            (None, "to_bits") => NumberOp::ToBits,
            (None, "rotate_left") => NumberOp::Rotate(true),
            (None, "rotate_right") => NumberOp::Rotate(false),
            (None, _) => {
                let op = operator(name)?;
                match name.split('_').next() {
                    Some("wrapping") => NumberOp::Wrapping(op),
                    Some("checked") => NumberOp::Checked(op),
                    Some("saturating") => NumberOp::Saturating(op),
                    _ => return None,
                }
            }
        };
        let all: Vec<&Expr> = std::iter::once(base).chain(args).collect();
        Some(self.number(call, (op, at), &all))
    }

    /// `f64.from_bits(b)` or `f32.from_bits(b)`, when `callee` names one.
    pub fn float_from_bits(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Option<Value> {
        let (float, _) = crate::check::from_bits(callee)?;
        let float = match float {
            crate::check::Type::F32 => FloatTy::F32,
            _ => FloatTy::F64,
        };
        let all: Vec<&Expr> = args.iter().collect();
        // Never panics, so it has no place to name.
        Some(self.number(call, (NumberOp::FromBits(float), 0), &all))
    }

    /// The `Number` rvalue of `op` on `operands`, the first's type given,
    /// its method's name at offset `at`.
    fn number(&mut self, call: &Expr, (op, at): (NumberOp, usize), operands: &[&Expr]) -> Value {
        let Some(first) = operands.first() else {
            return Err(unsupported("a number method without a receiver", call.span));
        };
        let of = self.value_ty(first)?;
        let ty = self.value_ty(call)?;
        let mut values = Vec::new();
        for operand in operands {
            let Some(value) = self.expr(operand)? else {
                return Ok(None);
            };
            values.push(value);
        }
        Ok(Some(self.temp(ty, Rvalue::Number(op, of, values, at))))
    }
}
