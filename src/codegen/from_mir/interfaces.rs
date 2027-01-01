//! Interface values from the MIR, laid out as codegen's: a value is
//! `{ table, box }`, the box a counted object holding the concrete value,
//! the table `lugha_vt_<Type>.<Interface>`: the type's identity, its box
//! copy, then each method in the interface's order, taking the receiver
//! as a pointer to the box. A body that takes its receiver by value gets
//! a small function loading it from the box first.

use std::collections::HashMap;

use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::{BasicValueEnum, FunctionValue, PointerValue};

use super::types::Types;
use crate::check::{InterfaceMethod, Type, symbol};
use crate::codegen::interfaces::SLOTS;
use crate::codegen::lower::Lowerer;
use crate::codegen::value::llvm_type;
use crate::mir::Program;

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
            // Each takes its receiver as a pointer, as the caller passes it.
            let code = functions[body];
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
