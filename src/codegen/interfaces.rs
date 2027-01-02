//! Interface values in codegen: a value is
//! `{ table, box }`. The box is a `lugha_rt_alloc` allocation holding the
//! concrete value; the table, `lugha_vt_<Type>.<Interface>`, holds the
//! type's identity, a box copy function, then the methods in the
//! interface's order. Every method takes its receiver as a pointer, so a
//! slot is the method itself, called with the box.

use std::collections::HashMap;

use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType, StructType};
use inkwell::values::{BasicValueEnum, FunctionValue, PointerValue, StructValue};

use super::copy::mangle;
use super::instances::instance_name;
use super::lower::{Lowerer, POSITIONED};
use super::methods::key as method_key;
use super::types::Types;
use super::value::llvm_type;
use crate::check::{InterfaceMethod, Type, symbol};
use crate::mir::Program;

/// Table slots before the methods: the type's identity, then its box copy.
pub(super) const SLOTS: u32 = 2;

/// A named type in a symbol, its length first (`5Shape`), so it can't be
/// confused with a primitive or a suffix.
pub(super) fn length_prefixed(ty: &Type) -> String {
    format!("{}{ty}", ty.to_string().len())
}

impl<'ctx> Lowerer<'ctx> {
    /// `{ table, box }`.
    pub(super) fn pair(
        &self,
        table: PointerValue<'ctx>,
        boxed: PointerValue<'ctx>,
    ) -> StructValue<'ctx> {
        let ty =
            llvm_type(self.context, &Type::Interface(String::new(), Vec::new())).into_struct_type();
        let pair = self
            .builder
            .build_insert_value(ty.get_undef(), table, 0, "table")
            .expect("a pair has 2 fields");
        self.builder
            .build_insert_value(pair, boxed, 1, "box")
            .expect("a pair has 2 fields")
            .into_struct_value()
    }

    /// A new counted object holding `value` of type `ty`.
    pub(super) fn new_box(&mut self, ty: &Type, value: BasicValueEnum<'ctx>) -> PointerValue<'ctx> {
        let size = self
            .context
            .i64_type()
            .const_int(self.element_size(ty), false);
        let drop = self.rc_box_drop(ty);
        let heap = self.new_object(size, drop, "box");
        self.store_element(heap, ty, value);
        heap
    }

    /// The LLVM type of a table of interface `key`: one pointer per slot.
    pub(super) fn table_type(&self, key: &str) -> StructType<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        let count = SLOTS as usize + self.interfaces[key].methods.len();
        self.context.struct_type(&vec![ptr.into(); count], false)
    }

    /// `lugha_vt_<Type>.<Interface>`, emitted once per pair; a generic
    /// interface prints with its arguments (`lugha_vt_Count.Source<i64>`).
    pub(super) fn table(&mut self, ty: &Type, interface: &Type) -> PointerValue<'ctx> {
        let Type::Interface(key, args) = interface else {
            unreachable!("checked: tables are for interface types")
        };
        let name = format!(
            "lugha_vt_{}.{}",
            symbol(&ty.to_string()),
            symbol(&interface.to_string())
        );
        if let Some(global) = self.module.get_global(&name) {
            return global.as_pointer_value();
        }
        let mut slots: Vec<BasicValueEnum> = vec![
            self.type_id(ty).into(),
            self.box_copy(ty)
                .as_global_value()
                .as_pointer_value()
                .into(),
        ];
        for m in self.interfaces[key].methods_at(args) {
            // An ancestor's item: the ancestor's block or default.
            // A function value's `call`: through the pair its box holds.
            let method = match ty {
                Type::Fun(..) if m.name == "call" => self.fun_call_slot(ty),
                // An actor's handle: a message running its state's method.
                Type::Actor(k, targs) => {
                    let state = Type::Struct(k.clone(), targs.clone());
                    let run = self.method_of(&state, &m.owner, &m.owner_args, &m.name);
                    self.send_slot(ty, &m.name, run, (&m.params, &m.ret))
                }
                _ => self.method_of(ty, &m.owner, &m.owner_args, &m.name),
            };
            slots.push(method.as_global_value().as_pointer_value().into());
        }
        let table_type = self.table_type(key);
        let global = self.module.add_global(table_type, None, &name);
        global.set_initializer(&table_type.const_named_struct(&slots));
        global.set_constant(true);
        global.set_linkage(Linkage::Internal);
        self.upcasts
            .add(ty, interface, interface, global.as_pointer_value());
        global.as_pointer_value()
    }

    /// The type's own method when it has one, else the instance of
    /// interface `key`'s default for `ty` and the interface's `args`.
    pub(super) fn method_of(
        &self,
        ty: &Type,
        key: &str,
        args: &[Type],
        name: &str,
    ) -> FunctionValue<'ctx> {
        // A built-in type's block item: `impl Show for f64`.
        let builtin = !matches!(ty, Type::Struct(k, _) | Type::Enum(k, _) if !k.starts_with('$'))
            && !matches!(ty, Type::Handle(_));
        if builtin && let Some(t) = self.derives.target(key, name, ty, |_| false) {
            let found = self.monos.get(&instance_name(&t.key, &t.args));
            if let Some(m) = found.or_else(|| self.methods.get(&t.key)) {
                return m.signature.function;
            }
        }
        // A nominal interface's item: the method of the type's block, found
        // at the interface's concrete arguments (a generic instance's
        // conversion names them by its own parameters).
        let concrete: Vec<Type> = args.iter().map(|a| self.concrete(a)).collect();
        let method = &self.block_method(ty, key, &concrete, name);
        let own = match ty {
            Type::Handle(owner) => self.methods.get(&method_key(owner, method)),
            Type::Struct(owner, targs) | Type::Enum(owner, targs) => {
                let k = method_key(owner, method);
                match targs.is_empty() {
                    true => self.methods.get(&k).or_else(|| self.monos.get(&k)),
                    false => self.monos.get(&instance_name(&k, targs)),
                }
            }
            _ => None,
        };
        let default = || {
            let k = format!("{key}.{name}");
            let all = [std::slice::from_ref(ty), args].concat();
            self.monos.get(&instance_name(&k, &all))
        };
        own.or_else(default)
            .expect("checked: a satisfied interface's methods are compiled")
            .signature
            .function
    }

    /// `lugha_type_<Type>`: a byte whose address identifies `ty` to type
    /// patterns.
    pub(super) fn type_id(&self, ty: &Type) -> PointerValue<'ctx> {
        let name = format!("lugha_type_{}", symbol(&ty.to_string()));
        if let Some(global) = self.module.get_global(&name) {
            return global.as_pointer_value();
        }
        let byte = self.context.i8_type();
        let global = self.module.add_global(byte, None, &name);
        global.set_initializer(&byte.const_zero());
        global.set_constant(true);
        global.set_linkage(Linkage::Internal);
        // Compared by address: one in the program, whichever unit made it.
        if let Some(unit) = self.unit {
            super::unit_link::identity(&self.module, global, unit.comdats);
        }
        global.as_pointer_value()
    }

    /// `lugha_copy_<mangled>_box(ptr) -> ptr`: a new box holding a deep copy
    /// of the old box's value.
    pub(super) fn box_copy(&mut self, ty: &Type) -> FunctionValue<'ctx> {
        let name = format!("lugha_copy_{}_box", mangle(ty));
        if let Some(function) = self.module.get_function(&name) {
            return function;
        }
        let ptr = self.context.ptr_type(Default::default());
        let function = self.module.add_function(
            &name,
            ptr.fn_type(&[ptr.into()], false),
            Some(Linkage::Internal),
        );
        // Build the body elsewhere, then come back to where lowering was.
        let (saved_block, saved_function) = (self.builder.get_insert_block(), self.function);
        self.function = Some(function);
        self.builder
            .position_at_end(self.context.append_basic_block(function, "entry"));
        let source = function
            .get_nth_param(0)
            .expect("one parameter")
            .into_pointer_value();
        let value = self.load_element(source, ty);
        let value = self.deep_copy(value, ty);
        let copy = self.new_box(ty, value);
        self.builder.build_return(Some(&copy)).expect(POSITIONED);
        self.function = saved_function;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        function
    }
}

// Interface values from the MIR, laid out as codegen's: a value is
// `{ table, box }`, the box a counted object holding the concrete value,
// the table `lugha_vt_<Type>.<Interface>`: the type's identity, its box
// copy, then each method in the interface's order, taking the receiver
// as a pointer to the box. A body that takes its receiver by value gets
// a small function loading it from the box first.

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
        // Compared by address when converting to an interface it extends:
        // the main unit defines every table, the others declare them.
        if l.unit.is_some_and(|u| !u.main) {
            let count = SLOTS as usize + methods(l, &interface).len();
            let ptr = l.context.ptr_type(Default::default());
            let layout = l.context.struct_type(&vec![ptr.into(); count], false);
            let global = l.module.add_global(layout, None, &name);
            global.set_constant(true);
            global.set_visibility(inkwell::GlobalVisibility::Hidden);
            (l.upcasts).add(&concrete, &interface, &interface, global.as_pointer_value());
            continue;
        }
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
        match l.unit {
            None => global.set_linkage(Linkage::Internal),
            Some(_) => global.set_visibility(inkwell::GlobalVisibility::Hidden),
        }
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

#[cfg(test)]
pub(super) mod tests {
    use crate::codegen::test_util::ir;

    pub(in crate::codegen) const SHAPES: &str = "interface Shape { fun area(self): f64; fun grow(mut self, k: f64); }\n\
        struct Circle { r: f64 }\n\
        impl Shape for Circle { fun area(self): f64 = self.r; fun grow(mut self, k: f64) { self.r *= k; } }\n\
        struct Square { side: f64 }\n\
        impl Shape for Square { fun area(self): f64 = self.side; fun grow(mut self, k: f64) { self.side *= k; } }\n";

    pub(in crate::codegen) fn body<'a>(ir: &'a str, function: &str) -> &'a str {
        // The definition, wherever it is: rewritten functions move to the
        // module's end, after their callers.
        let call = format!("@lugha_fn_{function}(");
        let header = ir
            .match_indices("define ")
            .map(|(at, _)| at)
            .find(|&at| ir[at..].lines().next().is_some_and(|l| l.contains(&call)))
            .unwrap_or_else(|| panic!("{function} is not defined: {ir}"));
        let start = &ir[header..];
        &start[..start.find("\n}").unwrap()]
    }

    #[test]
    fn each_converted_pair_gets_one_table() {
        let ir = ir(&format!(
            "{SHAPES}fun main() {{ let a: Shape = Circle {{ r: 1.0 }}; let b: Shape = Circle {{ r: 2.0 }}; let c: Shape = Square {{ side: 1.0 }}; }}"
        ));
        assert_eq!(ir.matches("@lugha_vt_Circle.Shape = ").count(), 1, "{ir}");
        assert_eq!(ir.matches("@lugha_vt_Square.Shape = ").count(), 1, "{ir}");
        let table = ir
            .lines()
            .find(|l| l.starts_with("@lugha_vt_Circle.Shape = "))
            .unwrap();
        let (area, grow) = (
            table.find("@\"lugha_fn_Circle.area@Shape\""),
            table.find("@\"lugha_fn_Circle.grow@Shape\""),
        );
        assert!(
            area.is_some() && area < grow,
            "methods in declaration order: {table}"
        );
        assert!(
            table.contains("@lugha_type_Circle") && table.contains("@lugha_copy_6Circle_box"),
            "{table}"
        );
    }

    #[test]
    fn conversion_boxes_on_the_heap() {
        let ir = ir(&format!(
            "{SHAPES}fun main() {{ let a: Shape = Circle {{ r: 1.0 }}; }}"
        ));
        let main = body(&ir, "main");
        assert!(main.contains("call ptr @lugha_rt_rc_alloc(i64 8,"), "{ir}");
        assert!(!ir.contains("malloc"), "{ir}");
    }

    #[test]
    fn programs_without_interface_values_have_no_tables() {
        let ir = ir(&format!(
            "{SHAPES}fun main() {{ let c = Circle {{ r: 1.0 }}; c.area(); }}"
        ));
        for symbol in ["lugha_vt_", "lugha_type_", "_box"] {
            assert!(!ir.contains(symbol), "{symbol}: {ir}");
        }
    }

    #[test]
    fn a_built_in_types_table_holds_its_blocks_items() {
        let ir = ir("interface Show { fun label(self): string; }\n\
             impl Show for f64 { fun label(self): string = \"f\"; }\n\
             impl<T: Show> Show for T[] { fun label(self): string = \"a\"; }\n\
             fun main() { let a: Show = 1.5; let b: Show = [2.5]; }");
        let table = |name: &str| {
            ir.lines()
                .find(|l| l.starts_with(name))
                .unwrap_or_else(|| panic!("no {name}: {ir}"))
                .to_string()
        };
        assert!(
            table("@lugha_vt_f64.Show = ").contains("Show@f64.label"),
            "{ir}"
        );
        let array = table("@\"lugha_vt_f64[].Show\" = ");
        assert!(array.contains("Show@array.label<f64>"), "{array}");
    }
}
