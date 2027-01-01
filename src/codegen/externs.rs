//! Values crossing to and from C: a
//! handle is already a C pointer; `Option` of a handle is that pointer,
//! `NULL` for `None`. C's text becomes a copied Lugha string
//! (`lugha_rt_str_from_c`), and `Option<string>` goes to C as its bytes or
//! `NULL`. Every other extern type keeps its plain lowering.

use inkwell::types::BasicTypeEnum;
use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, PointerValue, ValueKind};

use super::body::Emitter;
use super::lower::{Lowerer, POSITIONED};
use super::places::Mode;
use super::value::llvm_type;
use crate::ast::PassMode;
use crate::check::{CParam, Type};
use crate::mir::{Local, Operand, Place};
use crate::span::Span;

/// True for `Option<H>` of a handle `H`, or `Option<string>`: a
/// nullable C pointer.
pub(super) fn is_nullable_handle(ty: &Type) -> bool {
    matches!(ty, Type::Option(inner) if matches!(**inner, Type::Handle(_) | Type::String))
}

/// True for `Option<H>` of a handle `H`: held in memory as C's nullable
/// pointer, so extern structs lay it out as C does.
pub(super) fn is_option_handle(ty: &Type) -> bool {
    matches!(ty, Type::Option(inner) if matches!(**inner, Type::Handle(_)))
}

/// True for a value C hands Lugha that needs converting: a nullable
/// pointer, C's text as a `string`, or C's own integer.
pub(super) fn converts_from_c(ty: &Type) -> bool {
    is_nullable_handle(ty) || *ty == Type::String || matches!(ty, Type::CInt(_))
}

impl<'ctx> Lowerer<'ctx> {
    /// Argument `value` of extern parameter type `ty` as C takes it, if
    /// it needs converting: a string's bytes, a nullable pointer, or C's
    /// own integer, narrowed (panicking at `at`) where C's is narrower.
    pub(super) fn argument_to_c(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
        at: crate::span::Span,
    ) -> Option<BasicValueEnum<'ctx>> {
        match ty {
            Type::String => Some(self.c_string(value)),
            ty if is_nullable_handle(ty) => Some(self.nullable_to_c(value, ty)),
            Type::CInt(_) => Some(self.c_int_out(value, ty, at)),
            _ => None,
        }
    }

    /// The LLVM type C uses for an extern result of type `ty`.
    pub(super) fn c_result_type(&self, ty: &Type) -> BasicTypeEnum<'ctx> {
        if is_nullable_handle(ty) {
            self.context.ptr_type(Default::default()).into()
        } else {
            llvm_type(self.context, ty)
        }
    }

    /// `Option<H>` → the handle, or `NULL` for `None`.
    pub(super) fn nullable_to_c(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let slot = self.entry_alloca(ty, "c.option");
        self.builder.build_store(slot, value).expect(POSITIONED);
        let (some, payloads) = self.variant(ty, "Some");
        let tag = self.tag(ty, slot);
        let is_some = self
            .builder
            .build_int_compare(
                inkwell::IntPredicate::EQ,
                tag,
                self.context.i32_type().const_int(u64::from(some), false),
                "is.some",
            )
            .expect(POSITIONED);
        let ptr = self.context.ptr_type(Default::default());
        let address = self.payload_address(ty, slot, &payloads, 0);
        let handle = self
            .builder
            .build_load(ptr, address, "handle")
            .expect(POSITIONED);
        // A string goes to C as its bytes; a `None`'s slot is never read by C.
        let handle = match ty {
            Type::Option(inner) if **inner == Type::String => self.c_string(handle),
            _ => handle,
        };
        self.builder
            .build_select(is_some, handle, ptr.const_null().into(), "c.ptr")
            .expect(POSITIONED)
    }

    /// A value from C of type `ty` (see `converts_from_c`) as Lugha's.
    pub(super) fn value_from_c(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        match ty {
            Type::String => self.copy_c_text(value, false),
            Type::CInt(_) => self.c_int_in(value, ty),
            _ => self.nullable_from_c(value, ty),
        }
    }

    /// `lugha_rt_str_from_c(text, nullable)`: a copy of C's text, `NULL`
    /// kept as `NULL` when `nullable` (it panics otherwise).
    fn copy_c_text(&mut self, text: BasicValueEnum<'ctx>, nullable: bool) -> BasicValueEnum<'ctx> {
        let copy = self.runtime(
            "lugha_rt_str_from_c",
            &[Type::String, Type::I32],
            Some(Type::String),
        );
        let flag = self
            .context
            .i32_type()
            .const_int(u64::from(nullable), false);
        let call = self
            .builder
            .build_call(copy, &[text.into(), flag.into()], "c.text")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            inkwell::values::ValueKind::Basic(copy) => copy,
            inkwell::values::ValueKind::Instruction(_) => {
                unreachable!("lugha_rt_str_from_c returns a pointer")
            }
        }
    }

    /// A C pointer → `Option<H>` or `Option<string>`: `None` for `NULL`, else `Some`.
    pub(super) fn nullable_from_c(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let pointer = value.into_pointer_value();
        let is_null = self
            .builder
            .build_is_null(pointer, "is.null")
            .expect(POSITIONED);
        let payload = match ty {
            Type::Option(inner) if **inner == Type::String => self.copy_c_text(value, true),
            _ => value,
        };
        let none = self.construct_values(ty, "None", Vec::new());
        let some = self.construct_values(ty, "Some", vec![payload]);
        self.builder
            .build_select(is_null, none, some, "option")
            .expect(POSITIONED)
    }

    /// `Option<H>` → its handle, or `NULL` for `None`, without calls: the
    /// memory form of the value (see `stored_form`).
    pub(super) fn option_to_pointer(
        &self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let slot = self.entry_alloca(ty, "opt");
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
        let ptr = self.context.ptr_type(Default::default());
        let address = self.payload_address(ty, slot, &payloads, 0);
        let handle = self
            .builder
            .build_load(ptr, address, "handle")
            .expect(POSITIONED);
        self.builder
            .build_select(is_some, handle, ptr.const_null().into(), "opt.ptr")
            .expect(POSITIONED)
    }

    /// A nullable pointer held in memory → `Option<H>`: `None` for `NULL`.
    pub(super) fn pointer_to_option(
        &self,
        raw: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let slot = self.entry_alloca(ty, "opt");
        let named = self
            .context
            .get_struct_type(&ty.to_string())
            .expect("declared before lowering");
        let is_null = self
            .builder
            .build_is_null(raw.into_pointer_value(), "is.null")
            .expect(POSITIONED);
        let (some, payloads) = self.variant(ty, "Some");
        let (none, _) = self.variant(ty, "None");
        let i32_type = self.context.i32_type();
        let tag = self
            .builder
            .build_select(
                is_null,
                i32_type.const_int(u64::from(none), false),
                i32_type.const_int(u64::from(some), false),
                "opt.tag",
            )
            .expect(POSITIONED);
        let at = self
            .builder
            .build_struct_gep(named, slot, 0, "tag.at")
            .expect("enums have two fields");
        self.builder.build_store(at, tag).expect(POSITIONED);
        // A `None` carries the null pointer as its unread payload.
        let address = self.payload_address(ty, slot, &payloads, 0);
        self.builder.build_store(address, raw).expect(POSITIONED);
        self.builder
            .build_load(named, slot, "opt")
            .expect(POSITIONED)
    }
}

// Calls of C functions from the MIR, made as the default build makes
// them: each argument converted (a string's bytes, a nullable pointer,
// C's own integer narrowed), a pointer parameter given a slot of C's
// type, an array its first element's address, callbacks laid out by the
// extern's plan, structs passed by the target's C rules, and C's result
// converted back. After the call each `out` and `mut` slot is stored
// into its place. The C-stack pass moves the call onto the C stack, or a
// `blocking` one to a helper thread, as it does every C call.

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
