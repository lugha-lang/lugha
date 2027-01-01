//! The runtime's value operations from the MIR, through codegen's own
//! helpers: the hash key and a string's chunks, slicing, a string's bytes
//! and a string from them, parsing, format specifiers, a byte as a
//! `char` and a number as a float, and an interface value as one its own
//! extends. `parse_i64` and `string_from_utf8` call the prelude's Lugha
//! helpers, as codegen's do.

use inkwell::values::{BasicValueEnum, ValueKind};

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
use crate::mir::{Operand, Rvalue};

impl<'ctx> Emitter<'_, 'ctx> {
    /// `rvalue`'s value, of type `dest`, when it is one of the operations
    /// here; `None` for any other.
    pub(super) fn runtime_value(
        &mut self,
        rvalue: &Rvalue,
        dest: &Type,
    ) -> Option<BasicValueEnum<'ctx>> {
        Some(match rvalue {
            Rvalue::HashKey(i) => self.l.hash_key(u32::from(*i)),
            Rvalue::HashChunk(s, from) => {
                let s = self.operand(s).into_pointer_value();
                let from = self.operand(from).into_int_value();
                self.l.hash_chunk(s, from)
            }
            Rvalue::Slice(s, from, to, at) => {
                let (s, from, to) = (self.operand(s), self.operand(from), self.operand(to));
                self.l.slice_values(s, from, to, *at)
            }
            Rvalue::Bytes(s) => self.runtime_call("lugha_rt_str_to_bytes", s),
            // Bytes the prelude built from strings, so already UTF-8.
            Rvalue::FromBytes(bytes) => self.runtime_call("lugha_rt_str_from_bytes", bytes),
            Rvalue::ParseFloat(s) => {
                let s = self.operand(s);
                self.l.parse_f64(s)
            }
            Rvalue::ParseInt(s) => self.helper("parse_i64", s),
            Rvalue::FromUtf8(bytes) => self.helper("string_from_utf8", bytes),
            Rvalue::Format(value, _, spec) => {
                let ty = self.operand_type(value);
                let value = self.operand(value);
                self.l.formatted(value, &ty, spec)
            }
            Rvalue::Address(handle) => {
                let ty = self.operand_type(handle);
                let value = self.operand(handle);
                self.l.index_or_address(value, &ty, "address").into()
            }
            Rvalue::CharOf(byte) | Rvalue::ToFloat(byte, _) => {
                let from = self.operand_type(byte);
                let value = self.operand(byte);
                self.l.convert(value, &from, dest)
            }
            // The same box, with the table its type has as `dest`.
            Rvalue::Upcast(value, _) => {
                let from = self.operand_type(value);
                let pair = self.operand(value).into_struct_value();
                self.l.upcast(pair, &from, dest).into()
            }
            _ => return None,
        })
    }

    /// The runtime's function `name` on one string-like value.
    fn runtime_call(&mut self, name: &str, value: &Operand) -> BasicValueEnum<'ctx> {
        let value = self.operand(value);
        // Strings and arrays are both one counted pointer.
        self.l.call_runtime_value(name, &[Type::String], &[value])
    }

    /// A call of the prelude's helper for `intrinsic`, which lowering
    /// lists among the program's bodies.
    fn helper(&mut self, intrinsic: &str, value: &Operand) -> BasicValueEnum<'ctx> {
        let helper = crate::check::prelude_helper(intrinsic).expect("a prelude intrinsic");
        let name = format!("{}.{helper}", crate::modules::PRELUDE_PATH);
        let function = self.functions[&name];
        let value = self.operand(value);
        let site = (self.l.builder)
            .build_call(function, &[value.into()], helper)
            .expect(POSITIONED);
        match site.try_as_basic_value() {
            ValueKind::Basic(value) => value,
            ValueKind::Instruction(_) => unreachable!("`{helper}` returns a value"),
        }
    }
}
