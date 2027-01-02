//! Compiling a program from its MIR, as every build does. The MIR has
//! already decided everything but the instructions; this walks its bodies
//! with codegen's `Lowerer`, which holds the layouts, symbols, runtime
//! calls and module-wide passes. A program is compiled whole or not at all: the
//! first thing not covered yet stops it before any code is made.

use std::collections::HashMap;

use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::{BasicMetadataValueEnum, BasicValue, FunctionValue, ValueKind};

use super::lower::{Lowerer, POSITIONED, UnitMode};
use super::units::UnitPlan;
use super::value::llvm_type;
use super::{CodegenError, ModuleSource};
use super::{body, gaps, interfaces, symbols, types, unit_link, upcasts};
use crate::check::{Checked, Type};
use crate::mir::{Body, Program};

/// The first thing in `program` that compiling from the MIR doesn't
/// cover yet, as its error names it; `None` when it all compiles.
pub fn gap(checked: &Checked, program: &Program) -> Option<String> {
    let mut types = types::Types::new(checked);
    types.note_values(program);
    gaps::first(program, &types)
}

/// What every unit of a program reads and none changes, made once before
/// the units are lowered: each value's type, and each body's symbol, and
/// back from a symbol to its body.
pub(super) struct Shared {
    pub(super) types: types::Types,
    pub(super) names: HashMap<String, String>,
    pub(super) by_symbol: HashMap<String, String>,
}

/// [`Shared`] for `program`, or the first thing in it not compiled from
/// the MIR yet.
pub(super) fn shared(
    units: &[crate::check::Unit],
    checked: &Checked,
    program: &Program,
) -> Result<Shared, CodegenError> {
    let mut types = types::Types::new(checked);
    types.note_values(program);
    if let Some(gap) = gaps::first(program, &types) {
        return Err(CodegenError::NotFromMir(gap));
    }
    let names = symbols::symbols(checked, units, program);
    let by_symbol = (names.iter())
        .map(|(n, s)| (s.clone(), n.clone()))
        .collect();
    Ok(Shared {
        types,
        names,
        by_symbol,
    })
}

/// A `Lowerer` for `units` holding what every unit declares alike: the
/// program's enums, structs, constants (as `unit` has them) and C
/// functions.
fn declarations<'ctx>(
    context: &'ctx Context,
    (units, checked): (&[crate::check::Unit], &Checked),
    opts: (&[ModuleSource], super::Target, super::Instruments, bool),
    unit: Option<UnitMode>,
) -> Result<Lowerer<'ctx>, CodegenError> {
    let mut l = Lowerer::new(context, checked, opts);
    l.unit = unit;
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
    Ok(l)
}

/// What every unit declares alike, as bitcode, and the exports' C
/// signatures, which the main unit builds its C entries from: part of
/// every unit's key (`codegen::unit_key`).
pub(super) fn declarations_digest(
    (units, checked): (&[crate::check::Unit], &Checked),
    opts: (&[ModuleSource], super::Target, super::Instruments, bool),
) -> Result<(Vec<u8>, String), CodegenError> {
    let context = Context::create();
    let l = declarations(&context, (units, checked), opts, None)?;
    let exports = l.export_signatures(units);
    let bitcode = l.module.write_bitcode_to_memory().as_slice().to_vec();
    Ok((bitcode, exports))
}

/// `program`, lowered from `checked`, as one verified LLVM module: the
/// whole program, or with `part`, one unit of it (`codegen::units`),
/// whether its shared definitions need comdats, and what every unit reads.
pub(super) fn lower<'ctx>(
    context: &'ctx Context,
    (units, checked): (&[crate::check::Unit], &Checked),
    program: &Program,
    opts: (&[ModuleSource], super::Target, super::Instruments, bool),
    part: Option<(&UnitPlan, bool, &Shared)>,
) -> Result<Module<'ctx>, CodegenError> {
    let whole;
    let Shared { types, names, .. } = match part {
        Some((_, _, shared)) => shared,
        None => {
            whole = shared(units, checked, program)?;
            &whole
        }
    };
    let part = part.map(|(plan, comdats, _)| (plan, comdats));
    let mode = part.map(|(plan, comdats)| UnitMode {
        main: plan.main,
        comdats,
    });
    let mut l = declarations(context, (units, checked), opts, mode)?;
    // What only the whole program, or its main unit, holds: the C entries,
    // the constants' initialiser.
    let main = part.is_none_or(|(plan, _)| plan.main);
    let functions: HashMap<String, FunctionValue> = (program.iter())
        .map(|b| {
            let symbol = &names[&b.name];
            let function = declare(&l, types, (b, symbol, checked.library));
            if part.is_some() {
                unit_link::declared(function);
            }
            (b.name.clone(), function)
        })
        .collect();
    failure_reports(&mut l, &functions);
    interfaces::tables(&mut l, types, &functions, program);
    match part {
        None => {
            for body in program.iter() {
                body::define(&mut l, types, &functions, body);
            }
            upcasts::finish(&mut l, types, &functions, program);
        }
        Some((plan, _)) => {
            for body in program.iter().filter(|b| plan.home.contains(&b.name)) {
                body::define(&mut l, types, &functions, body);
                unit_link::home(functions[&body.name]);
            }
        }
    }
    // Last, once everything that may call one is made: the copied bodies
    // this unit uses, and the conversions between interfaces they need.
    let copies = |l: &mut Lowerer<'ctx>| {
        if let Some((plan, comdats)) = part {
            // Only bodies no unit owns: another unit's plain function stays
            // a declaration here, defined once where it lives.
            let copied = |b: &&Body| plan.copied.contains(&b.name);
            let copies: Vec<&Body> = program.iter().filter(copied).collect();
            while define_used(l, (types, &functions), &copies, comdats) {
                upcasts::finish(l, types, &functions, program);
            }
        }
    };
    if main {
        l.const_init = const_init(&mut l, &functions, &checked.consts);
    }
    // Functions C calls by name: each a C entry under its C name, given
    // fresh capabilities by the makers the MIR lowered.
    let tests_made = (crate::check::TEST_CAPABILITIES.iter())
        .flat_map(|(_, plain, real)| plain.iter().copied().chain([*real]));
    for make in (crate::check::ENTRY_CAPABILITIES.iter().map(|(_, m)| *m)).chain(tests_made) {
        if let Some(&function) = functions.get(make) {
            l.monos.insert(make.to_string(), plain_method(function));
        }
    }
    if !main {
        copies(&mut l);
        unit_link::strip_unused(&l.module, l.target)?;
        return l.finish_module();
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
    copies(&mut l);
    if part.is_some() {
        unit_link::strip_unused(&l.module, l.target)?;
    }
    l.finish_module()
}

/// Each of `copies` that this unit's code uses, defined here as one of
/// the copies the linker merges; and then each that those use, until no
/// new one is used; whether any was. Only a body another unit defines on
/// its own (a plain function) may stay a declaration with uses.
fn define_used<'ctx>(
    l: &mut Lowerer<'ctx>,
    (types, functions): (&types::Types, &HashMap<String, FunctionValue<'ctx>>),
    copies: &[&Body],
    comdats: bool,
) -> bool {
    let mut any = false;
    loop {
        let wanted: Vec<&Body> = (copies.iter().copied())
            .filter(|b| {
                let f = functions[&b.name];
                let used = f.as_global_value().as_pointer_value().get_first_use();
                f.count_basic_blocks() == 0 && used.is_some()
            })
            .collect();
        if wanted.is_empty() {
            return any;
        }
        any = true;
        for body in wanted {
            body::define(l, types, functions, body);
            unit_link::copied(&l.module, functions[&body.name], comdats);
        }
    }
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
            c_type: None,
            c_sig: None,
        };
        let method = super::methods::Method { signature };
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
        c_type: None,
        c_sig: None,
    };
    super::methods::Method { signature }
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
