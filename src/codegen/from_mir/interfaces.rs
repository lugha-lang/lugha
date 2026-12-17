//! Interface values from the MIR, laid out as codegen's: a value is
//! `{ table, box }`, the box a counted object holding the concrete value,
//! the table `lugha_vt_<Type>.<Interface>`: the type's identity, its box
//! copy, then each method in the interface's order, taking the receiver
//! as a pointer to the box. A body that takes its receiver by value gets
//! a small function loading it from the box first.

use std::collections::HashMap;

use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValueEnum, FunctionValue, PointerValue, ValueKind,
};

use super::types::Types;
use crate::check::{InterfaceMethod, Type, symbol};
use crate::codegen::interfaces::SLOTS;
use crate::codegen::lower::{Lowerer, POSITIONED};
use crate::codegen::value::{is_aggregate, llvm_type};
use crate::mir::{Body, Local, Program};

/// The methods of interface type `interface`, in its order.
pub(super) fn methods(l: &Lowerer, interface: &Type) -> Vec<InterfaceMethod> {
    let Type::Interface(key, args) = interface else {
        unreachable!("a table is for an interface type")
    };
    l.interfaces[key].methods_at(args)
}

/// Every table of `program`, emitted as a constant global.
pub(super) fn tables<'ctx>(
    l: &mut Lowerer<'ctx>,
    types: &Types,
    functions: &HashMap<String, FunctionValue<'ctx>>,
    program: &Program,
) {
    let bodies: HashMap<&str, &Body> = program.iter().map(|b| (b.name.as_str(), b)).collect();
    for table in &program.tables {
        let (concrete, interface) = types.table(&table.name);
        let name = table_name(&concrete, &interface);
        let mut slots: Vec<BasicValueEnum> = vec![
            l.type_id(&concrete).into(),
            l.box_copy(&concrete)
                .as_global_value()
                .as_pointer_value()
                .into(),
        ];
        for method in methods(l, &interface) {
            let (_, body) = (table.methods.iter())
                .find(|(m, _)| *m == method.name)
                .expect("the MIR's table has every method of its interface");
            let code = receiving(
                l,
                functions[body],
                bodies[body.as_str()],
                (&concrete, &method),
            );
            slots.push(code.as_global_value().as_pointer_value().into());
        }
        let ptr = l.context.ptr_type(Default::default());
        let layout = l.context.struct_type(&vec![ptr.into(); slots.len()], false);
        let global = l.module.add_global(layout, None, &name);
        global.set_initializer(&layout.const_named_struct(&slots));
        global.set_constant(true);
        global.set_linkage(Linkage::Internal);
        // Its own root, for the interfaces it extends.
        (l.upcasts).add(&concrete, &interface, &interface, global.as_pointer_value());
    }
}

/// The table global of `concrete` as `interface`, as codegen names it.
pub(super) fn table_name(concrete: &Type, interface: &Type) -> String {
    format!(
        "lugha_vt_{}.{}",
        symbol(&concrete.to_string()),
        symbol(&interface.to_string())
    )
}

/// `function`, the slot for `method`, if it takes its receiver as a
/// pointer to the value (a struct, an enum, or `mut self`); else a small
/// function taking the box, loading the value, and calling it.
pub(super) fn receiving<'ctx>(
    l: &mut Lowerer<'ctx>,
    function: FunctionValue<'ctx>,
    body: &Body,
    (concrete, method): (&Type, &InterfaceMethod),
) -> FunctionValue<'ctx> {
    if is_aggregate(concrete) || body.mutable.contains(&Local(1)) {
        return function;
    }
    let ptr = l.context.ptr_type(Default::default());
    let mut types: Vec<BasicMetadataTypeEnum> = vec![ptr.into()];
    types.extend(method.params.iter().map(|p| l.param_type(p)));
    let fn_type = match &method.ret {
        Type::Unit => l.context.void_type().fn_type(&types, false),
        ret => llvm_type(l.context, ret).fn_type(&types, false),
    };
    let name = format!(
        "lugha_mir_receive_{}",
        function.get_name().to_string_lossy()
    );
    let slot = l
        .module
        .add_function(&name, fn_type, Some(Linkage::Internal));
    let (block, outer) = (l.builder.get_insert_block(), l.function);
    l.function = Some(slot);
    let entry = l.context.append_basic_block(slot, "entry");
    l.builder.position_at_end(entry);
    let boxed = slot.get_nth_param(0).expect("the box").into_pointer_value();
    let mut values: Vec<BasicMetadataValueEnum> = vec![l.load_element(boxed, concrete).into()];
    values.extend(
        slot.get_param_iter()
            .skip(1)
            .map(BasicMetadataValueEnum::from),
    );
    let site = (l.builder)
        .build_call(function, &values, "call")
        .expect(POSITIONED);
    match site.try_as_basic_value() {
        ValueKind::Basic(value) => l.builder.build_return(Some(&value)),
        ValueKind::Instruction(_) => l.builder.build_return(None),
    }
    .expect(POSITIONED);
    l.function = outer;
    if let Some(block) = block {
        l.builder.position_at_end(block);
    }
    slot
}

/// The table global of the MIR table named `name`.
pub(super) fn table_of<'ctx>(l: &Lowerer<'ctx>, types: &Types, name: &str) -> PointerValue<'ctx> {
    let (concrete, interface) = types.table(name);
    (l.module.get_global(&table_name(&concrete, &interface)))
        .expect("every table is emitted before the bodies")
        .as_pointer_value()
}

/// The table slot of `method` on interface type `interface`, and its
/// signature.
pub(super) fn slot_index(l: &Lowerer, interface: &Type, method: &str) -> (u32, InterfaceMethod) {
    let methods = methods(l, interface);
    let index = (methods.iter().position(|m| m.name == method))
        .expect("the MIR calls a method its interface has");
    let at = u32::try_from(index).expect("method count fits in u32") + SLOTS;
    (at, methods[index].clone())
}

/// The function type of slot `method`: the box, then its parameters
/// (`mut` ones as pointers), then its result.
pub(super) fn slot_type<'ctx>(
    l: &Lowerer<'ctx>,
    method: &InterfaceMethod,
    mutable: &[u32],
) -> inkwell::types::FunctionType<'ctx> {
    let ptr = l.context.ptr_type(Default::default());
    let mut types: Vec<BasicMetadataTypeEnum> = vec![ptr.into()];
    for (i, param) in (1u32..).zip(&method.params) {
        types.push(match mutable.contains(&i) {
            true => ptr.into(),
            false => l.param_type(param),
        });
    }
    match &method.ret {
        Type::Unit => l.context.void_type().fn_type(&types, false),
        ret => llvm_type(l.context, ret).fn_type(&types, false),
    }
}
