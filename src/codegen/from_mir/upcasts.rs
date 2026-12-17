//! An interface value as an interface its own extends, from the MIR: the
//! same box with the table of the same concrete type serving the other
//! interface, found at run time by codegen's `lugha_up_<J>.<I>`. Each
//! such table is derived from the MIR's table the value was built with,
//! taking each method's body from it by name, so every method behaves as
//! it did.

use std::collections::HashMap;

use inkwell::module::Linkage;
use inkwell::values::{BasicValueEnum, FunctionValue};

use super::interfaces::{methods, receiving};
use super::types::Types;
use crate::check::symbol;
use crate::codegen::lower::Lowerer;
use crate::mir::{Body, Program};

/// Every up-function's body, after every body is compiled, with the
/// derived tables they reach built from `program`'s tables.
pub(super) fn finish<'ctx>(
    l: &mut Lowerer<'ctx>,
    types: &Types,
    functions: &HashMap<String, FunctionValue<'ctx>>,
    program: &Program,
) {
    let bodies: HashMap<&str, &Body> = program.iter().map(|b| (b.name.as_str(), b)).collect();
    l.finish_upcasts_with(&mut |l, concrete, root, to| {
        let table = (program.tables.iter())
            .find(|t| types.table(&t.name) == (concrete.clone(), root.clone()))
            .expect("a derived table starts from one of the MIR's tables");
        let mut slots: Vec<BasicValueEnum> = vec![
            l.type_id(concrete).into(),
            l.box_copy(concrete)
                .as_global_value()
                .as_pointer_value()
                .into(),
        ];
        // The root interface extends `to`, so its table has each of
        // `to`'s methods.
        for method in methods(l, to) {
            let (_, body) = (table.methods.iter())
                .find(|(m, _)| *m == method.name)
                .expect("the root table has every method of what it extends");
            let code = receiving(
                l,
                functions[body],
                bodies[body.as_str()],
                (concrete, &method),
            );
            slots.push(code.as_global_value().as_pointer_value().into());
        }
        let name = format!(
            "lugha_vt_{}.{}.{}",
            symbol(&concrete.to_string()),
            symbol(&root.to_string()),
            symbol(&to.to_string())
        );
        let ptr = l.context.ptr_type(Default::default());
        let layout = l.context.struct_type(&vec![ptr.into(); slots.len()], false);
        let global = l.module.add_global(layout, None, &name);
        global.set_initializer(&layout.const_named_struct(&slots));
        global.set_constant(true);
        global.set_linkage(Linkage::Internal);
        (l.upcasts).add(concrete, root, to, global.as_pointer_value());
    });
}
