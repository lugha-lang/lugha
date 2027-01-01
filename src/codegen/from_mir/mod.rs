//! Compiling a program from the experimental MIR instead of the syntax
//! tree (`--via=mir`). The MIR has already decided everything but the
//! instructions; this walks its bodies with codegen's own `Lowerer`, so
//! layouts, symbols, runtime calls and the module-wide passes are the
//! ones every build uses. A program is compiled whole or not at all: the
//! first thing not covered yet stops it before any code is made.

mod actors;
mod arguments;
mod body;
mod channels;
mod debug;
mod externs;
mod gaps;
mod heap;
mod interfaces;
mod numbers;
mod places;
mod symbols;
mod system;
mod tasks;
mod text;
mod types;
mod unwind;
mod upcasts;
mod values;
mod views;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::{BasicMetadataValueEnum, FunctionValue, ValueKind};

use super::lower::{Lowerer, POSITIONED};
use super::value::llvm_type;
use super::{CodegenError, ModuleSource};
use crate::check::{Checked, Type};
use crate::mir::{Body, Program};

/// The first thing in `program` that compiling from the MIR doesn't
/// cover yet, as its error names it; `None` when it all compiles.
pub fn gap(checked: &Checked, program: &Program) -> Option<String> {
    let mut types = types::Types::new(checked);
    types.note_values(program);
    gaps::first(program, &types)
}

/// `program`, lowered from `checked`, as one verified LLVM module.
pub(super) fn lower<'ctx>(
    context: &'ctx Context,
    (units, checked): (&[crate::check::Unit], &Checked),
    program: &Program,
    opts: (&[ModuleSource], super::Target, super::Instruments, bool),
) -> Result<Module<'ctx>, CodegenError> {
    let mut types = types::Types::new(checked);
    types.note_values(program);
    if let Some(gap) = gaps::first(program, &types) {
        return Err(CodegenError::NotFromMir(gap));
    }
    let mut l = Lowerer::new(context, checked, opts);
    l.declare_enums();
    l.declare_structs();
    l.declare_consts(&checked.consts);
    // C's functions, as the default build declares them.
    for unit in units {
        for item in &unit.program.items {
            if let crate::ast::Item::Extern(_) = item {
                l.declare_function(unit, item)?;
            }
        }
    }
    let names = symbols::symbols(&l, units, program);
    let functions: HashMap<String, FunctionValue> = (program.iter())
        .map(|b| {
            let symbol = &names[&b.name];
            (
                b.name.clone(),
                declare(&l, &types, (b, symbol, checked.library)),
            )
        })
        .collect();
    failure_reports(&mut l, &functions);
    interfaces::tables(&mut l, &types, &functions, program);
    for body in program.iter() {
        body::define(&mut l, &types, &functions, body);
    }
    upcasts::finish(&mut l, &types, &functions, program);
    l.const_init = const_init(&mut l, &functions, &checked.consts);
    // Functions C calls by name: each a C entry under its C name, given
    // fresh capabilities by the makers the MIR lowered.
    let tests_made = (crate::check::TEST_CAPABILITIES.iter())
        .flat_map(|(_, plain, real)| plain.iter().copied().chain([*real]));
    for make in (crate::check::ENTRY_CAPABILITIES.iter().map(|(_, m)| *m)).chain(tests_made) {
        if let Some(&function) = functions.get(make) {
            l.monos.insert(make.to_string(), plain_method(function));
        }
    }
    l.c_exports_calling(units, &functions);
    if let Some(tests) = &checked.tests {
        // A test executable's entry runs the test its runner names.
        let tests: Vec<_> = (tests.iter())
            .map(|name| {
                let body = (program.iter())
                    .find(|b| &b.name == name)
                    .expect("the MIR lowers every test it is given");
                let params: Vec<Type> = (body.locals[1..=body.params as usize].iter())
                    .map(|d| types.check(&d.ty).expect("the gap check found every type"))
                    .collect();
                let integration = checked.integration.contains(name);
                (name.clone(), integration, (functions[name], params))
            })
            .collect();
        l.c_test_main_calling(&tests);
    } else if !checked.library {
        // A shared library has no `main`: its exports are its entries.
        let main = program
            .iter()
            .find(|b| b.name == "main")
            .expect("the MIR lowers `main` first or not at all");
        let params: Vec<Type> = (main.locals[1..=main.params as usize].iter())
            .map(|d| types.check(&d.ty).expect("the gap check found every type"))
            .collect();
        c_main(&mut l, &functions, &params);
    }
    l.finish_module()
}

/// What codegen's task entries call when a task fails: the prelude's
/// `$report_failure`, compiled from the MIR, which lowering lists in a
/// program that spawns; and for a scope C opened, the prelude's
/// `$keep_c_failure`, which lowering lists when a function C calls takes
/// a scope, else a function that traps, never reached.
fn failure_reports<'ctx>(l: &mut Lowerer<'ctx>, functions: &HashMap<String, FunctionValue<'ctx>>) {
    let report = format!("{}.$report_failure", crate::modules::PRELUDE_PATH);
    let Some(&function) = functions.get(&report) else {
        return;
    };
    let key = format!("{}.$keep_c_failure", crate::modules::PRELUDE_PATH);
    let keep = functions
        .get(&key)
        .copied()
        .unwrap_or_else(|| trap_keeper(l));
    let plain = super::scope_failures::failure_types(&Type::Interface(
        "$prelude.Error".to_string(),
        Vec::new(),
    ))
    .0;
    for (key, function) in [(report, function), (key, keep)] {
        let signature = super::function::Signature {
            function,
            params: vec![plain.clone()],
            ret: None,
            is_extern: false,
            c_type: None,
            c_sig: None,
        };
        let method = super::methods::Method {
            signature,
            receiver: None,
        };
        l.monos.insert(key, method);
    }
}

/// A keeper of a failure in a scope C opened, for a program without
/// one: it traps.
fn trap_keeper<'ctx>(l: &mut Lowerer<'ctx>) -> FunctionValue<'ctx> {
    let ptr = l.context.ptr_type(Default::default());
    let keep = l.module.add_function(
        "lugha_mir_keep_c_failure",
        l.context.void_type().fn_type(&[ptr.into()], false),
        Some(Linkage::Internal),
    );
    let block = l.builder.get_insert_block();
    l.builder
        .position_at_end(l.context.append_basic_block(keep, "entry"));
    l.builder.build_unreachable().expect(POSITIONED);
    if let Some(block) = block {
        l.builder.position_at_end(block);
    }
    keep
}

/// `body`'s function, declared as `symbol`, taking its parameters
/// and returning `_0`, nothing for `()`.
fn declare<'ctx>(
    l: &Lowerer<'ctx>,
    types: &types::Types,
    (body, symbol, library): (&Body, &str, bool),
) -> FunctionValue<'ctx> {
    let ty = |i: usize| {
        let ty = types.check(&body.locals[i].ty);
        ty.expect("the gap check found every type")
    };
    // Structs and enums by pointer to the caller's storage, a `mut`
    // parameter by pointer to the caller's place, and any `self` by
    // pointer, as codegen's.
    let ptr = l.context.ptr_type(Default::default());
    let lent = |i: usize| body.mutable.contains(&crate::mir::Local(i as u32));
    let pointed = |i: usize| i == 1 && types.by_pointer(&body.name);
    let params: Vec<BasicMetadataTypeEnum> = (1..=body.params as usize)
        .map(|i| match lent(i) || pointed(i) {
            true => ptr.into(),
            false => l.param_type(&ty(i)),
        })
        .collect();
    let fn_type = match ty(0) {
        Type::Unit => l.context.void_type().fn_type(&params, false),
        ret => llvm_type(l.context, &ret).fn_type(&params, false),
    };
    // A library's door is its C entries: its own functions stay inside,
    // where no linker reads their names. The prelude's and std's are
    // called only from this module, so inside they can be inlined, and
    // those left unused dropped; a program's own keep their names, as in
    // the default build.
    let linkage = match library || crate::check::lazy_key(&body.name) {
        true => Linkage::Internal,
        false => Linkage::External,
    };
    l.module.add_function(symbol, fn_type, Some(linkage))
}

/// A capability's maker as codegen's table lists it, for the C entries
/// that call it: only its function is read.
fn plain_method(function: FunctionValue<'_>) -> super::methods::Method<'_> {
    let signature = super::function::Signature {
        function,
        params: Vec::new(),
        ret: None,
        is_extern: false,
        c_type: None,
        c_sig: None,
    };
    super::methods::Method {
        signature,
        receiver: None,
    }
}

/// `lugha_const_init()`, as codegen's: each constant's body run in the
/// checker's order, its value stored in its global and frozen, so every
/// task reads it without counting. `None` when there are no constants.
fn const_init<'ctx>(
    l: &mut Lowerer<'ctx>,
    functions: &HashMap<String, FunctionValue<'ctx>>,
    consts: &[(String, Type)],
) -> Option<FunctionValue<'ctx>> {
    if consts.is_empty() {
        return None;
    }
    let void = l.context.void_type().fn_type(&[], false);
    let function = l.module.add_function("lugha_const_init", void, None);
    l.function = Some(function);
    let entry = l.context.append_basic_block(function, "entry");
    l.builder.position_at_end(entry);
    for (key, ty) in consts {
        let body = functions[&format!("$const.{key}")];
        let site = l.builder.build_call(body, &[], "const").expect(POSITIONED);
        let ValueKind::Basic(value) = site.try_as_basic_value() else {
            unreachable!("a constant has a value")
        };
        let (global, _) = l.const_globals[key];
        (l.builder)
            .build_store(global.as_pointer_value(), value)
            .expect(POSITIONED);
        l.rt("lugha_rt_rc_freeze_start", &[], None, &[]);
        l.rc_mark(value, ty);
        l.rt("lugha_rt_rc_freeze_end", &[], None, &[]);
    }
    l.builder.build_return(None).expect(POSITIONED);
    Some(function)
}

/// The C entry point, as codegen's: the runtime starts, `main` runs with
/// what it takes, and its result is the exit code.
fn c_main<'ctx>(
    l: &mut Lowerer<'ctx>,
    functions: &HashMap<String, FunctionValue<'ctx>>,
    params: &[Type],
) {
    let user_main = functions["main"];
    let i32_type = l.context.i32_type();
    let ptr = l.context.ptr_type(Default::default());
    let main_type = i32_type.fn_type(&[i32_type.into(), ptr.into()], false);
    let main = l.c_entry(main_type);
    let entry = l.context.append_basic_block(main, "entry");
    l.builder.position_at_end(entry);
    let argc = main.get_nth_param(0).expect("main takes argc");
    let argv = main.get_nth_param(1).expect("main takes argv");
    l.rt(
        "lugha_rt_init",
        &[Type::I32, Type::String],
        None,
        &[argc, argv],
    );
    l.call_const_init();
    l.lock_down(params);
    // The program's arguments for `string[]`; the root scope's handle for
    // a `Scope`, passed as a struct is, through a slot; a capability, the
    // console included, is what the prelude's maker for it gives, as
    // codegen's start makes it.
    let args: Vec<BasicMetadataValueEnum> = (params.iter())
        .map(|p| match p {
            Type::Array(_) => l.call_runtime_value("lugha_rt_args", &[], &[]).into(),
            Type::Struct(..) => {
                let root = l.call_runtime_value("lugha_rt_scope_root", &[], &[]);
                let handle = llvm_type(l.context, p).into_struct_type();
                let handle = (l.builder)
                    .build_insert_value(handle.get_undef(), root, 0, "root")
                    .expect(POSITIONED);
                l.entry_passed(p, handle.into_struct_value().into())
            }
            Type::Interface(key, _) => {
                let make = crate::check::maker(key, crate::check::Entry::Main)
                    .expect("checked: `main` takes only capabilities it can be given");
                let site = (l.builder)
                    .build_call(functions[make], &[], "capability")
                    .expect(POSITIONED);
                let ValueKind::Basic(made) = site.try_as_basic_value() else {
                    unreachable!("a maker returns its capability")
                };
                l.entry_passed(p, made)
            }
            _ => llvm_type(l.context, p).const_zero().into(),
        })
        .collect();
    let call = l
        .builder
        .build_call(user_main, &args, "result")
        .expect(POSITIONED);
    // As codegen's: a panic in `main` stops the root scope's tasks first;
    // either way the main task's cycles are collected and the arguments,
    // which `main` borrowed, let go of, so the report counts only what the
    // program lost.
    l.unwind_entry((main, call), |l| l.main_unwound(params, &args));
    let failed = l.finish_entry(params, &args);
    let code = match call.try_as_basic_value() {
        ValueKind::Basic(value) => value.into_int_value(),
        ValueKind::Instruction(_) => i32_type.const_zero(),
    };
    let code = l.exit_code(code, failed);
    l.builder.build_return(Some(&code)).expect(POSITIONED);
}
