//! A number's built-in methods from the MIR, each through codegen's own
//! code for it, called with values: conversions, the wrapping, checked
//! and saturating operators, rotations and bit counts, a float's bits and
//! the float functions std calls.

use inkwell::values::BasicValueEnum;

use super::body::Emitter;
use crate::check::{Type, bits_of};
use crate::mir::{BinOp, Conversion, FloatTy, NumberOp, Operand};

/// A float type as the checker's.
fn float(ty: FloatTy) -> Type {
    match ty {
        FloatTy::F32 => Type::F32,
        FloatTy::F64 => Type::F64,
    }
}

/// The method's name, as codegen's helpers take it.
fn method(op: &NumberOp) -> String {
    let operator = |o: &BinOp| match o {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        other => unreachable!("the MIR has no `{other:?}` method"),
    };
    match op {
        NumberOp::Wrapping(o) => format!("wrapping_{}", operator(o)),
        NumberOp::Checked(o) => format!("checked_{}", operator(o)),
        NumberOp::Saturating(o) => format!("saturating_{}", operator(o)),
        NumberOp::Rotate(true) => "rotate_left".into(),
        NumberOp::Rotate(false) => "rotate_right".into(),
        NumberOp::CountOnes => "count_ones".into(),
        NumberOp::LeadingZeros => "leading_zeros".into(),
        NumberOp::TrailingZeros => "trailing_zeros".into(),
        other => unreachable!("{other:?} isn't an integer method"),
    }
}

/// A conversion's name, as codegen's `conversion_of` takes it.
fn conversion(how: Conversion) -> &'static str {
    match how {
        Conversion::TryInto => "try_into",
        Conversion::Truncate => "truncate",
        Conversion::Saturate => "saturate",
        Conversion::Round => "round",
        Conversion::Floor => "floor",
        Conversion::Ceil => "ceil",
    }
}

impl<'ctx> Emitter<'_, 'ctx> {
    /// `op` on `args`, the receiver first, of the checker's type `of`.
    pub(super) fn number(
        &mut self,
        op: &NumberOp,
        args: &[Operand],
        dest: &Type,
    ) -> BasicValueEnum<'ctx> {
        let values: Vec<BasicValueEnum> = args.iter().map(|a| self.operand(a)).collect();
        match op {
            NumberOp::Convert(how, _) => {
                let from = self.operand_type(&args[0]);
                // The MIR gives no place: a rounding's panic names the
                // file's start, as an operator's does.
                (self.l).conversion_of(values[0], (&from, dest), conversion(*how), 0)
            }
            NumberOp::ToBits => {
                let from = self.operand_type(&args[0]);
                self.l.bitcast(values[0], &bits_of(&from))
            }
            NumberOp::FromBits(ty) => self.l.bitcast(values[0], &float(*ty)),
            NumberOp::Float(name, ty) => self.l.float_values(name, &float(*ty), &values),
            _ => {
                let of = self.operand_type(&args[0]);
                let a = values[0].into_int_value();
                let b = values.get(1).map(|b| b.into_int_value());
                self.l.integer_values(&of, &method(op), a, b)
            }
        }
    }
}
