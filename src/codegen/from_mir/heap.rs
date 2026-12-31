//! Arrays and boxes from the MIR, through codegen's own layouts: array
//! literals, `[v; n]`, `len`, `push`, `pop`, `clear`, `swap`, `Ref.new`,
//! `get` and `set`, and `release … except` done as one step at a box.

use inkwell::IntPredicate;
use inkwell::types::{BasicTypeEnum, StructType};
use inkwell::values::{BasicValueEnum, PointerValue};

use super::body::Emitter;
use super::places::Mode;
use crate::check::Type;
use crate::codegen::heap::element_of;
use crate::codegen::lower::POSITIONED;
use crate::codegen::rc::RcOp;
use crate::codegen::value::llvm_type;
use crate::mir::{Local, Operand, Place, Projection, Ty};

impl<'ctx> Emitter<'_, 'ctx> {
    /// `[a, b, c]`: each part moves into its element, holder and all.
    pub(super) fn array(&mut self, parts: &[Operand], ty: &Type) -> BasicValueEnum<'ctx> {
        let element = element_of(ty);
        let i64_type = self.l.context.i64_type();
        let len = i64_type.const_int(parts.len() as u64, false);
        let array = self.l.new_array(len, &element);
        let size = self.l.element_size(&element);
        for (i, part) in parts.iter().enumerate() {
            let value = self.operand(part);
            let at = (self.l).element_address(array, i64_type.const_int(i as u64, false), size);
            self.l.store_element(at, &element, value);
        }
        array.into()
    }

    /// `[value; count]`: each element a holder of `value`, which keeps its
    /// own; a negative count panics at offset `at`.
    pub(super) fn repeat(
        &mut self,
        value: &Operand,
        (count, at): (&Operand, usize),
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let element = element_of(ty);
        let value = self.operand(value);
        let count = self.operand(count).into_int_value();
        let zero = self.l.context.i64_type().const_zero();
        let negative = (self.l.builder)
            .build_int_compare(IntPredicate::SLT, count, zero, "negative")
            .expect(POSITIONED);
        self.l.panic_if(negative, "negative array length", at);
        let array = self.l.new_array(count, &element);
        let size = self.l.element_size(&element);
        self.l
            .count_loop(count, |l, i| {
                l.rc_retain(value, &element);
                let at = l.element_address(array, i, size);
                l.store_element(at, &element, value);
                Ok(())
            })
            .expect("filling an array can't fail");
        array.into()
    }

    /// The length of the array or string at `place`.
    pub(super) fn len(&mut self, place: &Place) -> BasicValueEnum<'ctx> {
        if let Type::View(..) = self.place_type(place) {
            let (at, _, _) = self.address(place);
            return self.view_len(at);
        }
        let object = self.load(place).into_pointer_value();
        self.l.length(object).into()
    }

    /// `xs.pop()`: the array made the writer's own, its last element moved
    /// out as `Some`, or `None`.
    pub(super) fn pop(
        &mut self,
        place: &Place,
        boxed: bool,
        written: usize,
    ) -> BasicValueEnum<'ctx> {
        let (at, ty) = self.own_array(place, written);
        let element = element_of(&ty);
        let option = Type::Option(Box::new(element.clone()));
        assert_eq!(
            boxed,
            self.l.indirect(&option, &element),
            "the MIR boxes `Some`'s slot exactly where codegen does"
        );
        self.l.pop(at, &element)
    }

    /// `xs.push(v)`: `v` first, then the array made the writer's own.
    pub(super) fn push(&mut self, place: &Place, value: &Operand, written: usize) {
        let value = self.operand(value);
        let (at, ty) = self.own_array(place, written);
        self.l.push(at, &element_of(&ty), value);
    }

    /// Where the array `place` holds is, made the writer's own: every
    /// array on the way to it, then it. A copy is reported at `written`.
    fn own_array(&mut self, place: &Place, written: usize) -> (PointerValue<'ctx>, Type) {
        let (at, ty, _) = self.address_for(place, Mode::Write);
        self.l.own(at, &ty, written);
        (at, ty)
    }

    /// `xs.clear()`: the array made the writer's own lets go of every
    /// element.
    pub(super) fn clear(&mut self, place: &Place, written: usize) {
        let (at, ty, _) = self.address_for(place, Mode::Write);
        let element = element_of(&ty);
        let array = self.l.own(at, &ty, written);
        if self.l.counted(&element) {
            let len = self.l.length(array);
            let size = self.l.element_size(&element);
            self.l
                .count_loop(len, |l, i| {
                    let at = l.element_address(array, i, size);
                    l.rc_value_at(at, &element, RcOp::Release);
                    Ok(())
                })
                .expect("releasing elements can't fail");
        }
        let zero = self.l.context.i64_type().const_zero();
        self.l.builder.build_store(array, zero).expect(POSITIONED);
    }

    /// `swap(a, b)`: both places made the writer's own, then their values
    /// exchanged; nothing is counted.
    pub(super) fn swap(&mut self, a: &Place, b: &Place) {
        let (at_a, ty, inside_a) = self.address_for(a, Mode::Write);
        let (at_b, _, inside_b) = self.address_for(b, Mode::Write);
        let first = self.read_at(at_a, &ty, inside_a);
        let second = self.read_at(at_b, &ty, inside_b);
        self.write_at(at_a, &ty, inside_a, second);
        self.write_at(at_b, &ty, inside_b, first);
    }

    fn read_at(&self, at: PointerValue<'ctx>, ty: &Type, inside: bool) -> BasicValueEnum<'ctx> {
        if inside {
            return self.l.load_element(at, ty);
        }
        let llvm = crate::codegen::value::llvm_type(self.l.context, ty);
        (self.l.builder)
            .build_load(llvm, at, "swap")
            .expect(POSITIONED)
    }

    fn write_at(&self, at: PointerValue<'ctx>, ty: &Type, inside: bool, v: BasicValueEnum<'ctx>) {
        if inside {
            self.l.store_element(at, ty, v);
        } else {
            self.l.builder.build_store(at, v).expect(POSITIONED);
        }
    }

    /// `Ref.new(v)`, written at `at`: a new box holding `v`, holder and
    /// all, laid out and visited as codegen's, so the cycle collector sees
    /// it and a report of cycles names where it was made.
    pub(super) fn ref_new(
        &mut self,
        value: &Operand,
        at: usize,
        ty: &Type,
    ) -> BasicValueEnum<'ctx> {
        let Type::Ref(inner) = ty else {
            unreachable!("`Ref.new` makes a `Ref`")
        };
        let value = self.operand(value);
        let size = (self.l.context.i64_type()).const_int(self.l.box_size(inner), false);
        let drop = self.l.rc_ref_box_drop(inner);
        let box_ptr = if self.l.cycle_prone(inner) {
            self.l.new_cell(size, drop, at)
        } else {
            self.l.new_object(size, drop, "box")
        };
        self.l.store_element(box_ptr, inner, value);
        box_ptr.into()
    }

    /// `r.get()`: a copy of what the box holds, with a holder of its own.
    pub(super) fn ref_get(&mut self, r: &Operand) -> BasicValueEnum<'ctx> {
        let Type::Ref(inner) = self.operand_type(r) else {
            unreachable!("`get` reads a `Ref`")
        };
        let box_ptr = self.operand(r).into_pointer_value();
        self.l.ref_contents(box_ptr, &inner)
    }

    /// `r.set(v)`: the box at `place` lets go of what it held and gets `v`,
    /// holder and all. The box is shared, never copied.
    pub(super) fn ref_set(&mut self, place: &Place, value: &Operand) {
        let value = self.operand(value);
        let Type::Ref(inner) = self.place_type(place) else {
            unreachable!("`set` writes a `Ref`")
        };
        let box_ptr = self.load(place).into_pointer_value();
        self.l.rc_value_at(box_ptr, &inner, RcOp::Release);
        self.l.store_element(box_ptr, &inner, value);
    }

    /// `release l except p`: `retain p`, then `release l`, as one step. A
    /// part in the box a payload of `l` lives in, held by nothing else,
    /// moves out uncounted and the box's shell is freed; otherwise, or for
    /// any other place, the two steps.
    pub(super) fn release_except(&mut self, local: Local, place: &Place) {
        let whole = Place::local(local);
        let [
            Projection::Payload {
                variant,
                index,
                boxed: true,
            },
        ] = &place.projection[..]
        else {
            self.count(place, RcOp::Retain);
            self.count(&whole, RcOp::Release);
            return;
        };
        let ty = self.tys[local.0 as usize].clone();
        let (_, payloads) = self.l.variant(&ty, variant);
        let slot = self.slots[local.0 as usize];
        let at = self.l.payload_address(&ty, slot, &payloads, *index);
        let ptr = self.l.context.ptr_type(Default::default());
        let box_ptr = (self.l.builder)
            .build_load(ptr, at, "boxed")
            .expect(POSITIONED)
            .into_pointer_value();
        let shared = self.l.rc_shared(box_ptr);
        let (alone, held, done) = (
            self.l.append("except.alone"),
            self.l.append("except.held"),
            self.l.append("except.done"),
        );
        (self.l.builder)
            .build_conditional_branch(shared, held, alone)
            .expect(POSITIONED);
        self.l.builder.position_at_end(held);
        self.count(place, RcOp::Retain);
        self.count(&whole, RcOp::Release);
        self.l.branch(done);
        self.l.builder.position_at_end(alone);
        // The variant's other payloads go as `release l` lets them go.
        for (j, payload) in payloads.iter().enumerate() {
            let j = u32::try_from(j).expect("payload count fits in u32");
            if j == *index || !self.l.counted(payload) {
                continue;
            }
            let at = self.l.payload_address(&ty, slot, &payloads, j);
            if self.l.indirect(&ty, payload) {
                let other = (self.l.builder)
                    .build_load(ptr, at, "boxed")
                    .expect(POSITIONED)
                    .into_pointer_value();
                self.l.rc_pointer(other, false);
            } else {
                self.l.rc_value_at(at, payload, RcOp::Release);
            }
        }
        // Freed without its drop: the part it held moved out uncounted.
        let none = ptr.const_null();
        self.l.rt(
            "lugha_rt_rc_set_drop",
            &[Type::String, Type::String],
            None,
            &[box_ptr.into(), none.into()],
        );
        self.l.rc_pointer(box_ptr, false);
        self.l.branch(done);
        self.l.builder.position_at_end(done);
    }

    /// `xs + ys` on arrays of type `ty`: a new array of `a`'s elements then
    /// `b`'s, each held once more; neither array is let go of.
    pub(super) fn join(&mut self, a: &Operand, b: &Operand, ty: &Type) -> BasicValueEnum<'ctx> {
        let item = element_of(ty);
        let (x, y) = (self.operand(a), self.operand(b));
        let (x, y) = (x.into_pointer_value(), y.into_pointer_value());
        let (lx, ly) = (self.l.length(x), self.l.length(y));
        let len = (self.l.builder)
            .build_int_add(lx, ly, "joined.len")
            .expect(POSITIONED);
        let joined = self.l.new_array(len, &item);
        let size = self.l.element_size(&item);
        let zero = lx.get_type().const_zero();
        for (from, count, start) in [(x, lx, zero), (y, ly, lx)] {
            self.l
                .count_loop(count, |l, i| {
                    let value = l.load_element(l.element_address(from, i, size), &item);
                    l.rc_value(value, &item, RcOp::Retain);
                    let at = l.builder.build_int_add(i, start, "at").expect(POSITIONED);
                    l.store_element(l.element_address(joined, at, size), &item, value);
                    Ok(())
                })
                .expect("copying elements can't fail");
        }
        joined.into()
    }

    /// A closure's environment: one counted object holding `parts`, the
    /// captures, in order, with codegen's drop function, which lets go of
    /// them; null when there are none, as codegen's is.
    pub(super) fn env(
        &mut self,
        fields: &[(String, Ty)],
        parts: &[Operand],
    ) -> BasicValueEnum<'ctx> {
        let ptr = self.l.context.ptr_type(Default::default());
        if parts.is_empty() {
            return ptr.const_null().into();
        }
        let types: Vec<Type> = (fields.iter())
            .map(|(_, ty)| {
                self.types
                    .check(ty)
                    .expect("the gap check found every type")
            })
            .collect();
        let layout = self.env_layout(&types);
        let size = layout.size_of().expect("an environment is sized");
        let drop = self.l.rc_env_drop(layout, &types, false);
        let env = self.l.new_object(size, drop, "env");
        for (index, part) in (0u32..).zip(parts) {
            let value = self.operand(part);
            let at = (self.l.builder)
                .build_struct_gep(layout, env, index, "capture")
                .expect("a field per capture");
            self.l.builder.build_store(at, value).expect(POSITIONED);
        }
        env.into()
    }

    /// The struct an environment of captures of `types` is: one field
    /// each, as codegen lays it out.
    pub(super) fn env_layout(&self, types: &[Type]) -> StructType<'ctx> {
        let fields: Vec<BasicTypeEnum> = (types.iter())
            .map(|ty| llvm_type(self.l.context, ty))
            .collect();
        self.l.context.struct_type(&fields, false)
    }
}
