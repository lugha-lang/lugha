//! A MIR body's values in LLVM: operands, and the rvalues compiled so far,
//! each through codegen's own helpers (overflow checks, comparisons,
//! layouts). Places are `places.rs`'s; arrays and boxes `heap.rs`'s.

use inkwell::values::BasicValueEnum;

use super::body::Emitter;
use super::types::int_type;
use crate::ast;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
use crate::codegen::value::{is_signed, llvm_type};
use crate::mir::{Aggregate, BinOp, Const, FloatTy, Operand, Place, Rvalue, UnOp};

impl<'ctx> Emitter<'_, 'ctx> {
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
                Const::Fn(name) => self.types.values[name].clone(),
                Const::Null => Type::Handle(crate::check::CPTR.to_string()),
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
                Const::Null => context.ptr_type(Default::default()).const_null().into(),
                // `{ code, null }`: no captures.
                Const::Fn(name) => {
                    let ptr = context.ptr_type(Default::default());
                    let pair = context.struct_type(&[ptr.into(), ptr.into()], false);
                    let code = self.functions[name].as_global_value().as_pointer_value();
                    (pair.const_named_struct(&[code.into(), ptr.const_null().into()])).into()
                }
            },
        }
    }

    /// The value `rvalue` computes, written into a place of type `dest`.
    pub(super) fn rvalue(&mut self, rvalue: &Rvalue, dest: &Type) -> BasicValueEnum<'ctx> {
        if let Some(value) = self.view_value(rvalue, dest) {
            return value;
        }
        match rvalue {
            Rvalue::Use(a) => self.operand(a),
            Rvalue::Binary(op, _, a, b, at) => {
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
                    _ => self.l.arithmetic(op, ty, a, b, *at),
                }
            }
            Rvalue::Unary(op, _, a, at) => {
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
                        self.l.arithmetic(ast::BinOp::Sub, ty, zero, value, *at)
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
            Rvalue::Aggregate(Aggregate::Array, parts) => self.array(parts, dest),
            Rvalue::Aggregate(Aggregate::Env(_, fields), parts) => self.env(fields, parts),
            Rvalue::Closure(name, env) => {
                let env = self.operand(env);
                let code = self.functions[name].as_global_value().as_pointer_value();
                let ptr = self.l.context.ptr_type(Default::default());
                let pair = self.l.context.struct_type(&[ptr.into(), ptr.into()], false);
                let build = &self.l.builder;
                let pair = build.build_insert_value(pair.get_undef(), code, 0, "code");
                let pair = pair.expect(POSITIONED);
                let pair = build
                    .build_insert_value(pair, env, 1, "env")
                    .expect(POSITIONED);
                pair.into_struct_value().into()
            }
            Rvalue::Repeat(value, count, at) => self.repeat(value, (count, *at), dest),
            Rvalue::Len(place) => self.len(place),
            Rvalue::Pop(place, boxed, at) => self.pop(place, *boxed, *at),
            Rvalue::RefNew(value, at) => self.ref_new(value, *at, dest),
            Rvalue::RefGet(r) => self.ref_get(r),
            Rvalue::WeakNew(r) => {
                let Type::Ref(inner) = self.operand_type(r) else {
                    unreachable!("`Weak.new` takes a `Ref`")
                };
                let box_ptr = self.operand(r);
                self.l.weak_new_value(box_ptr, &inner)
            }
            Rvalue::WeakGet(w) => {
                let Type::Weak(inner) = self.operand_type(w) else {
                    unreachable!("`get` reads a `Weak`")
                };
                let cell = self.operand(w);
                self.l.weak_get_value(cell, &inner)
            }
            // Built from the MIR's shapes: codegen's own helpers call the
            // derived `Debug` methods it compiles from the syntax tree.
            Rvalue::Debug(a, ty, shapes) => {
                let value = self.operand(a);
                let forms = super::debug::Forms {
                    types: self.types,
                    shapes,
                };
                forms.text(self.l, value, ty)
            }
            Rvalue::Concat(a, b) if matches!(dest, Type::Array(_)) => self.join(a, b, dest),
            Rvalue::Concat(a, b) => {
                let (a, b) = (self.operand(a), self.operand(b));
                self.l.string_binary(ast::BinOp::Add, a, b)
            }
            Rvalue::Number(op, _, args, at) => self.number(op, (args, *at), dest),
            Rvalue::Same(a, b) => self.same(a, b),
            // A new box holding the value, whose holder it takes over,
            // paired with the table.
            Rvalue::Box(value, table) => {
                let (concrete, _) = self.types.table(table);
                let value = self.operand(value);
                let boxed = self.l.new_box(&concrete, value);
                let table = super::interfaces::table_of(self.l, self.types, table);
                self.l.pair(table, boxed).into()
            }
            // Whether the table's identity is the type's.
            Rvalue::Holds(value, ty) => {
                let ty = self
                    .types
                    .check(ty)
                    .expect("the gap check found every type");
                let pair = self.operand(value).into_struct_value();
                let (table, _) = self.l.parts(pair);
                let identity = self.l.slot(table, 0);
                let id = self.l.type_id(&ty);
                (self.l.builder)
                    .build_int_compare(inkwell::IntPredicate::EQ, identity, id, "holds")
                    .expect(POSITIONED)
                    .into()
            }
            // Never counted: a write copies it first.
            Rvalue::Included(bytes) => self.l.included_bytes(bytes).into(),
            // The reader's own holder: a frozen constant's count never
            // changes, but its retain is what codegen's copy does too.
            Rvalue::Global(key) => {
                let (global, ty) = self.l.const_globals[key].clone();
                let value = (self.l.builder)
                    .build_load(
                        llvm_type(self.l.context, &ty),
                        global.as_pointer_value(),
                        "const",
                    )
                    .expect(POSITIONED);
                self.l
                    .rc_value(value, &ty, crate::codegen::rc::RcOp::Retain);
                value
            }
            Rvalue::Text(a, _) => {
                let ty = self.operand_type(a);
                let value = self.operand(a);
                self.l.text_of(&ty, value)
            }
            other => (self.runtime_value(other, dest))
                .expect("the gap check leaves only the rvalues compiled here"),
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
