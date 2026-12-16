//! Calls into the C runtime (`runtime/core/lugha_rt.c`): intrinsics,
//! panics, and string literals laid out as the runtime expects.

use std::collections::HashMap;

use inkwell::AddressSpace;
use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValueEnum, FunctionValue, PointerValue, ValueKind,
};

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use super::value::Value;
use crate::ast::Expr;
use crate::check::Type;

/// Interned string-literal globals and the source file name, per module.
#[derive(Default)]
pub(super) struct Constants<'ctx> {
    strings: HashMap<String, PointerValue<'ctx>>,
    /// File names for panic locations, by name.
    files: HashMap<String, PointerValue<'ctx>>,
}

/// The runtime's name for a primitive or string type, as in `lugha_rt_print_<name>`.
pub(super) fn suffix(ty: &Type) -> &'static str {
    match ty {
        Type::I32 => "i32",
        Type::I64 => "i64",
        Type::U8 => "u8",
        Type::F64 => "f64",
        // `u32` prints through the `u64` functions, zero-extended, and
        // `i8`/`i16`/`u16` through the 64-bit ones, extended.
        Type::U16 | Type::U32 | Type::U64 => "u64",
        Type::I8 | Type::I16 => "i64",
        Type::F32 => "f32",
        Type::Char => "char",
        Type::Bool => "bool",
        Type::String => "str",
        _ => unreachable!("checked: intrinsics take primitives or strings"),
    }
}

impl<'ctx> Lowerer<'ctx> {
    /// The runtime function `name`, declared on first use. `bool` and `u8`
    /// cross as zero-extended `i32`, so no C parameter-extension rules apply.
    pub(super) fn runtime(
        &self,
        name: &str,
        params: &[Type],
        returns: Option<Type>,
    ) -> FunctionValue<'ctx> {
        if let Some(function) = self.module.get_function(name) {
            return function;
        }
        let abi = |ty: &Type| -> BasicMetadataTypeEnum<'ctx> {
            match ty {
                Type::Bool | Type::U8 => self.context.i32_type().into(),
                Type::U32 | Type::U16 | Type::I8 | Type::I16 => self.context.i64_type().into(),
                Type::String => self.context.ptr_type(AddressSpace::default()).into(),
                _ => super::value::llvm_type(self.context, ty).into(),
            }
        };
        let params: Vec<_> = params.iter().map(abi).collect();
        let fn_type = match &returns {
            Some(Type::String) => self
                .context
                .ptr_type(AddressSpace::default())
                .fn_type(&params, false),
            Some(ty) => super::value::llvm_type(self.context, ty).fn_type(&params, false),
            None => self.context.void_type().fn_type(&params, false),
        };
        self.module
            .add_function(name, fn_type, Some(Linkage::External))
    }

    /// Calls `lugha_rt_init` (it runs `GC_INIT()`), first thing in the C `main`.
    /// Widens `bool`/`u8` to the runtime's `i32` parameters, `u32` and
    /// `u16` to the `u64` ones, and `i8`/`i16` to the `i64` ones.
    pub(super) fn abi_value(
        &self,
        ty: &Type,
        value: BasicValueEnum<'ctx>,
    ) -> BasicMetadataValueEnum<'ctx> {
        match ty {
            Type::Bool | Type::U8 => {
                let i32_type = self.context.i32_type();
                self.builder
                    .build_int_z_extend(value.into_int_value(), i32_type, "abi")
                    .expect(POSITIONED)
                    .into()
            }
            Type::U32 | Type::U16 => {
                let i64_type = self.context.i64_type();
                self.builder
                    .build_int_z_extend(value.into_int_value(), i64_type, "abi")
                    .expect(POSITIONED)
                    .into()
            }
            Type::I8 | Type::I16 => {
                let i64_type = self.context.i64_type();
                self.builder
                    .build_int_s_extend(value.into_int_value(), i64_type, "abi")
                    .expect(POSITIONED)
                    .into()
            }
            _ => value.into(),
        }
    }

    /// A string literal: a private constant `{ i64 len, [len+1 x i8] }` with a
    /// trailing NUL; the value is a pointer to it. Shared per text.
    pub(super) fn string_literal(&mut self, text: &str) -> PointerValue<'ctx> {
        if let Some(&ptr) = self.constants.strings.get(text) {
            return ptr;
        }
        let len = self.context.i64_type().const_int(text.len() as u64, false);
        let bytes = self.context.const_string(text.as_bytes(), true);
        let fields = self.immortal_header(vec![len.into(), bytes.into()]);
        let value = self.context.const_struct(&fields, false);
        let global = self.module.add_global(value.get_type(), None, "str");
        global.set_initializer(&value);
        global.set_constant(true);
        global.set_linkage(Linkage::Private);
        global.set_unnamed_addr(true);
        global.set_alignment(8);
        let ptr = self.past_header(global);
        self.constants.strings.insert(text.to_string(), ptr);
        ptr
    }

    /// `print`, `println`, `to_string`, `panic`, `swap` or `debug`.
    pub(super) fn intrinsic(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Result<Value<'ctx>, CodegenError> {
        if name == "swap" {
            return self.swap(args);
        }
        if name == "skip" {
            return self.assertion(call, name, args);
        }
        // `debug(x)`: its debug form on stderr, and `x` back.
        if name == "debug" {
            let ty = self.ty(&args[0]);
            let value = self.get(&args[0], &ty)?;
            if !self.release {
                self.debug_print(call, &args[0], &ty, value);
            }
            return Ok(Value::Val(value));
        }
        let arg = match args.first() {
            Some(arg) => {
                let ty = self.ty(arg);
                let value = self.get(arg, &ty)?;
                // Any value prints as its text.
                Some(self.printable(ty, value))
            }
            None => None,
        };
        match (name, arg) {
            ("print" | "println", arg) => {
                let line = name == "println";
                if line {
                    let begin = self.runtime("lugha_rt_print_begin", &[], None);
                    self.builder.build_call(begin, &[], "").expect(POSITIONED);
                }
                if let Some((ty, value)) = arg {
                    let print = self.runtime(
                        &format!("lugha_rt_print_{}", suffix(&ty)),
                        std::slice::from_ref(&ty),
                        None,
                    );
                    let printed = self.abi_value(&ty, value);
                    self.builder
                        .build_call(print, &[printed], "")
                        .expect(POSITIONED);
                    if ty == Type::String {
                        self.rc_drop_string(value);
                    }
                }
                if line {
                    let newline = self.runtime("lugha_rt_print_newline", &[], None);
                    self.builder.build_call(newline, &[], "").expect(POSITIONED);
                    // The text and its newline as one line.
                    let end = self.runtime("lugha_rt_print_end", &[], None);
                    self.builder.build_call(end, &[], "").expect(POSITIONED);
                }
                Ok(Value::Void)
            }
            ("to_string", Some((Type::String, value))) => Ok(Value::Val(value)),
            ("to_string", Some((ty, value))) => {
                let convert = self.runtime(
                    &format!("lugha_rt_to_string_{}", suffix(&ty)),
                    std::slice::from_ref(&ty),
                    Some(Type::String),
                );
                let value = self.abi_value(&ty, value);
                let call = self
                    .builder
                    .build_call(convert, &[value], "str")
                    .expect(POSITIONED);
                match call.try_as_basic_value() {
                    ValueKind::Basic(result) => Ok(Value::Val(result)),
                    ValueKind::Instruction(_) => unreachable!("to_string returns a string"),
                }
            }
            ("panic", Some((_, message))) => {
                // The text is owned: the statement holds it, so unwinding
                // lets go of it.
                self.rc_temporary(None, message, &Type::String);
                // Inside a `@caller_location` function, its caller's place.
                self.panic_located(message, call.span.start);
                Ok(Value::Never)
            }
            _ => unreachable!("checked: E0405 enforces intrinsic arity"),
        }
    }

    /// The name of the file holding offset `at`, as a C string emitted once
    /// per file (a program's modules share one offset space).
    pub(super) fn file_name(&mut self, at: usize) -> PointerValue<'ctx> {
        let name = self.source.file_at(at).0.name.clone();
        if let Some(file) = self.constants.files.get(&name) {
            return *file;
        }
        let file = self
            .builder
            .build_global_string_ptr(&name, "file")
            .expect(POSITIONED)
            .as_pointer_value();
        self.constants.files.insert(name, file);
        file
    }

    /// A panic with a fixed message, ending the current block (no dead block
    /// follows; used on the failing path of checked arithmetic).
    pub(super) fn emit_panic(&mut self, message: &str, at: usize) {
        let message = self.string_literal(message).into();
        self.call_panic(message, at);
    }

    pub(super) fn call_panic(&mut self, message: BasicValueEnum<'ctx>, at: usize) {
        let file = self.file_name(at);
        let (line, col) = self.source.line_col(at);
        let i64_type = self.context.i64_type();
        let panic = self.runtime(
            "lugha_rt_panic",
            &[Type::String, Type::String, Type::I64, Type::I64],
            None,
        );
        let args = [
            message.into(),
            file.into(),
            i64_type.const_int(line as u64, false).into(),
            i64_type.const_int(col as u64, false).into(),
        ];
        self.builder.build_call(panic, &args, "").expect(POSITIONED);
        self.builder.build_unreachable().expect(POSITIONED);
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn string_literals_are_length_prefixed_constants() {
        let ir = ir("fun main() { let s = \"hey\"; let t = \"hey\"; }");
        assert!(
            ir.contains(
                "private unnamed_addr constant { ptr, i64, i64, [4 x i8] } { ptr null, i64 -9223372036854775808, i64 3, [4 x i8] c\"hey\\00\" }"
            ),
            "{ir}"
        );
        assert_eq!(
            ir.matches("c\"hey\\00\"").count(),
            1,
            "identical literals share one global: {ir}"
        );
    }

    #[test]
    fn the_real_console_prints_text_then_a_newline() {
        // A `Console` prints a value's `Display` text through the runtime.
        let ir = ir("fun main(console: Console) { console.println(1); }");
        let text = ir.find("call void @lugha_rt_print_str").expect("print_str");
        let newline = ir
            .find("call void @lugha_rt_print_newline()")
            .expect("newline");
        assert!(text < newline, "{ir}");
    }

    #[test]
    fn panic_passes_its_location_and_main_initialises_the_runtime() {
        let ir = ir("fun main() {\n    panic(\"boom\");\n}");
        assert!(
            ir.contains(
                "@lugha_rt_panic(ptr getelementptr (i8, ptr @str, i64 16), ptr @file, i64 2, i64 5)"
            ),
            "{ir}"
        );
        // The program's start, which the C `main` runs on a pooled stack.
        let main = &ir[ir
            .find("define internal i32 @lugha_entry(i32 %0, ptr %1)")
            .unwrap()..];
        // The runtime keeps `argc`/`argv` for `args()`.
        let init = main
            .find("call void @lugha_rt_init(i32 %0, ptr %1)")
            .expect("init");
        assert!(
            init < main.find("call void @lugha_fn_main()").unwrap(),
            "{main}"
        );
    }
}
