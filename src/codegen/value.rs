//! Values and types: the checker's `Type` mapped to LLVM.
//!
//! Codegen never infers types: every expression's type
//! comes from the checker's table. `Value` only remembers whether lowering
//! produced a value, nothing, or code that never finishes — blocks have no
//! `ExprId`, and divergence decides phi edges.

use inkwell::AddressSpace;
use inkwell::context::Context;
use inkwell::types::{BasicTypeEnum, IntType};
use inkwell::values::BasicValueEnum;

use super::lower::Lowerer;
use crate::ast::Type as Annotation;
use crate::check::Type;

/// The result of lowering an expression.
#[derive(Debug, Clone, Copy)]
pub(super) enum Value<'ctx> {
    Val(BasicValueEnum<'ctx>),
    /// Statements, blocks without a tail, `if` without `else`, void calls.
    Void,
}

/// The LLVM type of a value of type `ty`.
pub(super) fn llvm_type<'ctx>(context: &'ctx Context, ty: &Type) -> BasicTypeEnum<'ctx> {
    match ty {
        Type::I32 => context.i32_type().into(),
        Type::I64 => context.i64_type().into(),
        Type::U8 => context.i8_type().into(),
        Type::F64 => context.f64_type().into(),
        Type::U32 => context.i32_type().into(),
        Type::U64 => context.i64_type().into(),
        Type::F32 => context.f32_type().into(),
        Type::I8 => context.i8_type().into(),
        Type::Char => context.i32_type().into(),
        Type::I16 | Type::U16 => context.i16_type().into(),
        // C's own integer at its width on the target, settled before lowering.
        Type::CInt(c) => {
            let bits = std::num::NonZeroU32::new(u32::from(c.bytes) * 8)
                .expect("C integer widths are settled before lowering");
            context
                .custom_width_int_type(bits)
                .expect("4 or 8 bytes is a valid integer width")
                .into()
        }
        Type::Bool => context.bool_type().into(),
        // Strings, arrays and boxes are pointers to heap objects.
        // Handles are C pointers.
        // Tasks, channels and actor handles are pointers to runtime objects.
        Type::String
        | Type::Array(_)
        | Type::Ref(_)
        | Type::Weak(_)
        | Type::Handle(_)
        | Type::Task(_)
        | Type::Chan(_, _)
        | Type::Actor(..) => context.ptr_type(AddressSpace::default()).into(),
        // Declared by `declare_enums` before anything is lowered.
        Type::Enum(_, _) | Type::Option(_) => context
            .get_struct_type(&ty.to_string())
            .expect("enums are declared before lowering")
            .into(),
        // Declared by `declare_structs` before anything is lowered.
        Type::Struct(..) => context
            .get_struct_type(&ty.to_string())
            .expect("structs are declared before lowering")
            .into(),
        // `{ code, env }`: the function, then its environment;
        // `{ table, box }` for an interface value.
        Type::Fun(..) | Type::Own(_) | Type::Interface(..) => {
            let ptr = context.ptr_type(AddressSpace::default());
            context.struct_type(&[ptr.into(), ptr.into()], false).into()
        }
        // `{ elements, count }`: C's pointer and how many `T`s it has.
        Type::View(..) => {
            let ptr = context.ptr_type(AddressSpace::default());
            context
                .struct_type(&[ptr.into(), context.i64_type().into()], false)
                .into()
        }
        // `()` is the empty struct `{}`: no bytes, one value.
        Type::Unit => context.struct_type(&[], false).into(),
        Type::Never | Type::Error => unreachable!("checked: {ty} is not a value type"),
        // The gate stops generic programs before codegen.
        Type::Param(_) => unreachable!("codegen never sees a type parameter"),
    }
}

/// The LLVM integer type of `i32`, `i64`, `u8` or `bool`.
pub(super) fn int_type<'ctx>(context: &'ctx Context, ty: &Type) -> IntType<'ctx> {
    llvm_type(context, ty).into_int_type()
}

/// `i8`, `i16`, `i32` and `i64` are signed; the `u` types are not.
pub(super) fn is_signed(ty: &Type) -> bool {
    matches!(ty, Type::I8 | Type::I16 | Type::I32 | Type::I64)
}

/// True for values held in memory and passed to functions as a pointer to
/// the caller's storage: structs and enums.
pub(super) fn is_aggregate(ty: &Type) -> bool {
    matches!(ty, Type::Struct(_, _) | Type::Enum(_, _) | Type::Option(_))
}

impl<'ctx> Lowerer<'ctx> {
    /// The type an annotation declares, as the checker resolved it
    /// (a name means what it means in the module it is written in).
    pub(super) fn annotation_type(&self, ty: &Annotation) -> Type {
        let ty = self.annotations.get(&ty.span);
        self.concrete(ty.expect("checked: every written type is resolved"))
    }
}

/// `()`'s one value: the empty struct `{}`.
pub(super) fn unit_value(context: &Context) -> BasicValueEnum<'_> {
    context.const_struct(&[], false).into()
}
