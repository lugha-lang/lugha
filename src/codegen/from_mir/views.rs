//! Views of C's memory and `extern union`s from the MIR, through
//! codegen's own halves: a view is `{ pointer, count }`, its elements read
//! and written in C's memory at C's widths, bounds-checked; a union is its
//! bytes, a field read or written at its start.

use inkwell::values::{BasicValueEnum, IntValue, PointerValue};

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
use crate::mir::{Operand, Rvalue};
use crate::span::Span;

impl<'ctx> Emitter<'_, 'ctx> {
    /// `ty` with C's integers settled for the target, as codegen's own
    /// tables hold them.
    pub(super) fn settled(&self, ty: &Type) -> Type {
        let mut settled =
            crate::codegen::c_ints::settled_types(std::slice::from_ref(ty), self.l.target);
        settled.pop().expect("one type in, one out")
    }

    /// The view value at `at`'s pointer and count.
    fn view_at(&self, at: PointerValue<'ctx>) -> (PointerValue<'ctx>, IntValue<'ctx>) {
        let ty = Type::View(false, Box::new(Type::U8));
        let llvm = crate::codegen::value::llvm_type(self.l.context, &ty);
        let view = (self.l.builder)
            .build_load(llvm, at, "view")
            .expect(POSITIONED);
        self.l.view_parts(view)
    }

    /// The address of element `index` of the view held at `at`, of type
    /// `ty`, checked against its count at `open`; and the element's type.
    pub(super) fn view_element(
        &mut self,
        at: PointerValue<'ctx>,
        ty: &Type,
        index: IntValue<'ctx>,
        open: usize,
    ) -> (PointerValue<'ctx>, Type) {
        let Type::View(_, element) = self.settled(ty) else {
            unreachable!("an index step into a view")
        };
        let (pointer, count) = self.view_at(at);
        self.l.bounds_check(count, index, open);
        (self.l.view_address(pointer, index, &element), *element)
    }

    /// The count of the view held at `at`.
    pub(super) fn view_len(&self, at: PointerValue<'ctx>) -> BasicValueEnum<'ctx> {
        self.view_at(at).1.into()
    }

    /// `rvalue`'s value, of type `dest`, when it works on a view or builds
    /// a union; `None` for any other.
    pub(super) fn view_value(
        &mut self,
        rvalue: &Rvalue,
        dest: &Type,
    ) -> Option<BasicValueEnum<'ctx>> {
        Some(match rvalue {
            Rvalue::ViewOf(pointer, count, at) => {
                let Type::View(_, element) = self.settled(dest) else {
                    unreachable!("a view's type")
                };
                let pointer = self.operand(pointer).into_pointer_value();
                let count = self.operand(count).into_int_value();
                self.l.checked_view(pointer, count, &element, *at)
            }
            Rvalue::Slice(v, from, to, at) if matches!(self.operand_type(v), Type::View(..)) => {
                let element = self.view_element_type(v);
                let view = self.operand(v);
                let view = self.l.view_parts(view);
                let from = self.operand(from).into_int_value();
                let to = self.operand(to).into_int_value();
                self.l.view_slice(view, &element, (from, to), *at)
            }
            Rvalue::ViewArray(v) => {
                let element = self.view_element_type(v);
                let view = self.operand(v);
                let view = self.l.view_parts(view);
                self.l.view_to_array(view, &element).into()
            }
            Rvalue::CopyFrom(v, array, at, from) => {
                let element = self.view_element_type(v);
                let view = self.operand(v);
                let view = self.l.view_parts(view);
                let array = self.operand(array).into_pointer_value();
                let from = Span::new(*from, *from);
                self.l.view_copy_from(view, &element, array, (*at, from));
                let unit = crate::codegen::value::llvm_type(self.l.context, &Type::Unit);
                unit.const_zero()
            }
            Rvalue::Aggregate(crate::mir::Aggregate::Union { field, .. }, parts) => {
                self.union_literal(dest, field, &parts[0])
            }
            _ => return None,
        })
    }

    /// The elements' type, C's integers settled, of the view `v`.
    fn view_element_type(&mut self, v: &Operand) -> Type {
        let ty = self.operand_type(v);
        match self.settled(&ty) {
            Type::View(_, element) => *element,
            other => unreachable!("a view's operation on {other}"),
        }
    }

    /// A union of type `ty` with `field` written `value`, its other bytes
    /// zero.
    fn union_literal(&mut self, ty: &Type, field: &str, value: &Operand) -> BasicValueEnum<'ctx> {
        let field_ty = (self.l.structs[&ty.to_string()].iter())
            .find(|(name, _)| name == field)
            .map(|(_, ty)| ty.clone())
            .expect("the union's field");
        let value = self.operand(value);
        let slot = self.l.entry_alloca(ty, "union");
        let llvm = crate::codegen::value::llvm_type(self.l.context, ty);
        (self.l.builder)
            .build_store(slot, llvm.const_zero())
            .expect(POSITIONED);
        self.l.store_element(slot, &field_ty, value);
        (self.l.builder)
            .build_load(llvm, slot, "union")
            .expect(POSITIONED)
    }
}
