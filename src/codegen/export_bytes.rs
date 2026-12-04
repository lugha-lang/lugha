//! Bytes across an export, `u8[]` and `Option<u8[]>`: a parameter is C's
//! pointer and count, as a callback's array is, copied into a new array on
//! entry (`NULL` is `None`); a result is the prelude's `$Bytes`, C's
//! `LughaBytes`, holding a `malloc`ed copy C frees (`NULL` only for
//! `None`). Neither side keeps the other's memory past the call.

use inkwell::values::BasicValueEnum;

use super::lower::{Lowerer, POSITIONED};
use crate::check::{CInt, CIntKind, Type};

/// The prelude's `$Bytes` struct: C's `LughaBytes`.
pub(super) const BYTES: &str = "$prelude.$Bytes";

/// The `$Bytes` struct type.
pub(super) fn bytes_struct() -> Type {
    Type::Struct(BYTES.to_string(), Vec::new())
}

/// C's two parameters for a bytes parameter: the pointer and its count,
/// C's `size_t`, `pointer_bytes` wide.
pub(super) fn bytes_params(pointer_bytes: u8) -> [Type; 2] {
    [
        Type::Handle("CPtr".to_string()),
        Type::CInt(CInt {
            kind: CIntKind::Size,
            bytes: pointer_bytes,
        }),
    ]
}

impl<'ctx> Lowerer<'ctx> {
    /// The Lugha value of type `ty`, `u8[]` or `Option<u8[]>`, from C's
    /// `pointer` and `count`: a copy, or `None` for `NULL`.
    pub(super) fn bytes_from_c(
        &mut self,
        ty: &Type,
        (pointer, count): (BasicValueEnum<'ctx>, BasicValueEnum<'ctx>),
    ) -> BasicValueEnum<'ctx> {
        // The count is C's `size_t`: 4 bytes on a 32-bit target, widened.
        let count = count.into_int_value();
        let count: BasicValueEnum = if count.get_type().get_bit_width() == 64 {
            count.into()
        } else {
            self.builder
                .build_int_z_extend(count, self.context.i64_type(), "count")
                .expect(POSITIONED)
                .into()
        };
        let copy = |this: &mut Self| {
            this.rt(
                "lugha_rt_export_bytes_in",
                &[Type::String, Type::I64],
                Some(Type::String),
                &[pointer, count],
            )
            .expect("lugha_rt_export_bytes_in returns the array")
        };
        if !matches!(ty, Type::Option(_)) {
            return copy(self);
        }
        let is_null = self
            .builder
            .build_is_null(pointer.into_pointer_value(), "bytes.none")
            .expect(POSITIONED);
        let (some_block, none_block, join) = (
            self.append("bytes.some"),
            self.append("bytes.none"),
            self.append("bytes.in"),
        );
        self.builder
            .build_conditional_branch(is_null, none_block, some_block)
            .expect(POSITIONED);
        self.builder.position_at_end(some_block);
        let array = copy(self);
        let some = self.construct_values(ty, "Some", vec![array]);
        let some_end = self.builder.get_insert_block().expect(POSITIONED);
        self.branch(join);
        self.builder.position_at_end(none_block);
        let none = self.construct_values(ty, "None", Vec::new());
        let none_end = self.builder.get_insert_block().expect(POSITIONED);
        self.branch(join);
        self.builder.position_at_end(join);
        let phi = self
            .builder
            .build_phi(some.get_type(), "bytes.option")
            .expect(POSITIONED);
        phi.add_incoming(&[(&some, some_end), (&none, none_end)]);
        phi.as_basic_value()
    }

    /// The `LughaBytes` C gets for `value` of type `ty`, `u8[]` or
    /// `Option<u8[]>`: a `malloc`ed copy, `{ NULL, 0 }` for `None`.
    pub(super) fn bytes_to_c(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let shell = super::value::llvm_type(self.context, &bytes_struct()).into_struct_type();
        let Type::Option(inner) = ty else {
            return self.bytes_copied(value, shell);
        };
        let slot = self.entry_alloca(ty, "bytes.opt");
        self.builder.build_store(slot, value).expect(POSITIONED);
        let (some, payloads) = self.variant(ty, "Some");
        let is_some = self
            .builder
            .build_int_compare(
                inkwell::IntPredicate::EQ,
                self.tag(ty, slot),
                self.context.i32_type().const_int(u64::from(some), false),
                "is.some",
            )
            .expect(POSITIONED);
        let (some_block, none_block, join) = (
            self.append("bytes.some"),
            self.append("bytes.none"),
            self.append("bytes.out"),
        );
        self.builder
            .build_conditional_branch(is_some, some_block, none_block)
            .expect(POSITIONED);
        self.builder.position_at_end(some_block);
        let address = self.payload_address(ty, slot, &payloads, 0);
        let array = self
            .builder
            .build_load(
                super::value::llvm_type(self.context, inner),
                address,
                "bytes",
            )
            .expect(POSITIONED);
        let copied = self.bytes_copied(array, shell);
        let some_end = self.builder.get_insert_block().expect(POSITIONED);
        self.branch(join);
        self.builder.position_at_end(none_block);
        let none: BasicValueEnum = shell.const_zero().into();
        self.branch(join);
        self.builder.position_at_end(join);
        let phi = self.builder.build_phi(shell, "bytes.c").expect(POSITIONED);
        phi.add_incoming(&[(&copied, some_end), (&none, none_block)]);
        phi.as_basic_value()
    }

    /// `LughaBytes` holding a `malloc`ed copy of `array`, a `u8[]`, as
    /// the struct `shell`: its count at C's `size_t` width.
    fn bytes_copied(
        &mut self,
        array: BasicValueEnum<'ctx>,
        shell: inkwell::types::StructType<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let data = self
            .rt(
                "lugha_rt_export_bytes_out",
                &[Type::String],
                Some(Type::String),
                &[array],
            )
            .expect("lugha_rt_export_bytes_out returns the copy");
        // An array starts with its length.
        let len = self
            .builder
            .build_load(
                self.context.i64_type(),
                array.into_pointer_value(),
                "bytes.len",
            )
            .expect(POSITIONED)
            .into_int_value();
        let width = shell
            .get_field_type_at_index(1)
            .expect("`$Bytes` has two fields")
            .into_int_type();
        // A Lugha array's length fits the target's `size_t`: it is in
        // that target's memory.
        let len = if width.get_bit_width() == 64 {
            len
        } else {
            self.builder
                .build_int_truncate(len, width, "bytes.len")
                .expect(POSITIONED)
        };
        let with_data = self
            .builder
            .build_insert_value(shell.get_undef(), data, 0, "bytes.c")
            .expect("`$Bytes` has two fields");
        self.builder
            .build_insert_value(with_data, len, 1, "bytes.c")
            .expect("`$Bytes` has two fields")
            .into_struct_value()
            .into()
    }
}
