//! Views of C's memory: `{ elements, count }`, C's pointer and how many
//! `T`s it has. Nothing is counted or freed: the memory is C's. Indexing is
//! bounds-checked against the count; writes go straight to C.

use inkwell::IntPredicate;
use inkwell::values::{BasicValueEnum, IntValue, PointerValue};

use super::lower::{Lowerer, POSITIONED};
use super::value::llvm_type;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// The view `{ pointer, count }`.
    pub(super) fn view_value(
        &self,
        pointer: PointerValue<'ctx>,
        count: IntValue<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let ty = Type::View(false, Box::new(Type::U8));
        let llvm = llvm_type(self.context, &ty).into_struct_type();
        let b = &self.builder;
        let view = b
            .build_insert_value(llvm.get_undef(), pointer, 0, "view")
            .expect("a view has 2 fields");
        b.build_insert_value(view, count, 1, "view")
            .expect("a view has 2 fields")
            .into_struct_value()
            .into()
    }

    /// A view's pointer and count.
    pub(super) fn view_parts(
        &self,
        view: BasicValueEnum<'ctx>,
    ) -> (PointerValue<'ctx>, IntValue<'ctx>) {
        let view = view.into_struct_value();
        let b = &self.builder;
        let pointer = b
            .build_extract_value(view, 0, "elements")
            .expect("a view has 2 fields");
        let count = b
            .build_extract_value(view, 1, "count")
            .expect("a view has 2 fields");
        (pointer.into_pointer_value(), count.into_int_value())
    }

    /// The address of element `i` of the view at `pointer`, unchecked.
    pub(super) fn view_address(
        &self,
        pointer: PointerValue<'ctx>,
        i: IntValue<'ctx>,
        element: &Type,
    ) -> PointerValue<'ctx> {
        self.address_after(pointer, 0, i, self.element_size(element))
    }

    /// `v.slice(from, to)` of the view `(pointer, count)` of `element`s:
    /// out of bounds panics at `at`.
    pub(super) fn view_slice(
        &mut self,
        (pointer, count): (PointerValue<'ctx>, IntValue<'ctx>),
        element: &Type,
        (from, to): (IntValue<'ctx>, IntValue<'ctx>),
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        // `0 <= from <= to <= count`; unsigned compares catch negatives.
        let backwards = self
            .builder
            .build_int_compare(IntPredicate::UGT, from, to, "backwards")
            .expect(POSITIONED);
        let past = self
            .builder
            .build_int_compare(IntPredicate::UGT, to, count, "past")
            .expect(POSITIONED);
        let bad = self
            .builder
            .build_or(backwards, past, "bad")
            .expect(POSITIONED);
        self.panic_if(bad, "slice out of bounds of a view", at);
        let start = self.view_address(pointer, from, element);
        let len = self
            .builder
            .build_int_sub(to, from, "len")
            .expect(POSITIONED);
        self.view_value(start, len)
    }

    /// `v.to_array()` of the view `(pointer, count)` of `element`s.
    pub(super) fn view_to_array(
        &mut self,
        (pointer, count): (PointerValue<'ctx>, IntValue<'ctx>),
        element: &Type,
    ) -> PointerValue<'ctx> {
        // C's integers change width on the way: one at a time.
        if matches!(element, Type::CInt(_)) {
            let seen = super::c_ints::lugha_view(element);
            let array = self.new_array(count, &seen);
            let size = self.element_size(&seen);
            self.view_each(count, |this, i| {
                let from = this.view_address(pointer, i, element);
                let value = this.load_element(from, element);
                let to = this.element_address(array, i, size);
                this.store_element(to, &seen, value);
            });
            return array;
        }
        let array = self.new_array(count, element);
        let first = self.element_address(array, self.context.i64_type().const_zero(), 0);
        let bytes = self.view_bytes(count, element);
        self.builder
            .build_memcpy(first, 1, pointer, 1, bytes)
            .expect(POSITIONED);
        array
    }

    /// `m.copy_from(xs)` into the view `(pointer, count)` of `element`s:
    /// lengths that differ panic at `at.0`, an element C's integer can't
    /// hold at `at.1`, the array's place.
    pub(super) fn view_copy_from(
        &mut self,
        (pointer, count): (PointerValue<'ctx>, IntValue<'ctx>),
        element: &Type,
        array: PointerValue<'ctx>,
        at: (usize, crate::span::Span),
    ) {
        let len = self.length(array);
        let differ = self
            .builder
            .build_int_compare(IntPredicate::NE, len, count, "differ")
            .expect(POSITIONED);
        self.panic_if(
            differ,
            "copy_from: the array's length isn't the view's",
            at.0,
        );
        if matches!(element, Type::CInt(_)) {
            let seen = super::c_ints::lugha_view(element);
            let size = self.element_size(&seen);
            self.view_each(count, |this, i| {
                let from = this.element_address(array, i, size);
                let value = this.load_element(from, &seen);
                let value = this.c_int_out(value, element, at.1);
                let to = this.view_address(pointer, i, element);
                this.store_element(to, element, value);
            });
            return;
        }
        let first = self.element_address(array, self.context.i64_type().const_zero(), 0);
        let bytes = self.view_bytes(count, element);
        // C's memory may overlap anything the program can reach.
        self.builder
            .build_memmove(pointer, 1, first, 1, bytes)
            .expect(POSITIONED);
    }

    /// The view of `count` `element`s at C's `pointer`: a length too
    /// large, a null `pointer` with elements, or one not aligned for them
    /// panics at `at`.
    pub(super) fn checked_view(
        &mut self,
        pointer: PointerValue<'ctx>,
        count: IntValue<'ctx>,
        element: &Type,
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let i64_type = self.context.i64_type();
        // A view's length is an `i64` and its size in bytes must not wrap:
        // past that, `n` would read as negative or wrap the bounds check.
        let ptr = self.target.pointer_bytes();
        let (size, align) = super::structs::layout(element, &self.structs, &self.enums, ptr);
        let limit = i64_type.const_int(i64::MAX as u64 / size.max(1), false);
        let too_long = self
            .builder
            .build_int_compare(IntPredicate::UGT, count, limit, "too_long")
            .expect(POSITIONED);
        self.panic_if(too_long, "view length too large", at);
        let b = &self.builder;
        let address = b
            .build_ptr_to_int(pointer, i64_type, "address")
            .expect(POSITIONED);
        let null = b
            .build_int_compare(IntPredicate::EQ, address, i64_type.const_zero(), "null")
            .expect(POSITIONED);
        let some = b
            .build_int_compare(IntPredicate::NE, count, i64_type.const_zero(), "some")
            .expect(POSITIONED);
        let empty_null = b.build_and(null, some, "null.some").expect(POSITIONED);
        self.panic_if(empty_null, "NULL CPtr given to view", at);
        let rem = self
            .builder
            .build_int_unsigned_rem(address, i64_type.const_int(align, false), "rem")
            .expect(POSITIONED);
        let misaligned = self
            .builder
            .build_int_compare(IntPredicate::NE, rem, i64_type.const_zero(), "misaligned")
            .expect(POSITIONED);
        self.panic_if(misaligned, "a CPtr not aligned for the view's elements", at);
        self.view_value(pointer, count)
    }

    /// Runs `body` with each index from 0 below `count`.
    fn view_each(
        &mut self,
        count: IntValue<'ctx>,
        mut body: impl FnMut(&mut Self, IntValue<'ctx>),
    ) {
        let i64_type = self.context.i64_type();
        let counter = self.entry_alloca(&Type::I64, "each.i");
        self.builder
            .build_store(counter, i64_type.const_zero())
            .expect(POSITIONED);
        let (cond, step, exit) = (
            self.append("each.cond"),
            self.append("each.body"),
            self.append("each.end"),
        );
        self.builder
            .build_unconditional_branch(cond)
            .expect(POSITIONED);
        self.builder.position_at_end(cond);
        let i = self
            .builder
            .build_load(i64_type, counter, "i")
            .expect(POSITIONED)
            .into_int_value();
        let more = self
            .builder
            .build_int_compare(IntPredicate::ULT, i, count, "more")
            .expect(POSITIONED);
        self.builder
            .build_conditional_branch(more, step, exit)
            .expect(POSITIONED);
        self.builder.position_at_end(step);
        body(self, i);
        let next = self
            .builder
            .build_int_add(i, i64_type.const_int(1, false), "next")
            .expect(POSITIONED);
        self.builder.build_store(counter, next).expect(POSITIONED);
        self.builder
            .build_unconditional_branch(cond)
            .expect(POSITIONED);
        self.builder.position_at_end(exit);
    }

    /// `count` elements of `element`, in bytes.
    fn view_bytes(&self, count: IntValue<'ctx>, element: &Type) -> IntValue<'ctx> {
        let size = self
            .context
            .i64_type()
            .const_int(self.element_size(element), false);
        self.builder
            .build_int_mul(count, size, "bytes")
            .expect(POSITIONED)
    }
}
