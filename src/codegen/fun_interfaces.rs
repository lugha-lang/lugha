//! Function types as interfaces in codegen. A function value stays a
//! `{ code, env }` pair; two bridges join it to the interface machinery:
//! a table slot for `call` on a function value (it loads the pair from the
//! box and calls it), and a struct implementing a function interface turned
//! into a function value (its `call` method is the code, the boxed struct
//! the environment: a method takes its `self` struct by pointer, as code
//! takes its environment).

use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::FunctionValue;

use super::lower::{Lowerer, POSITIONED};
use super::value::{Value, llvm_type};
use crate::check::{Type, symbol};

impl<'ctx> Lowerer<'ctx> {
    /// The table slot for `call` on a function value of type `ty`:
    /// `(box, args…) -> ret`, calling the pair the box holds. Emitted once.
    pub(super) fn fun_call_slot(&mut self, ty: &Type) -> FunctionValue<'ctx> {
        let Type::Fun(params, ret) = ty else {
            unreachable!("a function value's slot")
        };
        let name = format!(
            "lugha_fn_$prelude/$Fun{}.call<{}>",
            params.len(),
            symbol(&ty.to_string())
        );
        if let Some(existing) = self.module.get_function(&name) {
            return existing;
        }
        let ptr = self.context.ptr_type(Default::default());
        let mut types: Vec<BasicMetadataTypeEnum> = vec![ptr.into()];
        types.extend(params.iter().map(|p| self.param_type(p)));
        let fn_type = match **ret {
            Type::Unit => self.context.void_type().fn_type(&types, false),
            ref r => llvm_type(self.context, r).fn_type(&types, false),
        };
        let slot = self
            .module
            .add_function(&name, fn_type, Some(Linkage::Internal));
        // Build the body elsewhere, then come back to where lowering was.
        let (saved_block, saved_function) = (self.builder.get_insert_block(), self.function);
        self.function = Some(slot);
        self.builder
            .position_at_end(self.context.append_basic_block(slot, "entry"));
        let boxed = slot
            .get_nth_param(0)
            .expect("the box comes first")
            .into_pointer_value();
        let pair = self
            .builder
            .build_load(llvm_type(self.context, ty), boxed, "fun")
            .expect(POSITIONED)
            .into_struct_value();
        let args = slot.get_param_iter().skip(1).map(Into::into).collect();
        match self.call_pair(pair, (params, ret), args) {
            Value::Val(v) => self.builder.build_return(Some(&v)),
            _ => self.builder.build_return(None),
        }
        .expect(POSITIONED);
        self.function = saved_function;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        slot
    }
}
