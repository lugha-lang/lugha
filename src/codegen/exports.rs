//! Functions C calls by name, `extern fun name(…)
//! { … }`. Each gets a C entry under its C name, with C's calling rules (as
//! a callback's, `codegen::callbacks`), and a body the entry runs through
//! `lugha_rt_export_run`: as a task while C's thread waits, so the body may
//! wait. The body converts C's arguments, calls the Lugha function through
//! its function value (the one calling convention every internal path
//! uses), lets go of what it copied from C, and gives C its result, a
//! string as a `malloc`ed copy, bytes as `LughaBytes` (`export_bytes`). A panic isn't caught here: it ends the
//! task, and with it the process. Lugha calls the function as any other.

use inkwell::attributes::AttributeLoc;
use inkwell::module::Linkage;
use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, FunctionValue, ValueKind};

use super::export_bytes::{bytes_params, bytes_struct};
use super::externs::converts_from_c;
use super::lower::{Lowerer, POSITIONED};
use super::value::{Value, is_aggregate};
use crate::ast::Item;
use crate::check::{Type, Unit, export_bytes, export_capability, qualify};

impl<'ctx> Lowerer<'ctx> {
    /// A C entry for every exported function in `units`, each calling the
    /// Lugha function `targets` holds under its key.
    pub(super) fn c_exports_calling(
        &mut self,
        units: &[Unit],
        targets: &std::collections::HashMap<String, FunctionValue<'ctx>>,
    ) {
        for unit in units {
            if super::declare::is_lazy(unit) {
                continue;
            }
            for item in &unit.program.items {
                let Item::Fun(f) = item else { continue };
                let Some(export) = &f.export else { continue };
                let key = qualify(unit.path, &f.name.name);
                let symbol = export.symbol.as_ref().unwrap_or(&f.name).name.clone();
                let target = targets[&key];
                // C's side as written: C's own integers at their widths.
                let params: Vec<Type> = f
                    .params
                    .iter()
                    .map(|p| self.annotation_type(&p.ty))
                    .collect();
                let ret = f
                    .ret
                    .as_ref()
                    .map_or(Type::Unit, |t| self.annotation_type(t));
                self.export_entry(&symbol, target, &params, &ret);
            }
        }
    }

    /// Each exported function of `units` as its C entry is built from:
    /// its key, C name and C-side parameter and result types, one per line.
    pub(super) fn export_signatures(&self, units: &[Unit]) -> String {
        let mut out = String::new();
        for unit in units.iter().filter(|u| !super::declare::is_lazy(u)) {
            for item in &unit.program.items {
                let Item::Fun(f) = item else { continue };
                let Some(export) = &f.export else { continue };
                let symbol = &export.symbol.as_ref().unwrap_or(&f.name).name;
                let params: Vec<Type> = (f.params.iter())
                    .map(|p| self.annotation_type(&p.ty))
                    .collect();
                let ret = (f.ret.as_ref()).map_or(Type::Unit, |t| self.annotation_type(t));
                let key = qualify(unit.path, &f.name.name);
                out.push_str(&format!("{key} {symbol} {params:?} {ret:?}\n"));
            }
        }
        out
    }

    /// The C function `symbol`, calling Lugha's `target`. C passes the
    /// parameters that aren't capabilities; the body makes those.
    fn export_entry(
        &mut self,
        symbol: &str,
        target: FunctionValue<'ctx>,
        params: &[Type],
        ret: &Type,
    ) {
        // A held value crosses as its handle's word, bytes as C's pointer
        // and count in and `LughaBytes` out.
        let size = self.c_size_bytes();
        let c_params: Vec<Type> = params
            .iter()
            .filter(|ty| export_capability(ty).is_none())
            .flat_map(|ty| {
                if export_bytes(ty) {
                    bytes_params(size).to_vec()
                } else {
                    vec![Self::c_side(ty)]
                }
            })
            .collect();
        let c_ret = if export_bytes(ret) {
            bytes_struct()
        } else {
            Self::c_side(ret)
        };
        let fn_type = self.c_function_type(&c_params, &c_ret, None);
        let entry = self
            .module
            .add_function(symbol, fn_type, Some(Linkage::External));
        let sig = self.entry_sig(&c_params, &c_ret, None);
        match &sig {
            Some(sig) => self.c_sig_attributes(sig, |at, a| entry.add_attribute(at, a)),
            None => self.c_abi_entry(entry, &c_params, &c_ret, None),
        }
        let (saved_block, saved_function) = (self.builder.get_insert_block(), self.function);
        // The entry hands its arguments to the body through the runtime's
        // door, rewritten by the C-stack pass into a thunk and a frame.
        let body = self.module.add_function(
            &format!("lugha_export.{symbol}"),
            entry.get_type(),
            Some(Linkage::Internal),
        );
        // Both keep C's rules through the passes after lowering.
        let c_entry = self
            .context
            .create_string_attribute(super::c_stack::C_ENTRY, "");
        entry.add_attribute(AttributeLoc::Function, c_entry);
        body.add_attribute(AttributeLoc::Function, c_entry);
        self.builder
            .position_at_end(self.context.append_basic_block(entry, "entry"));
        let args: Vec<BasicMetadataValueEnum> = entry.get_param_iter().map(Into::into).collect();
        let call = self
            .builder
            .build_call(body, &args, "body")
            .expect(POSITIONED);
        let mark = self
            .context
            .create_string_attribute(super::c_stack::CB_RUN, super::c_stack::EXPORT);
        call.add_attribute(AttributeLoc::Function, mark);
        match call.try_as_basic_value() {
            ValueKind::Basic(v) => self.builder.build_return(Some(&v)),
            ValueKind::Instruction(_) => self.builder.build_return(None),
        }
        .expect(POSITIONED);
        self.function = Some(body);
        self.builder
            .position_at_end(self.context.append_basic_block(body, "entry"));
        // A shared library's constants, made once, by its first call.
        if let Some(init) = self.const_init {
            let ptr: BasicValueEnum = init.as_global_value().as_pointer_value().into();
            self.rt("lugha_rt_export_init", &[Type::String], None, &[ptr]);
        }
        let (incoming, sret): (Vec<BasicValueEnum>, _) = match &sig {
            Some(sig) => self.c_sig_params(sig, body),
            None => (body.get_param_iter().collect(), None),
        };
        let mut values: Vec<BasicMetadataValueEnum> = Vec::with_capacity(params.len());
        let mut copied = Vec::new();
        let mut incoming = incoming.into_iter();
        for ty in params {
            if let Some(make) = export_capability(ty) {
                // Made fresh for this call, and let go of after it, as
                // what was copied from C is.
                let value = self.capability(make);
                copied.push((value, ty.clone()));
                values.push(self.entry_passed(ty, value));
                continue;
            }
            let value = incoming.next().expect("one C argument per C parameter");
            let value = if export_bytes(ty) {
                let count = incoming.next().expect("bytes are a pointer and a count");
                let lugha = self.bytes_from_c(ty, (value, count));
                copied.push((lugha, ty.clone()));
                lugha
            } else if let Type::CInt(_) = ty {
                self.c_int_in(value, ty)
            } else if crate::check::crosses_as_held(ty) {
                // A word, holding nothing counted.
                self.held_from_c(value, ty)
            } else if crate::check::c_scope(ty) {
                // The scope's record, which the runtime keeps for this call
                // until it ends, however it ends; a closed or made-up word
                // panics there.
                let rec = self
                    .rt(
                        "lugha_rt_c_scope_get",
                        &[Type::U64],
                        Some(Type::String),
                        &[value],
                    )
                    .expect("lugha_rt_c_scope_get returns the record");
                let shell = super::value::llvm_type(self.context, ty).into_struct_type();
                self.builder
                    .build_insert_value(shell.get_undef(), rec, 0, "scope")
                    .expect("a scope has 1 field")
                    .into_struct_value()
                    .into()
            } else if converts_from_c(ty) {
                let lugha = self.value_from_c(value, ty);
                copied.push((lugha, ty.clone()));
                lugha
            } else {
                value
            };
            let value = if is_aggregate(ty) {
                // Function values take aggregates as a pointer to the caller's copy.
                let slot = self.entry_alloca(ty, "arg");
                self.builder.build_store(slot, value).expect(POSITIONED);
                slot.into()
            } else {
                value
            };
            values.push(value.into());
        }
        let wrapper = self.wrapper(target);
        let ptr = self.context.ptr_type(Default::default());
        let pair = self.context.struct_type(&[ptr.into(), ptr.into()], false);
        let code = wrapper.as_global_value().as_pointer_value();
        let pair = pair.const_named_struct(&[code.into(), ptr.const_null().into()]);
        // Lugha's function takes what it sees of C's own integers.
        let seen: Vec<Type> = params.iter().map(super::c_ints::lugha_view).collect();
        let seen_ret = super::c_ints::lugha_view(ret);
        let result = self.call_pair(pair, (&seen, &seen_ret), values);
        // What was copied from C is this call's, as any fresh argument.
        for (value, ty) in copied {
            self.rc_release(value, &ty);
        }
        let result = match result {
            Value::Val(v) if *ret == Type::String => {
                let copy = self.rt(
                    "lugha_rt_export_string",
                    &[Type::String],
                    Some(Type::String),
                    &[v],
                );
                self.rc_release(v, ret);
                copy
            }
            Value::Val(v) if export_bytes(ret) => {
                let copy = self.bytes_to_c(v, ret);
                self.rc_release(v, ret);
                Some(copy)
            }
            Value::Val(v) if crate::check::crosses_as_held(ret) => Some(self.held_to_c(v, ret)),
            Value::Val(v) => Some(v),
            Value::Void => None,
        };
        self.c_entry_return(sig.as_ref(), sret, &c_ret, result);
        self.function = saved_function;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
    }
}
