//! Pointer parameters in codegen: each `out`,
//! `ptr` or `mut` argument is a slot of C's type whose address C gets (`out`
//! zeroed, `ptr`/`mut` holding the value); after the call `out` and `mut`
//! slots are stored into their places, as an assignment would. Array
//! arguments pass a pointer to their elements.

use inkwell::values::{BasicValueEnum, PointerValue};

use super::externs::is_nullable_handle;
use super::heap::element_of;
use super::lower::{Lowerer, POSITIONED};
use super::value::llvm_type;
use crate::ast::PassMode;
use crate::check::Type;

/// What C writes for a value of `ty`: a pointer for `Option` of a handle,
/// a byte for `bool` (C99), the type itself otherwise.
fn c_slot_type(ty: &Type) -> Type {
    match ty {
        Type::Bool => Type::U8,
        _ if is_nullable_handle(ty) => Type::Handle(String::new()),
        _ => ty.clone(),
    }
}

impl<'ctx> Lowerer<'ctx> {
    /// A slot of C's type for a pointer parameter's `ty`, for `mode`.
    pub(super) fn pointer_slot(&self, ty: &Type, mode: PassMode) -> PointerValue<'ctx> {
        self.entry_alloca(&c_slot_type(ty), mode.word())
    }

    /// Stores into `slot` what C gets first: `first` as C holds it (a
    /// value too big for C's integer panics at `at`), or zero.
    pub(super) fn fill_c_slot(
        &mut self,
        slot: PointerValue<'ctx>,
        first: Option<BasicValueEnum<'ctx>>,
        ty: &Type,
        at: crate::span::Span,
    ) {
        let first = match first {
            Some(value) => self.c_slot_value(value, ty, at),
            None => llvm_type(self.context, &c_slot_type(ty)).const_zero(),
        };
        self.builder.build_store(slot, first).expect(POSITIONED);
    }

    /// The address of the first element of `array`, of type `ty`.
    pub(super) fn first_element(&self, array: PointerValue<'ctx>, ty: &Type) -> PointerValue<'ctx> {
        let element = element_of(ty);
        let size = self.element_size(&element);
        let first = self.context.i64_type().const_zero();
        self.element_address(array, first, size)
    }

    /// `value` of type `ty` as C holds it: `bool` as a byte, `Option` of a
    /// handle as a nullable pointer, C's own integer at its width (a value
    /// too big for it panics at `at`).
    fn c_slot_value(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
        at: crate::span::Span,
    ) -> BasicValueEnum<'ctx> {
        match ty {
            Type::CInt(_) => self.c_int_out(value, ty, at),
            Type::Bool => self
                .builder
                .build_int_z_extend(value.into_int_value(), self.context.i8_type(), "c.bool")
                .expect(POSITIONED)
                .into(),
            _ if is_nullable_handle(ty) => self.nullable_to_c(value, ty),
            _ => value,
        }
    }

    /// What C left in `slot`, a pointer parameter's of type `ty`, as a
    /// Lugha value.
    pub(super) fn c_slot_result(
        &mut self,
        slot: PointerValue<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let c_type = c_slot_type(ty);
        let raw = self
            .builder
            .build_load(llvm_type(self.context, &c_type), slot, "out.value")
            .expect(POSITIONED);
        match ty {
            ty if is_nullable_handle(ty) => self.nullable_from_c(raw, ty),
            Type::Bool => self.load_element(slot, &Type::Bool),
            Type::CInt(_) => self.c_int_in(raw, ty),
            _ => raw,
        }
    }
}
