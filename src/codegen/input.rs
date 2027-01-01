//! Input and interpolation in codegen:
//! `"a {x} b"` as a chain of `lugha_rt_str_concat`, and the intrinsics
//! `args` and `parse_f64` through the runtime; `parse_i64`, `parse_u64`
//! and `string_from_utf8` as calls of their prelude helpers.

use inkwell::IntPredicate;
use inkwell::values::{BasicValueEnum, ValueKind};

use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// A number or `bool` as text, exactly as `to_string` gives it.
    pub(super) fn text_of(
        &mut self,
        ty: &Type,
        value: BasicValueEnum<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let suffix = match ty {
            Type::I32 => "i32",
            Type::I64 => "i64",
            Type::U8 => "u8",
            Type::F64 => "f64",
            Type::U16 | Type::U32 | Type::U64 => "u64",
            Type::I8 | Type::I16 => "i64",
            Type::F32 => "f32",
            Type::Char => "char",
            _ => "bool",
        };
        let name = format!("lugha_rt_to_string_{suffix}");
        let convert = self.runtime(&name, std::slice::from_ref(ty), Some(Type::String));
        let arg = self.abi_value(ty, value);
        let call = self
            .builder
            .build_call(convert, &[arg], "text")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            ValueKind::Basic(text) => text,
            ValueKind::Instruction(_) => unreachable!("to_string returns a string"),
        }
    }

    /// Calls runtime function `name`, which returns a string-like pointer.
    pub(super) fn call_runtime_value(
        &mut self,
        name: &str,
        params: &[Type],
        args: &[BasicValueEnum<'ctx>],
    ) -> BasicValueEnum<'ctx> {
        let function = self.runtime(name, params, Some(Type::String));
        let args: Vec<_> = args.iter().map(|a| (*a).into()).collect();
        let call = self
            .builder
            .build_call(function, &args, "rt")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            ValueKind::Basic(value) => value,
            ValueKind::Instruction(_) => unreachable!("`{name}` returns a value"),
        }
    }

    /// `parse_f64(text)`: `Some` with the number the runtime read, else
    /// `None`.
    pub(super) fn parse_f64(&mut self, text: BasicValueEnum<'ctx>) -> BasicValueEnum<'ctx> {
        let name = "parse_f64";
        let ty = Type::F64;
        // The runtime writes the number here and returns whether it parsed.
        let out = self.entry_alloca(&ty, "parsed");
        let zero: BasicValueEnum = self.context.f64_type().const_zero().into();
        self.builder.build_store(out, zero).expect(POSITIONED);
        let parse = self.runtime(
            &format!("lugha_rt_{name}"),
            &[Type::String, Type::String],
            Some(Type::I32),
        );
        let call = self
            .builder
            .build_call(parse, &[text.into(), out.into()], "ok")
            .expect(POSITIONED);
        let ValueKind::Basic(ok) = call.try_as_basic_value() else {
            unreachable!("the parsers return a flag")
        };
        let llvm = super::value::llvm_type(self.context, &ty);
        let number = self
            .builder
            .build_load(llvm, out, "number")
            .expect(POSITIONED);
        let option = Type::Option(Box::new(ty));
        let some = self.construct_values(&option, "Some", vec![number]);
        let none = self.construct_values(&option, "None", Vec::new());
        let zero32 = self.context.i32_type().const_zero();
        let parsed = self
            .builder
            .build_int_compare(IntPredicate::NE, ok.into_int_value(), zero32, "parsed")
            .expect(POSITIONED);
        self.builder
            .build_select(parsed, some, none, "option")
            .expect(POSITIONED)
    }

    /// A new string of `text`'s bytes `from..to`, panicking at `at` unless
    /// `0 <= from <= to <= text.len`.
    pub(super) fn slice_values(
        &mut self,
        text: BasicValueEnum<'ctx>,
        from: BasicValueEnum<'ctx>,
        to: BasicValueEnum<'ctx>,
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let file = self.file_name(at);
        let (line, col) = self.source.line_col(at);
        let i64_type = self.context.i64_type();
        let params = [
            Type::String,
            Type::I64,
            Type::I64,
            Type::String,
            Type::I64,
            Type::I64,
        ];
        let slice = self.runtime("lugha_rt_str_slice", &params, Some(Type::String));
        let args = [
            text.into(),
            from.into(),
            to.into(),
            file.into(),
            i64_type.const_int(line as u64, false).into(),
            i64_type.const_int(col as u64, false).into(),
        ];
        let call = self
            .builder
            .build_call(slice, &args, "slice")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            ValueKind::Basic(value) => value,
            ValueKind::Instruction(_) => unreachable!("lugha_rt_str_slice returns a string"),
        }
    }
}
