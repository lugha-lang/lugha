//! The operating system's services in codegen: the `$os.<op>`
//! built-ins that std modules call, each a runtime function that returns
//! a flag and writes its results through out-pointers.

use inkwell::values::BasicValueEnum;

use super::CodegenError;
use super::lower::Lowerer;
use crate::ast::Expr;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// `$os.op(args)`, `call` being the whole call.
    pub(super) fn os_call(
        &mut self,
        call: &Expr,
        op: &str,
        args: &[Expr],
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        if matches!(op, "held_put" | "held_get") {
            return self.held_call(op, args);
        }
        // The arguments first, by the built-in's parameter types.
        let (params, _) = crate::check::os_signature(op).expect("checked: a known built-in");
        let mut values = Vec::with_capacity(params.len());
        for (arg, ty) in args.iter().zip(&params) {
            values.push(self.get(arg, ty)?);
        }
        let result = self.ty(call);
        Ok(self.os_values(op, values, &result))
    }

    /// `$os.op` on `values`, already worked out, its value of type `result`.
    pub(super) fn os_values(
        &mut self,
        op: &str,
        values: Vec<BasicValueEnum<'ctx>>,
        result: &Type,
    ) -> BasicValueEnum<'ctx> {
        let bytes = Type::Array(Box::new(Type::U8));
        match op {
            // `std.net`.
            _ if op.starts_with("net_")
                || op.starts_with("udp_")
                || op.starts_with("tls_")
                || op.starts_with("crypto_")
                || op.starts_with("file_")
                || op.starts_with("dir_")
                || op.starts_with("cell_")
                || op.starts_with("shield_")
                || op == "scope_remaining"
                || op == "c_scope_keep"
                || matches!(op, "wall_ms" | "local_offset") =>
            {
                self.net_values(op, values, result)
            }
            "seed" => self.os_seed(),
            "scope_root" => self.call_runtime_value("lugha_rt_scope_root", &[], &[]),
            "now_ms" => self.os_now_ms(),
            // `Some(bytes)` of the variable, or `None`.
            "env" => {
                let name = values[0];
                let out = self.out_slot(&bytes);
                let found = self.call_flag(
                    "lugha_rt_env",
                    &[Type::String, Type::String],
                    &[name, out.into()],
                );
                let value = self.load_slot(out, &bytes);
                let some = self.construct_values(result, "Some", vec![value]);
                let none = self.construct_values(result, "None", Vec::new());
                self.choose(found, some, none)
            }
            // `std.process`: `Ok((code, stdout, stderr))` or `Err(reason)`.
            "start" => {
                let [cmd, list, input, mode] = values[..] else {
                    unreachable!("checked: `$os.start` takes four arguments")
                };
                let code = self.out_slot(&Type::I64);
                let (out, err) = (self.out_slot(&bytes), self.out_slot(&bytes));
                let error = self.out_slot(&Type::String);
                let params = [
                    Type::String,
                    Type::String,
                    Type::String,
                    Type::I32,
                    Type::String,
                    Type::String,
                    Type::String,
                    Type::String,
                ];
                let values = [
                    cmd,
                    list,
                    input,
                    mode,
                    code.into(),
                    out.into(),
                    err.into(),
                    error.into(),
                ];
                let ok = self.call_flag("lugha_rt_spawn", &params, &values);
                let crate::check::Type::Enum(_, parts) = result else {
                    unreachable!("checked: `$os.spawn` gives a `Result`")
                };
                let tuple = parts[0].clone();
                let code64 = self.load_slot(code, &Type::I64).into_int_value();
                let code32 = self
                    .builder
                    .build_int_truncate(code64, self.context.i32_type(), "code")
                    .expect(super::lower::POSITIONED);
                let stdout = self.load_slot(out, &bytes);
                let stderr = self.load_slot(err, &bytes);
                let llvm = super::value::llvm_type(self.context, &tuple).into_struct_type();
                let mut value = llvm.get_undef();
                for (i, part) in [code32.into(), stdout, stderr].into_iter().enumerate() {
                    let index = u32::try_from(i).expect("three elements");
                    value = self
                        .builder
                        .build_insert_value(value, part, index, "outcome")
                        .expect(super::lower::POSITIONED)
                        .into_struct_value();
                }
                let slot = self.entry_alloca(&tuple, "outcome");
                self.builder
                    .build_store(slot, value)
                    .expect(super::lower::POSITIONED);
                self.result(result, ok, (slot, &tuple), error)
            }
            _ => unreachable!("checked: `$os.{op}` is a known built-in"),
        }
    }
}
