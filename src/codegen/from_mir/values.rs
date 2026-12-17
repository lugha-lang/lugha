//! A MIR body's values in LLVM: places as addresses in the locals' slots,
//! operands, and the rvalues compiled so far, each through codegen's own
//! helpers (overflow checks, comparisons, layouts).

use inkwell::values::{BasicValueEnum, PointerValue};

use super::body::Emitter;
use super::types::int_type;
use crate::ast;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
use crate::codegen::value::{is_signed, llvm_type};
use crate::mir::{Aggregate, BinOp, Const, FloatTy, Operand, Place, Projection, Rvalue, UnOp};

impl<'ctx> Emitter<'_, 'ctx> {
    /// The address `place` names, its type, and whether it is inside a
    /// local (held in memory's form, `bool` as a byte) or a whole one.
    pub(super) fn address(&mut self, place: &Place) -> (PointerValue<'ctx>, Type, bool) {
        let local = place.local.0 as usize;
        let (mut at, mut ty) = (self.slots[local], self.tys[local].clone());
        for step in &place.projection {
            (at, ty) = match step {
                Projection::Field { index, .. } => {
                    let named = self.struct_type(&ty);
                    let field = self.l.structs[&ty.to_string()][*index as usize].1.clone();
                    let at = (self.l.builder)
                        .build_struct_gep(named, at, *index, "field")
                        .expect("the MIR's field index is the struct's");
                    (at, field)
                }
                Projection::Payload { variant, index, .. } => {
                    let (_, payloads) = self.l.variant(&ty, variant);
                    let at = self.l.payload_address(&ty, at, &payloads, *index);
                    (at, payloads[*index as usize].clone())
                }
                _ => unreachable!("the gap check leaves only fields and payloads"),
            };
        }
        (at, ty, !place.projection.is_empty())
    }

    /// The LLVM struct type of struct or enum `ty`, declared up front.
    fn struct_type(&self, ty: &Type) -> inkwell::types::StructType<'ctx> {
        self.l
            .context
            .get_struct_type(&ty.to_string())
            .expect("structs and enums are declared before bodies")
    }

    /// What `place` holds.
    pub(super) fn load(&mut self, place: &Place) -> BasicValueEnum<'ctx> {
        let (at, ty, inside) = self.address(place);
        if inside {
            return self.l.load_element(at, &ty);
        }
        (self.l.builder)
            .build_load(llvm_type(self.l.context, &ty), at, "load")
            .expect(POSITIONED)
    }

    /// Writes `value` into `place`.
    pub(super) fn store(&mut self, place: &Place, value: BasicValueEnum<'ctx>) {
        let (at, ty, inside) = self.address(place);
        if inside {
            self.l.store_element(at, &ty, value);
        } else {
            self.l.builder.build_store(at, value).expect(POSITIONED);
        }
    }

    /// The type of what `place` holds.
    pub(super) fn place_type(&mut self, place: &Place) -> Type {
        let mut ty = self.tys[place.local.0 as usize].clone();
        for step in &place.projection {
            ty = match step {
                Projection::Field { index, .. } => {
                    self.l.structs[&ty.to_string()][*index as usize].1.clone()
                }
                Projection::Payload { variant, index, .. } => {
                    self.l.variant(&ty, variant).1[*index as usize].clone()
                }
                _ => unreachable!("the gap check leaves only fields and payloads"),
            };
        }
        ty
    }

    /// The type of `operand`'s value.
    pub(super) fn operand_type(&mut self, operand: &Operand) -> Type {
        match operand {
            Operand::Place(place) => self.place_type(place),
            Operand::Move(local) => self.tys[local.0 as usize].clone(),
            Operand::Const(c) => match c {
                Const::Int(_, int) => int_type(*int),
                Const::Bool(_) => Type::Bool,
                Const::Float(_, FloatTy::F32) => Type::F32,
                Const::Float(_, FloatTy::F64) => Type::F64,
                Const::Char(_) => Type::Char,
                Const::Unit => Type::Unit,
                Const::Str(_) => Type::String,
                Const::Fn(_) => unreachable!("the gap check leaves no function values"),
            },
        }
    }

    /// `operand`'s value.
    pub(super) fn operand(&mut self, operand: &Operand) -> BasicValueEnum<'ctx> {
        let context = self.l.context;
        match operand {
            Operand::Place(place) => self.load(place),
            Operand::Move(local) => self.load(&Place::local(*local)),
            Operand::Const(c) => match c {
                Const::Int(value, int) => {
                    let ty = llvm_type(context, &int_type(*int)).into_int_type();
                    // Two's complement: the low bits are the value at any width.
                    ty.const_int(*value as u64, false).into()
                }
                Const::Bool(b) => context.bool_type().const_int(u64::from(*b), false).into(),
                Const::Float(f, FloatTy::F32) => context.f32_type().const_float(*f).into(),
                Const::Float(f, FloatTy::F64) => context.f64_type().const_float(*f).into(),
                Const::Char(c) => context.i32_type().const_int(u64::from(*c), false).into(),
                Const::Unit => llvm_type(context, &Type::Unit).const_zero(),
                Const::Str(text) => self.l.string_literal(text).into(),
                Const::Fn(_) => unreachable!("the gap check leaves no function values"),
            },
        }
    }

    /// The value `rvalue` computes, written into a place of type `dest`.
    pub(super) fn rvalue(&mut self, rvalue: &Rvalue, dest: &Type) -> BasicValueEnum<'ctx> {
        match rvalue {
            Rvalue::Use(a) => self.operand(a),
            Rvalue::Binary(op, _, a, b) => {
                let ty = self.operand_type(a);
                let (a, b) = (self.operand(a), self.operand(b));
                let op = ast_op(*op);
                if ty == Type::String {
                    return self.l.string_binary(op, a, b);
                }
                match op {
                    ast::BinOp::Eq
                    | ast::BinOp::Ne
                    | ast::BinOp::Lt
                    | ast::BinOp::Le
                    | ast::BinOp::Gt
                    | ast::BinOp::Ge => self.l.compare(op, ty, a, b).into(),
                    // No place yet: a panic points at the start of the file.
                    _ => self.l.arithmetic(op, ty, a, b, 0),
                }
            }
            Rvalue::Unary(op, _, a) => {
                let ty = self.operand_type(a);
                let value = self.operand(a);
                let builder = &self.l.builder;
                match op {
                    UnOp::Neg if ty.is_float() => builder
                        .build_float_neg(value.into_float_value(), "neg")
                        .expect(POSITIONED)
                        .into(),
                    // Checked `0 - x`: negating the minimum overflows.
                    UnOp::Neg => {
                        let zero = llvm_type(self.l.context, &ty).const_zero();
                        self.l.arithmetic(ast::BinOp::Sub, ty, zero, value, 0)
                    }
                    UnOp::Not | UnOp::BitNot => builder
                        .build_not(value.into_int_value(), "not")
                        .expect(POSITIONED)
                        .into(),
                }
            }
            Rvalue::Cast(a, int) => {
                let signed = is_signed(&self.operand_type(a));
                let value = self.operand(a).into_int_value();
                let to = llvm_type(self.l.context, &int_type(*int)).into_int_type();
                (self.l.builder)
                    .build_int_cast_sign_flag(value, to, signed, "cast")
                    .expect(POSITIONED)
                    .into()
            }
            Rvalue::Aggregate(Aggregate::Struct { .. }, parts) => {
                let named = self.struct_type(dest);
                let fields = self.l.structs[&dest.to_string()].clone();
                let mut value = named.get_undef();
                for (index, (part, (_, ty))) in (0u32..).zip(parts.iter().zip(&fields)) {
                    let part = self.operand(part);
                    let part = self.l.stored_form(part, ty);
                    value = (self.l.builder)
                        .build_insert_value(value, part, index, "part")
                        .expect(POSITIONED)
                        .into_struct_value();
                }
                value.into()
            }
            Rvalue::Aggregate(Aggregate::Variant { variant, .. }, parts) => {
                let values = parts.iter().map(|p| self.operand(p)).collect();
                self.l.construct_values(dest, variant, values)
            }
            Rvalue::Concat(a, b) => {
                let (a, b) = (self.operand(a), self.operand(b));
                self.l.string_binary(ast::BinOp::Add, a, b)
            }
            Rvalue::Text(a, _) => {
                let ty = self.operand_type(a);
                let value = self.operand(a);
                self.l.text_of(&ty, value)
            }
            _ => unreachable!("the gap check leaves only the rvalues compiled here"),
        }
    }
}

/// The syntax tree's operator for the MIR's.
fn ast_op(op: BinOp) -> ast::BinOp {
    match op {
        BinOp::Add => ast::BinOp::Add,
        BinOp::Sub => ast::BinOp::Sub,
        BinOp::Mul => ast::BinOp::Mul,
        BinOp::Div => ast::BinOp::Div,
        BinOp::Rem => ast::BinOp::Rem,
        BinOp::Eq => ast::BinOp::Eq,
        BinOp::Ne => ast::BinOp::Ne,
        BinOp::Lt => ast::BinOp::Lt,
        BinOp::Le => ast::BinOp::Le,
        BinOp::Gt => ast::BinOp::Gt,
        BinOp::Ge => ast::BinOp::Ge,
        BinOp::BitAnd => ast::BinOp::BitAnd,
        BinOp::BitOr => ast::BinOp::BitOr,
        BinOp::BitXor => ast::BinOp::BitXor,
        BinOp::Shl => ast::BinOp::Shl,
        BinOp::Shr => ast::BinOp::Shr,
    }
}
