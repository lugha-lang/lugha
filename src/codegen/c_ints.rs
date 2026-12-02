//! C's own integer types at the boundary (`c_long`, `c_size`, …): their
//! width settled for the target as lowering starts, and the conversions
//! between it and the `i64`/`u64` Lugha code sees. A value going to C is
//! narrowed, and one C's type can't hold there panics; a value coming
//! from C is sign- or zero-extended.

use std::collections::HashMap;

use inkwell::values::{BasicValueEnum, IntValue};

use super::lower::{Lowerer, POSITIONED};
use super::targets::Target;
use crate::check::{CInt, CParam, CParams, Structs, Type};
use crate::span::Span;

/// `ty` with every C integer's width settled for `target`: as itself, a
/// view's element, or inside a function type taking or giving a view.
fn settled(ty: &Type, target: Target) -> Type {
    match ty {
        Type::CInt(c) => Type::CInt(CInt {
            kind: c.kind,
            bytes: c.kind.bytes((
                target.c_long_bytes(),
                u8::try_from(target.pointer_bytes()).expect("4 or 8"),
            )),
        }),
        Type::View(mutable, element) => Type::View(*mutable, Box::new(settled(element, target))),
        Type::Fun(params, ret) => Type::Fun(
            params.iter().map(|p| settled(p, target)).collect(),
            Box::new(settled(ret, target)),
        ),
        other => other.clone(),
    }
}

/// The expressions' types, a view's C integer elements settled for `target`.
pub(super) fn settled_types(types: &[Type], target: Target) -> Vec<Type> {
    types.iter().map(|t| settled(t, target)).collect()
}

/// The written types' table, its C integers settled for `target`.
pub(super) fn settled_annotations(
    annotations: &HashMap<Span, Type>,
    target: Target,
) -> HashMap<Span, Type> {
    annotations
        .iter()
        .map(|(at, ty)| (*at, settled(ty, target)))
        .collect()
}

/// The structs' fields, C integers' widths settled for `target`.
pub(super) fn settled_structs(structs: &Structs, target: Target) -> Structs {
    structs
        .iter()
        .map(|(key, fields)| {
            let fields = fields
                .iter()
                .map(|(name, ty)| (name.clone(), settled(ty, target)))
                .collect();
            (key.clone(), fields)
        })
        .collect()
}

/// The externs' plans, their callbacks' C integers settled for `target`.
pub(super) fn settled_plans(plans: &CParams, target: Target) -> CParams {
    plans
        .iter()
        .map(|(key, plan)| {
            let plan = plan
                .iter()
                .map(|c| match c {
                    CParam::Callback {
                        params,
                        ret,
                        data,
                        spawned,
                        realtime,
                    } => CParam::Callback {
                        params: params.iter().map(|t| settled(t, target)).collect(),
                        ret: settled(ret, target),
                        data: *data,
                        spawned: *spawned,
                        realtime: *realtime,
                    },
                    other => other.clone(),
                })
                .collect();
            (key.clone(), plan)
        })
        .collect()
}

/// What Lugha code sees of `ty`: a C integer's `i64` or `u64`, else
/// `ty` itself.
pub(super) fn lugha_view(ty: &Type) -> Type {
    match ty {
        Type::CInt(c) => c.kind.lugha(),
        other => other.clone(),
    }
}

impl<'ctx> Lowerer<'ctx> {
    /// The written type `ty` of a signature: as written for an extern,
    /// which C's widths are for; else what Lugha code sees, as for a
    /// function C calls, whose own body works in `i64`s (its C entry
    /// converts).
    pub(super) fn boundary_type(&self, ty: &crate::ast::Type, is_extern: bool) -> Type {
        let written = self.annotation_type(ty);
        if is_extern {
            written
        } else {
            lugha_view(&written)
        }
    }

    /// `value`, a Lugha `i64`/`u64`, as the C integer `c`: as it is where
    /// C's width is 64 bits, else narrowed; one that doesn't fit panics at
    /// `at`.
    pub(super) fn narrow_to_c(
        &mut self,
        value: IntValue<'ctx>,
        c: CInt,
        at: Span,
    ) -> IntValue<'ctx> {
        if c.bytes == 8 || value.get_type().get_bit_width() != 64 {
            return value;
        }
        let narrow = self.context.i32_type();
        let cut = self
            .builder
            .build_int_truncate(value, narrow, "c.int")
            .expect(POSITIONED);
        let back = self.widen(cut, c.kind.signed());
        let fits = self
            .builder
            .build_int_compare(inkwell::IntPredicate::EQ, back, value, "c.fits")
            .expect(POSITIONED);
        let (bad, good) = (self.append("c.int.bad"), self.append("c.int.ok"));
        self.builder
            .build_conditional_branch(fits, good, bad)
            .expect(POSITIONED);
        self.builder.position_at_end(bad);
        let signed = c.kind.lugha() == Type::I64;
        self.c_int_panic(value, c, signed, at);
        self.builder.position_at_end(good);
        cut
    }

    /// `value`, the C integer `c` C gave, as the `i64`/`u64` Lugha sees.
    pub(super) fn widen_from_c(&self, value: IntValue<'ctx>, c: CInt) -> IntValue<'ctx> {
        if value.get_type().get_bit_width() == 64 {
            return value;
        }
        self.widen(value, c.kind.signed())
    }

    /// `value` at the C integer `c`'s width in memory: cut where it is
    /// narrower, unchecked (the value was checked where it was written).
    pub(super) fn c_int_stored(&self, value: IntValue<'ctx>, c: CInt) -> IntValue<'ctx> {
        if value.get_type().get_bit_width() == u32::from(c.bytes) * 8 {
            return value;
        }
        self.builder
            .build_int_truncate(value, self.context.i32_type(), "c.int")
            .expect(POSITIONED)
    }

    /// [`Lowerer::narrow_to_c`] or [`Lowerer::widen_from_c`] for a basic value
    /// of type `ty`, which isn't touched unless it is a C integer.
    pub(super) fn c_int_out(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
        at: Span,
    ) -> BasicValueEnum<'ctx> {
        match ty {
            Type::CInt(c) => self.narrow_to_c(value.into_int_value(), *c, at).into(),
            _ => value,
        }
    }

    /// The C integer `value` of type `ty` as Lugha sees it; anything else
    /// as it is.
    pub(super) fn c_int_in(&self, value: BasicValueEnum<'ctx>, ty: &Type) -> BasicValueEnum<'ctx> {
        match ty {
            Type::CInt(c) => self.widen_from_c(value.into_int_value(), *c).into(),
            _ => value,
        }
    }

    /// `panic: <value> doesn't fit C's <type> (<bits> bits) here` at `at`.
    fn c_int_panic(&mut self, value: IntValue<'ctx>, c: CInt, signed: bool, at: Span) {
        let file = self.file_name(at.start);
        let (line, col) = self.source.line_col(at.start);
        let (i32_type, i64_type) = (self.context.i32_type(), self.context.i64_type());
        let name = self
            .builder
            .build_global_string_ptr(c.kind.shown(), "c.name")
            .expect(POSITIONED)
            .as_pointer_value();
        let panic = self.runtime(
            "lugha_rt_panic_c_int",
            &[
                Type::I64,
                Type::I32,
                Type::String,
                Type::I64,
                Type::String,
                Type::I64,
                Type::I64,
            ],
            None,
        );
        let args = [
            value.into(),
            i32_type.const_int(u64::from(signed), false).into(),
            name.into(),
            i64_type.const_int(u64::from(c.bytes) * 8, false).into(),
            file.into(),
            i64_type.const_int(line as u64, false).into(),
            i64_type.const_int(col as u64, false).into(),
        ];
        self.builder.build_call(panic, &args, "").expect(POSITIONED);
        self.builder.build_unreachable().expect(POSITIONED);
    }

    fn widen(&self, value: IntValue<'ctx>, signed: bool) -> IntValue<'ctx> {
        let wide = self.context.i64_type();
        let widened = if signed {
            self.builder.build_int_s_extend(value, wide, "c.wide")
        } else {
            self.builder.build_int_z_extend(value, wide, "c.wide")
        };
        widened.expect(POSITIONED)
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::Target;
    use crate::codegen::test_util::ir_for;

    const SRC: &str = "extern fun labs(x: c_long): c_long;\n\
                       extern fun strlen(s: string): c_size;\n\
                       fun main() { let n = labs(-3) + strlen(\"ab\"); }";

    #[test]
    fn on_64_bit_linux_they_pass_as_they_are() {
        let ir = ir_for(SRC, Target::X86_64Linux);
        assert!(ir.contains("declare i64 @labs(i64"), "{ir}");
        assert!(ir.contains("declare i64 @strlen(ptr"), "{ir}");
        assert!(!ir.contains("lugha_rt_panic_c_int"), "{ir}");
    }

    #[test]
    fn on_32_bit_arm_they_are_narrowed_checked_and_widened() {
        let ir = ir_for(SRC, Target::Armv7Linux);
        assert!(ir.contains("declare i32 @labs(i32"), "{ir}");
        assert!(ir.contains("declare i32 @strlen(ptr"), "{ir}");
        assert!(ir.contains("@lugha_rt_panic_c_int("), "{ir}");
        assert!(ir.contains("sext i32"), "labs is signed: {ir}");
        assert!(ir.contains("zext i32"), "strlen is unsigned: {ir}");
    }

    #[test]
    fn on_windows_long_is_32_bits_and_size_t_64() {
        let ir = ir_for(SRC, Target::X86_64Windows);
        assert!(ir.contains("declare i32 @labs(i32"), "{ir}");
        assert!(ir.contains("declare i64 @strlen(ptr"), "{ir}");
    }
}
