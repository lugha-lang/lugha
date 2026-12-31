//! Calls of C functions from the MIR, made as the default build makes
//! them: each argument converted (a string's bytes, a nullable pointer,
//! C's own integer narrowed), a pointer parameter given a slot of C's
//! type, an array its first element's address, callbacks laid out by the
//! extern's plan, structs passed by the target's C rules, and C's result
//! converted back. After the call each `out` and `mut` slot is stored
//! into its place. The C-stack pass moves the call onto the C stack, or a
//! `blocking` one to a helper thread, as it does every C call.

use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, PointerValue, ValueKind};

use super::body::Emitter;
use super::places::Mode;
use crate::ast::PassMode;
use crate::check::{CParam, Type};
use crate::codegen::externs::converts_from_c;
use crate::mir::{Local, Operand, Place};
use crate::span::Span;

impl<'ctx> Emitter<'_, 'ctx> {
    /// A call of the C function `key` with `args` into `dest`; `at` is
    /// each argument's source offset, where a narrowing panics.
    pub(super) fn call_extern(&mut self, key: &str, at: &[usize], args: &[Operand], dest: Local) {
        let signature = self.l.functions[key].clone();
        let plan = self.l.c_params.get(key).cloned();
        let kinds = crate::mir::written_kinds(plan.as_ref(), args.len());
        let mut raw: Vec<BasicValueEnum> = Vec::with_capacity(args.len());
        // Each `out` and `mut` slot, written back into its place after.
        let mut outs: Vec<(&Place, PointerValue, &Type)> = Vec::new();
        for (((arg, ty), &at), kind) in args.iter().zip(&signature.params).zip(at).zip(&kinds) {
            let at = Span::new(at, at);
            raw.push(match (kind, arg) {
                (CParam::Pointer(mode), _) => {
                    let slot = self.l.pointer_slot(ty, *mode);
                    let first = match (mode, arg) {
                        (PassMode::Out, _) => None,
                        (PassMode::Mut, Operand::Place(place)) => Some(self.load(place)),
                        _ => Some(self.operand(arg)),
                    };
                    self.l.fill_c_slot(slot, first, ty, at);
                    if let (PassMode::Out | PassMode::Mut, Operand::Place(place)) = (mode, arg) {
                        outs.push((place, slot, ty));
                    }
                    slot.into()
                }
                // A `mut` array is made unique first, so no copy of it sees
                // what C writes.
                (CParam::Elements { mutable: true }, Operand::Place(place)) => {
                    let (slot, ty, _) = self.address_for(place, Mode::Write);
                    let array = self.l.own(slot, &ty, at.start);
                    self.l.first_element(array, &ty).into()
                }
                (CParam::Elements { .. }, _) => {
                    let array = self.operand(arg).into_pointer_value();
                    self.l.first_element(array, ty).into()
                }
                _ => {
                    let value = self.operand(arg);
                    self.l.argument_to_c(value, ty, at).unwrap_or(value)
                }
            });
        }
        let raw = match &plan {
            Some(plan) => self.l.planned_arguments(raw, plan),
            None => raw,
        };
        let values: Vec<BasicMetadataValueEnum> = raw.iter().map(|v| (*v).into()).collect();
        // Structs by value go as C passes them.
        let result = match signature.c_sig.clone() {
            Some(sig) => {
                let code = signature.function.as_global_value().as_pointer_value();
                self.l.c_sig_call(&sig, code, raw)
            }
            None => match self
                .l
                .call_signature(&signature, &values)
                .try_as_basic_value()
            {
                ValueKind::Basic(result) => Some(result),
                ValueKind::Instruction(_) => None,
            },
        };
        // What C wrote, stored into the places, left to right.
        for (place, slot, ty) in outs {
            let value = self.l.c_slot_result(slot, ty);
            self.store(place, value);
        }
        if let Some(result) = result {
            let result = match &signature.ret {
                Some(ret) if converts_from_c(ret) => self.l.value_from_c(result, ret),
                _ => result,
            };
            self.store(&Place::local(dest), result);
        }
    }
}
