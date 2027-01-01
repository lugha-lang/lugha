//! Functions: signatures, bodies, `return` and calls.
//!
//! Every signature is declared before any body is lowered, so calls may name
//! functions defined later in the file, including mutual recursion.

use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, CallSiteValue, FunctionValue};

use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

/// A declared function.
#[derive(Debug, Clone)]
pub(super) struct Signature<'ctx> {
    pub function: FunctionValue<'ctx>,
    pub params: Vec<Type>,
    /// `None` for a void function.
    pub ret: Option<Type>,
    /// A renamed extern whose C function was first declared with another
    /// type: calls use this type, these C parameter types and result.
    pub c_type: Option<CType<'ctx>>,
    /// An extern passing structs by value: its lowered C signature.
    pub c_sig: Option<super::c_calls::CSig<'ctx>>,
}

/// An extern's own C function type, its parameters' Lugha types (`None`
/// for pointers lughac fills in) and result.
pub(super) type CType<'ctx> = (
    inkwell::types::FunctionType<'ctx>,
    Vec<Option<Type>>,
    Option<Type>,
);

impl<'ctx> Lowerer<'ctx> {
    /// The pointer C receives for a Lugha string: its first data byte, 8 bytes
    /// past the length header, NUL-terminated.
    pub(super) fn c_string(&self, string: BasicValueEnum<'ctx>) -> BasicValueEnum<'ctx> {
        // The header layout `{ i64 len, [0 x i8] bytes }`; field 1 is the data, 8 bytes in.
        let i64_type = self.context.i64_type().into();
        let bytes = self.context.i8_type().array_type(0).into();
        let header = self.context.struct_type(&[i64_type, bytes], false);
        let data = self
            .builder
            .build_struct_gep(header, string.into_pointer_value(), 1, "cstr");
        data.expect("field 1 of a two-field struct exists").into()
    }

    /// A call of `signature`'s function with `values`: through its own C
    /// type when a renamed extern gives a shared C function another.
    pub(super) fn call_signature(
        &mut self,
        signature: &Signature<'ctx>,
        values: &[BasicMetadataValueEnum<'ctx>],
    ) -> CallSiteValue<'ctx> {
        match &signature.c_type {
            // A renamed extern with its own type for a shared C function.
            Some((fn_type, abi, ret)) => {
                let code = signature.function.as_global_value().as_pointer_value();
                let site = self
                    .builder
                    .build_indirect_call(*fn_type, code, values, "call")
                    .expect(POSITIONED);
                self.call_site_abi(site, abi, ret.as_ref());
                site
            }
            None => self
                .builder
                .build_call(signature.function, values, "call")
                .expect(POSITIONED),
        }
    }

    /// C's extensions on a call's arguments and result, for a call that
    /// doesn't go through a declaration carrying them.
    fn call_site_abi(
        &self,
        site: inkwell::values::CallSiteValue<'ctx>,
        params: &[Option<Type>],
        ret: Option<&Type>,
    ) {
        use super::declare::abi_attribute;
        use inkwell::attributes::AttributeLoc;
        for (index, ty) in params.iter().enumerate() {
            if let Some(attribute) = ty.as_ref().and_then(|ty| abi_attribute(self.context, ty)) {
                let index = u32::try_from(index).expect("parameter count fits in u32");
                site.add_attribute(AttributeLoc::Param(index), attribute);
            }
        }
        if let Some(attribute) = ret.and_then(|ty| abi_attribute(self.context, ty)) {
            site.add_attribute(AttributeLoc::Return, attribute);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn functions_are_prefixed_and_typed_by_their_signature() {
        let ir = ir(
            "fun half(x: u8): f64 = x as f64 / 2.0;\nfun main(): i32 { half(9).saturate<i32>() }",
        );
        assert!(ir.contains("define double @lugha_fn_half(i8"), "{ir}");
        assert!(ir.contains("call double @lugha_fn_half(i8"), "{ir}");
    }
}
