//! Structs in codegen: named LLVM types, the hand-computed
//! layout every element size comes from, literals, field reads and field
//! addresses.
//!
//! Struct values are SSA aggregates (`%S`); fields are stored like array
//! elements, so a `bool` field is an `i8`.

use inkwell::types::BasicTypeEnum;
use inkwell::values::BasicValueEnum;

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use crate::ast::{Expr, Ident};
use crate::check::{Enums, Structs, Type};

/// True if a struct's fields in `Checked.structs` are an `extern union`'s:
/// they start with the checker's mark.
pub(super) fn is_union_fields(fields: &[(String, Type)]) -> bool {
    fields
        .first()
        .is_some_and(|(f, _)| f == crate::check::UNION_MARK)
}

/// `(size, alignment)` in bytes of a value of type `ty` held in memory, on
/// a target whose pointers take `ptr` bytes (4 or 8): natural alignment,
/// matching LLVM's layout for `%S` there (64-bit integers and floats are
/// 8-byte aligned on every target lughac builds for).
pub(super) fn layout(ty: &Type, structs: &Structs, enums: &Enums, ptr: u64) -> (u64, u64) {
    match ty {
        Type::U8 | Type::I8 | Type::Bool => (1, 1),
        // `()` takes no memory.
        Type::Unit => (0, 1),
        Type::I16 | Type::U16 => (2, 2),
        Type::I32 | Type::U32 | Type::F32 | Type::Char => (4, 4),
        Type::I64 | Type::U64 | Type::F64 => (8, 8),
        // C's own integer, at its width on the target.
        Type::CInt(c) => (u64::from(c.bytes), u64::from(c.bytes)),
        Type::String | Type::Array(_) | Type::Ref(_) => (ptr, ptr),
        Type::Task(_) | Type::Chan(_, _) | Type::Actor(..) | Type::Weak(_) => (ptr, ptr),
        // A handle is a C pointer.
        Type::Handle(_) => (ptr, ptr),
        // `{ code, env }`, `{ table, box }`: two pointers.
        Type::Fun(..) | Type::Own(_) | Type::Interface(..) => (2 * ptr, ptr),
        // `{ elements, count }`: a pointer and an `i64`.
        Type::View(..) => (16, 8),
        // An `extern union`: its largest field, at its largest alignment.
        Type::Struct(..) if is_union_fields(&structs[&ty.to_string()]) => {
            let (mut size, mut align) = (0u64, 1u64);
            for (_, field) in &structs[&ty.to_string()][1..] {
                let (field_size, field_align) = layout(field, structs, enums, ptr);
                size = size.max(field_size);
                align = align.max(field_align);
            }
            (size.next_multiple_of(align), align)
        }
        Type::Struct(..) => {
            let (mut size, mut align) = (0u64, 1u64);
            for (_, field) in &structs[&ty.to_string()] {
                let (field_size, field_align) = layout(field, structs, enums, ptr);
                size = size.next_multiple_of(field_align) + field_size;
                align = align.max(field_align);
            }
            (size.next_multiple_of(align), align)
        }
        // `Option` of a handle is held as C's nullable pointer.
        Type::Option(inner) if matches!(**inner, Type::Handle(_)) => (ptr, ptr),
        Type::Enum(_, _) | Type::Option(_) => super::enums::enum_layout(ty, structs, enums, ptr),
        _ => unreachable!("checked: {ty} is not stored in memory"),
    }
}

impl<'ctx> Lowerer<'ctx> {
    /// Declares `%S` for every struct: all opaque first, then their bodies, so
    /// fields may name structs declared later.
    pub(super) fn declare_structs(&self) {
        for name in self.structs.keys() {
            self.context.opaque_struct_type(name);
        }
        for (name, fields) in &self.structs {
            let body: Vec<BasicTypeEnum> = if is_union_fields(fields) {
                // A union: whole units of its alignment, as many as its size needs.
                let ty = Type::Struct(name.clone(), Vec::new());
                let ptr = self.target.pointer_bytes();
                let (size, align) = layout(&ty, &self.structs, &self.enums, ptr);
                let unit = match align {
                    1 => self.context.i8_type(),
                    2 => self.context.i16_type(),
                    4 => self.context.i32_type(),
                    _ => self.context.i64_type(),
                };
                vec![
                    unit.array_type(u32::try_from(size / align).expect("small union"))
                        .into(),
                ]
            } else {
                fields.iter().map(|(_, ty)| self.storage_type(ty)).collect()
            };
            let named = self
                .context
                .get_struct_type(name)
                .expect("declared just above");
            named.set_body(&body, false);
        }
    }

    /// Bytes per array element of type `ty`.
    pub(super) fn element_size(&self, ty: &Type) -> u64 {
        layout(ty, &self.structs, &self.enums, self.target.pointer_bytes()).0
    }

    /// True if `ty` is an `extern union`.
    pub(super) fn is_union(&self, ty: &Type) -> bool {
        matches!(ty, Type::Struct(..))
            && self
                .structs
                .get(&ty.to_string())
                .is_some_and(|f| is_union_fields(f))
    }

    /// The position and type of `field` in struct type `ty`.
    pub(super) fn field_index(&self, ty: &Type, field: &str) -> (u32, Type) {
        let Type::Struct(..) = ty else {
            unreachable!("checked: {ty} is a struct")
        };
        let name = ty.to_string();
        let (index, (_, field_ty)) = self.structs[&name]
            .iter()
            .enumerate()
            .find(|(_, (f, _))| f == field)
            .unwrap_or_else(|| unreachable!("checked: `{name}` has `{field}`"));
        (
            u32::try_from(index).expect("field count fits in u32"),
            field_ty.clone(),
        )
    }

    /// `S { f: e, … }`: fields evaluated in source order, places
    /// copied, then assembled in declaration order.
    pub(super) fn struct_literal(
        &mut self,
        expr: &Expr,
        given: &[(Ident, Expr)],
        base: Option<&Expr>,
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        let ty = self.ty(expr);
        let mut values = Vec::with_capacity(given.len());
        for (field, value) in given {
            let (index, field_ty) = self.field_index(&ty, &field.name);
            let written = self.value_for_store(value, &field_ty)?;
            // C's own integer: narrowed here, where a value too big panics.
            let written = self.c_int_out(written, &field_ty, value.span);
            values.push((index, self.stored_form(written, &field_ty)));
        }
        // `..base`: evaluated once, after the written fields, and stored
        // like any value (copied from a place, moved on its last use); the
        // written fields then replace its own.
        let start = match base {
            Some(base) => Some(self.value_for_store(base, &ty)?.into_struct_value()),
            None => None,
        };
        let Type::Struct(..) = &ty else {
            unreachable!("checked: a literal has its struct type")
        };
        // A union's literal: zeroed bytes with its one field written.
        if self.is_union(&ty) {
            let slot = self.entry_alloca(&ty, "union");
            let zero = super::value::llvm_type(self.context, &ty).const_zero();
            self.builder.build_store(slot, zero).expect(POSITIONED);
            // The value is already in element layout, as a field is stored.
            if let Some((_, value)) = values.first() {
                self.builder.build_store(slot, *value).expect(POSITIONED);
            }
            let llvm = super::value::llvm_type(self.context, &ty);
            return Ok(self
                .builder
                .build_load(llvm, slot, "union")
                .expect(POSITIONED));
        }
        let struct_type = self
            .context
            .get_struct_type(&ty.to_string())
            .expect("declared before lowering");
        let mut aggregate = start.unwrap_or_else(|| struct_type.get_undef());
        // The base's own value of each written
        // field is let go of: the written one replaces it.
        if start.is_some() {
            let fields = self.structs[&ty.to_string()].clone();
            for (index, _) in &values {
                let field_ty = &fields[*index as usize].1;
                let old = self
                    .builder
                    .build_extract_value(aggregate, *index, "replaced")
                    .expect("field exists");
                self.rc_release(old, field_ty);
            }
        }
        for (index, value) in values {
            aggregate = self
                .builder
                .build_insert_value(aggregate, value, index, "lit")
                .expect(POSITIONED)
                .into_struct_value();
        }
        Ok(aggregate.into())
    }

    /// `base.field` on a struct value.
    pub(super) fn struct_field(
        &mut self,
        base: &Expr,
        field: &Ident,
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        let ty = self.ty(base);
        let (index, field_ty) = self.field_index(&ty, &field.name);
        // A union's field is its bytes read as that field's type.
        if self.is_union(&ty) {
            let value = self.get(base, &ty)?;
            let slot = self.entry_alloca(&ty, "union");
            self.builder.build_store(slot, value).expect(POSITIONED);
            return Ok(self.load_element(slot, &field_ty));
        }
        let aggregate = self.get(base, &ty)?.into_struct_value();
        let raw = self
            .builder
            .build_extract_value(aggregate, index, &field.name)
            .expect("checked: the field exists");
        Ok(self.loaded_form(raw, &field_ty))
    }

    /// A value as it is held in memory: `bool` widened to `i8`, `Option` of
    /// a handle as a nullable pointer.
    pub(super) fn stored_form(
        &self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        if super::externs::is_option_handle(ty) {
            return self.option_to_pointer(value, ty);
        }
        // C's own integer at its width: cut, the value already checked
        // where one was written.
        if let Type::CInt(c) = ty {
            return self.c_int_stored(value.into_int_value(), *c).into();
        }
        if *ty != Type::Bool {
            return value;
        }
        let i8_type = self.context.i8_type();
        self.builder
            .build_int_z_extend(value.into_int_value(), i8_type, "byte")
            .expect(POSITIONED)
            .into()
    }

    /// A value read from memory: an `i8` narrowed back to `bool`, a
    /// nullable pointer back to `Option` of a handle.
    pub(super) fn loaded_form(&self, raw: BasicValueEnum<'ctx>, ty: &Type) -> BasicValueEnum<'ctx> {
        if super::externs::is_option_handle(ty) {
            return self.pointer_to_option(raw, ty);
        }
        // C's own integer, as the `i64`/`u64` Lugha sees.
        if let Type::CInt(c) = ty {
            return self.widen_from_c(raw.into_int_value(), *c).into();
        }
        if *ty != Type::Bool {
            return raw;
        }
        let bool_type = self.context.bool_type();
        self.builder
            .build_int_truncate(raw.into_int_value(), bool_type, "bool")
            .expect(POSITIONED)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::layout;
    use crate::check::{Structs, Type};
    use crate::codegen::test_util::ir;

    #[test]
    fn layouts_use_natural_alignment() {
        let s = |name: &str| Type::Struct(name.to_string(), Vec::new());
        let structs: Structs = [
            (
                "A".to_string(),
                vec![("a".into(), Type::U8), ("b".into(), Type::I64)],
            ),
            (
                "B".to_string(),
                vec![("a".into(), Type::I32), ("b".into(), Type::U8)],
            ),
            (
                "C".to_string(),
                vec![("a".into(), Type::Bool), ("b".into(), s("B"))],
            ),
        ]
        .into();
        assert_eq!(layout(&s("A"), &structs, &Default::default(), 8), (16, 8));
        assert_eq!(layout(&s("B"), &structs, &Default::default(), 8), (8, 4));
        assert_eq!(layout(&s("C"), &structs, &Default::default(), 8), (12, 4));
    }

    #[test]
    fn structs_are_named_types_with_byte_bools() {
        let ir = ir("struct P { x: f64, y: f64 }\nstruct F { on: bool }\n\
                     fun main() { let p = P { y: 1.0, x: 2.0 }; let f = F { on: true }; let b = f.on; }");
        assert!(ir.contains("%P = type { double, double }"), "{ir}");
        assert!(ir.contains("%F = type { i8 }"), "{ir}");
        // Constant fields fold; `y` is given first but stored in declaration
        // order, one field at a time.
        let x = ir.find("store double 2.000000e+00").expect("x stored");
        let y = ir.find("store double 1.000000e+00").expect("y stored");
        assert!(x < y, "{ir}");
        assert!(ir.contains("trunc i8"), "{ir}");
    }

    #[test]
    fn struct_arguments_pass_a_pointer_and_fields_use_constant_geps() {
        let ir = ir("struct P { x: f64, y: f64 }\nfun getx(p: P): f64 = p.x;\n\
                     fun main() { let mut p = P { x: 1.0, y: 2.0 }; p.y = 3.0; let x = getx(p); }");
        assert!(ir.contains("define double @lugha_fn_getx(ptr"), "{ir}");
        // Slot names are whatever slot sharing left: `p` and the
        // argument's slot may be one.
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        assert!(
            main.lines()
                .any(|l| l.contains("getelementptr inbounds nuw %P, ptr %")
                    && l.ends_with("i32 0, i32 1")),
            "{ir}"
        );
        assert!(
            main.contains("alloca %P") && main.contains("call double @lugha_fn_getx(ptr %"),
            "{ir}"
        );
    }
}
