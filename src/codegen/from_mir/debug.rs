//! `x.debug()` from the MIR: a value's debug form, built from the shapes
//! the MIR gives (a struct's bare name and fields, an enum's variants), as
//! its interpreter prints them. Strings and chars are quoted by the
//! runtime, numbers written as `to_string` writes them, and a box already
//! being printed further out shows as `Ref(…)`. Each struct, enum,
//! `Option`, array and box type gets one function, made once.

use inkwell::IntPredicate;
use inkwell::module::Linkage;
use inkwell::values::{BasicValueEnum, FunctionValue, PointerValue, ValueKind};

use super::types::Types;
use crate::check::Type;
use crate::codegen::copy::mangle;
use crate::codegen::lower::{Lowerer, POSITIONED};
use crate::codegen::value::llvm_type;
use crate::mir::{Shape, Shapes, Ty};

/// What a debug form is built from: the MIR's types and shapes.
pub(super) struct Forms<'a> {
    pub(super) types: &'a Types,
    pub(super) shapes: &'a Shapes,
}

impl Forms<'_> {
    fn ty(&self, ty: &Ty) -> Type {
        (self.types.check(ty)).expect("the gap check found every type")
    }

    /// The debug form of `value`, of type `ty`: a new string, or a constant
    /// one, either way the caller's to let go of.
    pub(super) fn text<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        value: BasicValueEnum<'ctx>,
        ty: &Ty,
    ) -> BasicValueEnum<'ctx> {
        match ty {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool => l.text_of(&self.ty(ty), value),
            Ty::Char => l.call_runtime_value("lugha_rt_char_quote", &[Type::Char], &[value]),
            Ty::Str => l.call_runtime_value("lugha_rt_str_quote", &[Type::String], &[value]),
            Ty::Unit => l.string_literal("()").into(),
            // Which function it is stays hidden, as codegen's shows it.
            Ty::Fun(..) => l.string_literal("<fun>").into(),
            // A handle shows its actor, never its address.
            Ty::Actor(state) => {
                let shown = crate::mir::actor_shown(state);
                l.string_literal(&format!("<actor {shown}>")).into()
            }
            Ty::Task(_) => l.string_literal("<task>").into(),
            Ty::Sender(_) | Ty::Receiver(_) => l.string_literal("<chan>").into(),
            // A `Weak` never shows its box: it may be gone.
            Ty::Weak(_) => l.string_literal("Weak(…)").into(),
            // A C handle shows its type, never its address.
            Ty::Handle(key) => {
                let shown = format!("<{}>", key.rsplit('.').next().unwrap_or(key));
                l.string_literal(&shown).into()
            }
            // A resource shows only what it is.
            Ty::Resource => {
                let shown = format!("<{}>", crate::check::RESOURCE);
                l.string_literal(&shown).into()
            }
            _ => {
                let function = self.function(l, ty);
                let site = (l.builder)
                    .build_call(function, &[value.into()], "debug")
                    .expect(POSITIONED);
                match site.try_as_basic_value() {
                    ValueKind::Basic(text) => text,
                    ValueKind::Instruction(_) => unreachable!("a debug function returns text"),
                }
            }
        }
    }

    /// `ty`'s debug function, made the first time: declared before its
    /// body, so a type holding itself calls it.
    fn function<'ctx>(&self, l: &mut Lowerer<'ctx>, ty: &Ty) -> FunctionValue<'ctx> {
        let whole = self.ty(ty);
        let name = format!("lugha_mir_debug_{}", mangle(&whole));
        if let Some(function) = l.module.get_function(&name) {
            return function;
        }
        let ptr = l.context.ptr_type(Default::default());
        let fn_type = ptr.fn_type(&[llvm_type(l.context, &whole).into()], false);
        let function = l
            .module
            .add_function(&name, fn_type, Some(Linkage::Internal));
        let (block, outer) = (l.builder.get_insert_block(), l.function);
        l.function = Some(function);
        let entry = l.context.append_basic_block(function, "entry");
        l.builder.position_at_end(entry);
        let value = function.get_nth_param(0).expect("one parameter");
        let slot = l.entry_alloca(&whole, "shown");
        l.builder.build_store(slot, value).expect(POSITIONED);
        let text = self.body(l, ty, &whole, slot);
        l.builder.build_return(Some(&text)).expect(POSITIONED);
        l.function = outer;
        if let Some(block) = block {
            l.builder.position_at_end(block);
        }
        function
    }

    /// The text of the value of `ty` in `slot`.
    fn body<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        ty: &Ty,
        whole: &Type,
        slot: PointerValue<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        match ty {
            // Only C knows a union's live field.
            Ty::Struct(_) if l.is_union(whole) => l.string_literal("<union>").into(),
            Ty::Struct(name) => match self.shapes.0.get(name) {
                Some(Shape::Struct {
                    tuple: true,
                    fields,
                    ..
                }) => {
                    let parts = self.fields(l, whole, slot, fields);
                    self.joined(l, "(", parts, ")")
                }
                Some(Shape::Struct { bare, fields, .. }) if fields.is_empty() => {
                    l.string_literal(&format!("{bare} {{}}")).into()
                }
                Some(Shape::Struct { bare, fields, .. }) => {
                    let parts = self.fields(l, whole, slot, fields);
                    let named = (fields.iter().zip(parts))
                        .map(|((field, _), part)| {
                            let label = l.string_literal(&format!("{field}: ")).into();
                            l.concat_owned(label, part)
                        })
                        .collect();
                    self.joined(l, &format!("{bare} {{ "), named, " }")
                }
                _ => unreachable!("the MIR gives every struct it shows a shape"),
            },
            Ty::Enum(name) => {
                let Some(Shape::Enum(variants)) = self.shapes.0.get(name) else {
                    unreachable!("the MIR gives every enum it shows a shape")
                };
                self.variants(l, whole, slot, variants)
            }
            Ty::Option(inner) => {
                let variants = [
                    ("None".to_string(), Vec::new()),
                    ("Some".to_string(), vec![(**inner).clone()]),
                ];
                self.variants(l, whole, slot, &variants)
            }
            Ty::Array(element) => self.array(l, whole, slot, element),
            Ty::Ref(inner) => self.boxed(l, slot, inner),
            Ty::Interface(_) => self.inside(l, whole, slot),
            _ => unreachable!("the gap check leaves no debug form of {ty:?}"),
        }
    }

    /// The interface value in `slot`: the value in its box, in the debug
    /// form of the concrete type whose identity its table has, built from
    /// that type's own shapes.
    fn inside<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        whole: &Type,
        slot: PointerValue<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let pair = (l.builder)
            .build_load(llvm_type(l.context, whole), slot, "pair")
            .expect(POSITIONED);
        let (table, boxed) = l.parts(pair.into_struct_value());
        let identity = l.slot(table, 0);
        let done = l.append("debug.done");
        let mut shown = Vec::new();
        for (concrete, shapes) in &self.types.shown {
            let shapes = shapes.as_ref().expect("the gap check found every shape");
            let ty = self.ty(concrete);
            let same = (l.builder)
                .build_int_compare(IntPredicate::EQ, identity, l.type_id(&ty), "is.type")
                .expect(POSITIONED);
            let (this, next) = (l.append("debug.type"), l.append("debug.next"));
            (l.builder)
                .build_conditional_branch(same, this, next)
                .expect(POSITIONED);
            l.builder.position_at_end(this);
            let value = l.load_element(boxed, &ty);
            let forms = Forms {
                types: self.types,
                shapes,
            };
            let text = forms.text(l, value, concrete);
            shown.push((text, l.builder.get_insert_block().expect(POSITIONED)));
            l.branch(done);
            l.builder.position_at_end(next);
        }
        // A value always has one of the program's tables.
        l.builder.build_unreachable().expect(POSITIONED);
        l.builder.position_at_end(done);
        let ptr = l.context.ptr_type(Default::default());
        let phi = l.builder.build_phi(ptr, "text").expect(POSITIONED);
        for (text, block) in &shown {
            phi.add_incoming(&[(text, *block)]);
        }
        phi.as_basic_value()
    }

    /// Each field's debug form, in order.
    fn fields<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        whole: &Type,
        slot: PointerValue<'ctx>,
        fields: &[(String, Ty)],
    ) -> Vec<BasicValueEnum<'ctx>> {
        let named = (l.context.get_struct_type(&whole.to_string()))
            .expect("structs are declared before bodies");
        (0u32..)
            .zip(fields)
            .map(|(i, (_, ty))| {
                let at = (l.builder)
                    .build_struct_gep(named, slot, i, "field")
                    .expect("the shape's fields are the struct's");
                let value = l.load_element(at, &self.ty(ty));
                self.text(l, value, ty)
            })
            .collect()
    }

    /// `open`, then `parts` joined by `, `, then `close`.
    fn joined<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        open: &str,
        parts: Vec<BasicValueEnum<'ctx>>,
        close: &str,
    ) -> BasicValueEnum<'ctx> {
        let mut text: BasicValueEnum = l.string_literal(open).into();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                let comma = l.string_literal(", ").into();
                text = l.concat_owned(text, comma);
            }
            text = l.concat_owned(text, part);
        }
        let close = l.string_literal(close).into();
        l.concat_owned(text, close)
    }

    /// The variant the enum in `slot` holds: its name, then its payloads'
    /// forms in brackets.
    fn variants<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        whole: &Type,
        slot: PointerValue<'ctx>,
        variants: &[(String, Vec<Ty>)],
    ) -> BasicValueEnum<'ctx> {
        let tag = l.tag(whole, slot);
        let start = l.builder.get_insert_block().expect(POSITIONED);
        let done = l.append("debug.done");
        let mut cases = Vec::new();
        let mut shown = Vec::new();
        for (variant, types) in variants {
            let block = l.append(&format!("debug.{variant}"));
            let (index, payloads) = l.variant(whole, variant);
            cases.push((tag.get_type().const_int(u64::from(index), false), block));
            l.builder.position_at_end(block);
            let text = if types.is_empty() {
                l.string_literal(variant).into()
            } else {
                let parts = (0u32..)
                    .zip(types)
                    .map(|(i, ty)| {
                        let payload = &payloads[i as usize];
                        let at = l.payload_address(whole, slot, &payloads, i);
                        let at = match l.indirect(whole, payload) {
                            false => at,
                            true => {
                                let ptr = l.context.ptr_type(Default::default());
                                let boxed = l.builder.build_load(ptr, at, "boxed");
                                boxed.expect(POSITIONED).into_pointer_value()
                            }
                        };
                        let value = l.load_element(at, payload);
                        self.text(l, value, ty)
                    })
                    .collect();
                self.joined(l, &format!("{variant}("), parts, ")")
            };
            shown.push((text, l.builder.get_insert_block().expect(POSITIONED)));
            l.branch(done);
        }
        // A tag no variant has can't be.
        let unknown = l.append("debug.unknown");
        l.builder.position_at_end(unknown);
        l.builder.build_unreachable().expect(POSITIONED);
        l.builder.position_at_end(start);
        (l.builder)
            .build_switch(tag, unknown, &cases)
            .expect(POSITIONED);
        l.builder.position_at_end(done);
        let ptr = l.context.ptr_type(Default::default());
        let phi = l.builder.build_phi(ptr, "text").expect(POSITIONED);
        for (text, block) in &shown {
            phi.add_incoming(&[(text, *block)]);
        }
        phi.as_basic_value()
    }

    /// `[a, b]`: each element's form, joined by `, `.
    fn array<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        whole: &Type,
        slot: PointerValue<'ctx>,
        element: &Ty,
    ) -> BasicValueEnum<'ctx> {
        let ptr = l.context.ptr_type(Default::default());
        let array = (l.builder)
            .build_load(ptr, slot, "array")
            .expect(POSITIONED)
            .into_pointer_value();
        let len = l.length(array);
        let item = crate::codegen::heap::element_of(whole);
        let size = l.element_size(&item);
        let text = l.entry_alloca(&Type::String, "text");
        let open = l.string_literal("[");
        l.builder.build_store(text, open).expect(POSITIONED);
        l.count_loop(len, |l, i| {
            let first = (l.builder)
                .build_int_compare(IntPredicate::EQ, i, i.get_type().const_zero(), "first")
                .expect(POSITIONED);
            let (none, comma) = (l.string_literal(""), l.string_literal(", "));
            let sep = (l.builder)
                .build_select(first, none, comma, "sep")
                .expect(POSITIONED);
            let so_far = l.builder.build_load(ptr, text, "so.far").expect(POSITIONED);
            let so_far = l.concat_owned(so_far, sep);
            let value = l.load_element(l.element_address(array, i, size), &item);
            let part = self.text(l, value, element);
            let so_far = l.concat_owned(so_far, part);
            l.builder.build_store(text, so_far).expect(POSITIONED);
            Ok(())
        })
        .expect("showing elements can't fail");
        let so_far = l.builder.build_load(ptr, text, "so.far").expect(POSITIONED);
        let close = l.string_literal("]").into();
        l.concat_owned(so_far, close)
    }

    /// `Ref(<contents>)`, or `Ref(…)` for a box already being printed
    /// further out (a cycle): the runtime keeps the stack of boxes being
    /// printed, as for codegen's.
    fn boxed<'ctx>(
        &self,
        l: &mut Lowerer<'ctx>,
        slot: PointerValue<'ctx>,
        inner: &Ty,
    ) -> BasicValueEnum<'ctx> {
        let ptr = l.context.ptr_type(Default::default());
        let box_ptr = (l.builder)
            .build_load(ptr, slot, "box")
            .expect(POSITIONED)
            .into_pointer_value();
        let entered = l
            .rt(
                "lugha_rt_show_enter",
                &[Type::String],
                Some(Type::I32),
                &[box_ptr.into()],
            )
            .expect("returns whether the box is new")
            .into_int_value();
        let fresh = (l.builder)
            .build_int_compare(
                IntPredicate::NE,
                entered,
                entered.get_type().const_zero(),
                "fresh",
            )
            .expect(POSITIONED);
        let (show, cut, done) = (
            l.append("box.show"),
            l.append("box.cut"),
            l.append("box.done"),
        );
        (l.builder)
            .build_conditional_branch(fresh, show, cut)
            .expect(POSITIONED);
        l.builder.position_at_end(show);
        let contents = l.load_element(box_ptr, &self.ty(inner));
        let part = self.text(l, contents, inner);
        let text = self.joined(l, "Ref(", vec![part], ")");
        l.rt("lugha_rt_show_leave", &[], None, &[]);
        let shown = l.builder.get_insert_block().expect(POSITIONED);
        l.branch(done);
        l.builder.position_at_end(cut);
        let short: BasicValueEnum = l.string_literal("Ref(…)").into();
        l.branch(done);
        l.builder.position_at_end(done);
        let phi = l.builder.build_phi(ptr, "text").expect(POSITIONED);
        phi.add_incoming(&[(&text, shown), (&short, cut)]);
        phi.as_basic_value()
    }
}
