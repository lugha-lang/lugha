//! Values C holds between calls in codegen: `$os.held_put(v)` puts `v` in a
//! counted box, marked shared, and gives it to the runtime's table, which
//! answers the handle's word; `$os.held_get(h)` asks the table for the box
//! (checked against the value's type) and copies the value out. A
//! `Held<T>` is a struct of that one word, which crosses to C as itself.

use inkwell::module::Linkage;
use inkwell::values::{BasicValueEnum, PointerValue};

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use crate::ast::Expr;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// `$os.held_put(value)` or `$os.held_get(held)`.
    pub(super) fn held_call(
        &mut self,
        op: &str,
        args: &[Expr],
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        let arg_ty = self.ty(&args[0]);
        if op == "held_put" {
            let value = self.value_for_store(&args[0], &arg_ty)?;
            return Ok(self.held_put_value(value, &arg_ty, args[0].span.start));
        }
        let Type::Struct(_, kept) = &arg_ty else {
            unreachable!("checked: `held_get` takes a `Held`")
        };
        let held = self.get(&args[0], &arg_ty)?;
        Ok(self.held_get_value(held, &kept[0]))
    }

    /// The word of a handle to `value`, of type `arg_ty`, which the
    /// table now holds: `value` is given, its count the table's. A box
    /// the cycle collector watches is made at `at`.
    pub(super) fn held_put_value(
        &mut self,
        value: BasicValueEnum<'ctx>,
        arg_ty: &Type,
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let size = self
            .context
            .i64_type()
            .const_int(self.box_size(arg_ty), false);
        let drop = self.rc_ref_box_drop(arg_ty);
        let box_ptr = if self.cycle_prone(arg_ty) {
            self.new_cell(size, drop, at)
        } else {
            self.new_object(size, drop, "held")
        };
        self.store_element(box_ptr, arg_ty, value);
        // Any thread C calls in on may read it from now on.
        self.rc_pointer_op(box_ptr, super::rc::RcOp::Mark);
        let kind = self.held_kind(arg_ty);
        self.rt(
            "lugha_rt_held_put",
            &[Type::String, Type::String],
            Some(Type::U64),
            &[box_ptr.into(), kind.into()],
        )
        .expect("lugha_rt_held_put returns the handle")
    }

    /// The value of type `inner` that `held`, a `Held<inner>`, names: a
    /// new count of it, the caller's.
    pub(super) fn held_get_value(
        &mut self,
        held: BasicValueEnum<'ctx>,
        inner: &Type,
    ) -> BasicValueEnum<'ctx> {
        let word = self
            .builder
            .build_extract_value(held.into_struct_value(), 0, "held.word")
            .expect("a Held is one word");
        let box_ptr = self.held_box(word, inner);
        let value = self.ref_contents(box_ptr, inner);
        // The table's answer was held for this read alone.
        self.rc_release(box_ptr.into(), &Type::Ref(Box::new(inner.clone())));
        value
    }

    /// The box the table holds under `word`, retained for the caller;
    /// a released, made-up or other type's word panics in the runtime.
    fn held_box(&mut self, word: BasicValueEnum<'ctx>, inner: &Type) -> PointerValue<'ctx> {
        let kind = self.held_kind(inner);
        self.rt(
            "lugha_rt_held_get",
            &[Type::U64, Type::String],
            Some(Type::String),
            &[word, kind.into()],
        )
        .expect("lugha_rt_held_get returns the box")
        .into_pointer_value()
    }

    /// The identity of held values of type `ty`: the address of one byte
    /// named after the type, so the table can tell a `Held<A>` from a
    /// `Held<B>` without knowing either.
    fn held_kind(&mut self, ty: &Type) -> PointerValue<'ctx> {
        let name = format!("lugha_held_kind.{ty}");
        let global = self.module.get_global(&name).unwrap_or_else(|| {
            let byte = self.context.i8_type();
            let global = self.module.add_global(byte, None, &name);
            global.set_initializer(&byte.const_zero());
            global.set_constant(true);
            global.set_linkage(Linkage::Private);
            global
        });
        global.as_pointer_value()
    }

    /// The `Held<T>` of type `ty` whose word is `word`.
    pub(super) fn held_from_word(
        &mut self,
        word: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let named = self
            .context
            .get_struct_type(&ty.to_string())
            .expect("declared before lowering");
        self.builder
            .build_insert_value(named.get_undef(), word, 0, "held")
            .expect(POSITIONED)
            .into_struct_value()
            .into()
    }

    /// The word of `held`, a `Held<T>`.
    pub(super) fn held_word(&mut self, held: BasicValueEnum<'ctx>) -> BasicValueEnum<'ctx> {
        self.builder
            .build_extract_value(held.into_struct_value(), 0, "held.word")
            .expect("a Held is one word")
    }
}

impl<'ctx> Lowerer<'ctx> {
    /// What crosses to C for `ty`: the word, for a `Held<T>` or an
    /// `Option<Held<T>>` and for a scope C opened; `ty` itself otherwise.
    pub(super) fn c_side(ty: &Type) -> Type {
        if crate::check::crosses_as_held(ty) || crate::check::c_scope(ty) {
            Type::U64
        } else {
            ty.clone()
        }
    }

    /// The Lugha value of type `ty`, a `Held<T>` or `Option<Held<T>>`, C
    /// passed as `word` (0 is `None`).
    pub(super) fn held_from_c(
        &mut self,
        word: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let Type::Option(inner) = ty else {
            return self.held_from_word(word, ty);
        };
        let held = self.held_from_word(word, inner);
        let some = self.construct_values(ty, "Some", vec![held]);
        let none = self.construct_values(ty, "None", Vec::new());
        let is_none = self
            .builder
            .build_int_compare(
                inkwell::IntPredicate::EQ,
                word.into_int_value(),
                self.context.i64_type().const_zero(),
                "held.none",
            )
            .expect(POSITIONED);
        self.builder
            .build_select(is_none, none, some, "held.option")
            .expect(POSITIONED)
    }

    /// The word C gets for `value` of type `ty`, a `Held<T>` or
    /// `Option<Held<T>>` (0 for `None`).
    pub(super) fn held_to_c(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        if !matches!(ty, Type::Option(_)) {
            return self.held_word(value);
        }
        let slot = self.entry_alloca(ty, "held.opt");
        self.builder.build_store(slot, value).expect(POSITIONED);
        let (some, payloads) = self.variant(ty, "Some");
        let is_some = self
            .builder
            .build_int_compare(
                inkwell::IntPredicate::EQ,
                self.tag(ty, slot),
                self.context.i32_type().const_int(u64::from(some), false),
                "is.some",
            )
            .expect(POSITIONED);
        let i64_type = self.context.i64_type();
        // A `Held` is one word, so its payload's address is the word's.
        let address = self.payload_address(ty, slot, &payloads, 0);
        let word = self
            .builder
            .build_load(i64_type, address, "held.word")
            .expect(POSITIONED);
        self.builder
            .build_select(is_some, word, i64_type.const_zero().into(), "held.c")
            .expect(POSITIONED)
    }
}
