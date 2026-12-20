//! Calls of C functions from the MIR: each argument converted as the
//! default build converts it (a string's bytes, a nullable pointer, C's
//! own integer narrowed), the call made through the extern's own
//! declaration, and C's result converted back. The C-stack pass moves the
//! call onto the C stack afterwards, as it does every C call.

use inkwell::values::{BasicMetadataValueEnum, ValueKind};

use super::body::Emitter;
use crate::codegen::externs::converts_from_c;
use crate::mir::{Local, Operand, Place};
use crate::span::Span;

impl<'ctx> Emitter<'_, 'ctx> {
    /// A call of the C function `key` with `args` into `dest`; `at` is
    /// each argument's source offset, where a narrowing panics.
    pub(super) fn call_extern(&mut self, key: &str, at: &[usize], args: &[Operand], dest: Local) {
        let signature = self.l.functions[key].clone();
        let mut values: Vec<BasicMetadataValueEnum> = Vec::with_capacity(args.len());
        for ((arg, ty), &at) in args.iter().zip(&signature.params).zip(at) {
            let value = self.operand(arg);
            let value = self
                .l
                .argument_to_c(value, ty, Span::new(at, at))
                .unwrap_or(value);
            values.push(value.into());
        }
        let site = self.l.call_signature(&signature, &values);
        if let ValueKind::Basic(result) = site.try_as_basic_value() {
            let result = match &signature.ret {
                Some(ret) if converts_from_c(ret) => self.l.value_from_c(result, ret),
                _ => result,
            };
            self.store(&Place::local(dest), result);
        }
    }
}
