//! Function values in codegen: a value is a
//! `{ code, env }` pair. A named function's code is its `lugha_ref_`
//! wrapper, which takes the environment first and calls the function; its
//! environment is null. Calling a value is an indirect call.

use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType};
use inkwell::values::{BasicMetadataValueEnum, FunctionValue, ValueKind};

use super::lower::{Lowerer, POSITIONED};
use super::value::{Value, llvm_type};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// `lugha_ref_<symbol>`: `target` with an environment pointer first,
    /// emitted once.
    pub(super) fn wrapper(&mut self, target: FunctionValue<'ctx>) -> FunctionValue<'ctx> {
        let symbol = target.get_name().to_string_lossy().into_owned();
        let name = symbol.replacen("lugha_fn_", "lugha_ref_", 1);
        if let Some(existing) = self.module.get_function(&name) {
            return existing;
        }
        let target_type = target.get_type();
        let ptr = self.context.ptr_type(Default::default());
        let mut params: Vec<BasicMetadataTypeEnum> = vec![ptr.into()];
        params.extend(target_type.get_param_types());
        let fn_type = match target_type.get_return_type() {
            Some(ret) => ret.fn_type(&params, false),
            None => self.context.void_type().fn_type(&params, false),
        };
        let wrapper = self
            .module
            .add_function(&name, fn_type, Some(Linkage::Internal));
        // Build the body elsewhere, then come back to where lowering was.
        let saved = self.builder.get_insert_block();
        self.builder
            .position_at_end(self.context.append_basic_block(wrapper, "entry"));
        let args: Vec<_> = wrapper.get_param_iter().skip(1).map(Into::into).collect();
        let call = self
            .builder
            .build_call(target, &args, "call")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            ValueKind::Basic(result) => self.builder.build_return(Some(&result)),
            ValueKind::Instruction(_) => self.builder.build_return(None),
        }
        .expect(POSITIONED);
        if let Some(block) = saved {
            self.builder.position_at_end(block);
        }
        wrapper
    }

    /// Calls function value `pair` (`{ code, env }`) of parameter types
    /// `params` and result `ret` with `values`, already lowered as arguments.
    pub(super) fn call_pair(
        &mut self,
        pair: inkwell::values::StructValue<'ctx>,
        (params, ret): (&[Type], &Type),
        args: Vec<BasicMetadataValueEnum<'ctx>>,
    ) -> Value<'ctx> {
        let code = self
            .builder
            .build_extract_value(pair, 0, "code")
            .expect("a pair has 2 fields");
        let env = self
            .builder
            .build_extract_value(pair, 1, "env")
            .expect("a pair has 2 fields");
        let mut values = vec![env.into()];
        values.extend(args);
        let ptr = self.context.ptr_type(Default::default());
        let mut types: Vec<BasicMetadataTypeEnum> = vec![ptr.into()];
        types.extend(params.iter().map(|p| self.param_type(p)));
        let fn_type = match ret {
            Type::Unit => self.context.void_type().fn_type(&types, false),
            ret => llvm_type(self.context, ret).fn_type(&types, false),
        };
        let site = self
            .builder
            .build_indirect_call(fn_type, code.into_pointer_value(), &values, "call")
            .expect(POSITIONED);
        match site.try_as_basic_value() {
            ValueKind::Basic(result) => Value::Val(result),
            ValueKind::Instruction(_) => Value::Void,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn a_variant_value_has_one_wrapper() {
        let ir = ir("enum Shape { Circle(f64), Empty }\n\
                     fun main() { let a = Shape.Circle; let b = Shape.Circle; let c = [Shape.Circle]; }");
        assert_eq!(ir.matches("@lugha_ref_Shape.Circle(ptr").count(), 1, "{ir}");
    }
}
