//! Printing values in codegen. A value's text for `print`, `to_string` and
//! `"{x}"` is its `Display`: numbers, `bool`, `char` and strings inline, any
//! other type through its `impl Display`'s `show`. Its debug form, for
//! `x.debug()`, `debug(x)` and panics, is inline for those same types, the
//! prelude's `Debug` blocks or a type's own `impl Debug` for the rest, and
//! a fixed form for what has no structure to show (`<fun>`, `<task>`). Each
//! non-inline type's debug form is one `lugha_debug_<type>` helper.

use inkwell::values::{BasicValueEnum, ValueKind};

use super::instances::instance_name;
use super::lower::{Lowerer, POSITIONED};
use super::methods::{Method, key};
use crate::check::{DISPLAY, Type};

/// True for the types that print without a helper.
fn plain(ty: &Type) -> bool {
    ty.is_numeric() || matches!(ty, Type::Bool | Type::String | Type::Char)
}

impl<'ctx> Lowerer<'ctx> {
    /// A value's `Display` text: a string is itself. Under reference
    /// counting the text is owned: a string gets one more holder.
    pub(super) fn text(&mut self, value: BasicValueEnum<'ctx>, ty: &Type) -> BasicValueEnum<'ctx> {
        match ty {
            Type::String => {
                self.rc_hold_string(value);
                value
            }
            _ if plain(ty) => self.text_of(ty, value),
            Type::Interface(..) => self
                .dynamic_show(value, ty)
                .expect("checked: a printed interface declares `show`"),
            _ => {
                let show = self
                    .item_method(ty, DISPLAY, "show")
                    .expect("checked: a printed value implements `Display`");
                self.call_item(&show, value, ty)
            }
        }
    }

    /// `a + b` for two owned strings, which it lets go of: under
    /// reference counting both are released once joined.
    pub(super) fn concat_owned(
        &mut self,
        a: BasicValueEnum<'ctx>,
        b: BasicValueEnum<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let joined = self.concat(a, b);
        self.rc_pointer(a.into_pointer_value(), false);
        self.rc_pointer(b.into_pointer_value(), false);

        joined
    }

    /// One more holder of the string `value`.
    pub(super) fn rc_hold_string(&mut self, value: BasicValueEnum<'ctx>) {
        self.rc_pointer(value.into_pointer_value(), true);
    }

    /// Lets go of the owned string `value`.
    pub(super) fn rc_drop_string(&mut self, value: BasicValueEnum<'ctx>) {
        self.rc_pointer(value.into_pointer_value(), false);
    }

    pub(super) fn concat(
        &mut self,
        a: BasicValueEnum<'ctx>,
        b: BasicValueEnum<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        self.call_runtime_value(
            "lugha_rt_str_concat",
            &[Type::String, Type::String],
            &[a, b],
        )
    }

    /// `ty`'s method for item `name` of prelude interface `interface`: its
    /// `impl` block's, or the block covering it, compiled as an instance.
    fn item_method(&self, ty: &Type, interface: &str, name: &str) -> Option<Method<'ctx>> {
        if let Some(t) = self.derives.target(interface, name, ty, |_| false) {
            return self.monos.get(&instance_name(&t.key, &t.args)).cloned();
        }
        let method = self.block_method(ty, interface, &[], name);
        let (owner, args) = match ty {
            Type::Struct(owner, args) | Type::Enum(owner, args) => (owner, args.as_slice()),
            Type::Handle(owner) => (owner, &[][..]),
            _ => return None,
        };
        if method == name {
            return None;
        }
        let k = key(owner, &method);
        match args.is_empty() {
            true => self.methods.get(&k).or_else(|| self.monos.get(&k)).cloned(),
            false => self.monos.get(&instance_name(&k, args)).cloned(),
        }
    }

    /// `m(value)`, the receiver passed through a stack slot.
    fn call_item(
        &mut self,
        m: &Method<'ctx>,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let slot = self.entry_alloca(ty, "self");
        self.builder.build_store(slot, value).expect(POSITIONED);
        let call = self
            .builder
            .build_call(m.signature.function, &[slot.into()], "text")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            ValueKind::Basic(text) => text,
            ValueKind::Instruction(_) => unreachable!("`show` and `debug` return a string"),
        }
    }

    /// `x.show()` on interface value `value`, through its table: `None`
    /// when the interface doesn't declare `show`.
    fn dynamic_show(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> Option<BasicValueEnum<'ctx>> {
        let Type::Interface(key, targs) = ty else {
            return None;
        };
        let methods = self.interfaces[key].methods_at(targs);
        let index = methods.iter().position(|m| m.name == "show")?;
        let (table, boxed) = self.parts(value.into_struct_value());
        let slot =
            u32::try_from(index).expect("method count fits in u32") + super::interfaces::SLOTS;
        let code = self.slot(table, slot);
        let ptr = self.context.ptr_type(Default::default());
        let site = self
            .builder
            .build_indirect_call(
                ptr.fn_type(&[ptr.into()], false),
                code,
                &[boxed.into()],
                "shown",
            )
            .expect(POSITIONED);
        match site.try_as_basic_value() {
            ValueKind::Basic(text) => Some(text),
            ValueKind::Instruction(_) => unreachable!("`show` returns a string"),
        }
    }
}
