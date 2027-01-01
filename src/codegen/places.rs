//! A MIR body's places in LLVM: addresses in the locals' slots, through
//! fields, payloads (a boxed one through its box) and array elements
//! (bounds checked). A place written through makes each array on its way
//! the writer's own first, as the MIR means: copy-on-write, unless a loop
//! it is in made the array unique beforehand.

use inkwell::values::{BasicValueEnum, PointerValue};

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::heap::element_of;
use crate::codegen::lower::POSITIONED;
use crate::codegen::value::llvm_type;
use crate::mir::{BlockId, Hoist, Place, Projection};

/// Where a place's code reaches it from.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    /// Read: nothing is copied.
    Read,
    /// Written through: each array on the way is made the writer's own.
    Write,
}

impl<'ctx> Emitter<'_, 'ctx> {
    /// The address `place` names, its type, and whether it is inside a
    /// local (held in memory's form, `bool` as a byte) or a whole one.
    pub(super) fn address(&mut self, place: &Place) -> (PointerValue<'ctx>, Type, bool) {
        let (at, ty, inside) = self.address_for(place, Mode::Read);
        // An `Option` of a handle is a nullable pointer in memory: it is
        // read from a copy in its own form.
        if inside && crate::codegen::externs::is_option_handle(&ty) {
            return (self.lugha_form(at, &ty), ty, false);
        }
        (at, ty, inside)
    }

    /// A copy of the `ty` held in memory at `at`, in its own form.
    fn lugha_form(&mut self, at: PointerValue<'ctx>, ty: &Type) -> PointerValue<'ctx> {
        let value = self.l.load_element(at, ty);
        let copy = self.l.entry_alloca(ty, "option");
        self.l.builder.build_store(copy, value).expect(POSITIONED);
        copy
    }

    /// [`Self::address`], reached for `mode`.
    pub(super) fn address_for(
        &mut self,
        place: &Place,
        mode: Mode,
    ) -> (PointerValue<'ctx>, Type, bool) {
        let local = place.local.0 as usize;
        let (mut at, mut ty) = (self.slots[local], self.tys[local].clone());
        for (n, step) in place.projection.iter().enumerate() {
            // An `Option` of a handle is a nullable pointer in memory:
            // its payload is read from a copy in its own form.
            if n > 0
                && matches!(step, Projection::Payload { .. })
                && crate::codegen::externs::is_option_handle(&ty)
            {
                at = self.lugha_form(at, &ty);
            }
            (at, ty) = match step {
                // A union's field is its bytes, from the start.
                Projection::Field { index, .. } if self.l.is_union(&ty) => (
                    at,
                    self.l.structs[&ty.to_string()][*index as usize].1.clone(),
                ),
                Projection::Field { index, .. } => {
                    let named = self.struct_type(&ty);
                    let field = self.l.structs[&ty.to_string()][*index as usize].1.clone();
                    let at = (self.l.builder)
                        .build_struct_gep(named, at, *index, "field")
                        .expect("the MIR's field index is the struct's");
                    (at, field)
                }
                // A closure body's capture: a field of the environment its
                // first parameter points to.
                Projection::Capture { index, .. } => {
                    let ptr = self.l.context.ptr_type(Default::default());
                    let env = (self.l.builder)
                        .build_load(ptr, at, "env")
                        .expect(POSITIONED)
                        .into_pointer_value();
                    let layout = self.env_layout(&self.captures);
                    let at = (self.l.builder)
                        .build_struct_gep(layout, env, *index, "capture")
                        .expect("the MIR's capture index is the environment's");
                    (at, self.captures[*index as usize].clone())
                }
                Projection::Payload { variant, index, .. } => {
                    let (_, payloads) = self.l.variant(&ty, variant);
                    let payload = payloads[*index as usize].clone();
                    let slot = self.l.payload_address(&ty, at, &payloads, *index);
                    if !self.l.indirect(&ty, &payload) {
                        (slot, payload)
                    } else {
                        // The slot holds the box the payload lives in; the
                        // gap check leaves no write through one.
                        let ptr = self.l.context.ptr_type(Default::default());
                        let boxed = (self.l.builder)
                            .build_load(ptr, slot, "boxed")
                            .expect(POSITIONED)
                            .into_pointer_value();
                        (boxed, payload)
                    }
                }
                // The value an interface value's box holds, as the type a
                // `holds` test chose. A write makes the box the writer's
                // own first, copied through its table when shared.
                Projection::Inside(inside) => {
                    let pair_ty = llvm_type(self.l.context, &ty);
                    let pair = (self.l.builder)
                        .build_load(pair_ty, at, "pair")
                        .expect(POSITIONED)
                        .into_struct_value();
                    let pair = match mode {
                        Mode::Write => self.l.rc_own_box(pair, (at, &ty, false), 0),
                        Mode::Read => pair,
                    };
                    let (_, boxed) = self.l.parts(pair);
                    let inside = self.types.check(inside);
                    (boxed, inside.expect("the gap check found every type"))
                }
                // An element of C's memory, which nothing shares.
                Projection::Index(i, open, _) if matches!(ty, Type::View(..)) => {
                    let index = self.index(*i);
                    self.view_element(at, &ty, index, *open)
                }
                Projection::Index(i, open, _) if ty == Type::String => {
                    // A string's byte, the last step: strings are never
                    // written, so nothing is copied.
                    let ptr = self.l.context.ptr_type(Default::default());
                    let text = (self.l.builder)
                        .build_load(ptr, at, "text")
                        .expect(POSITIONED)
                        .into_pointer_value();
                    let index = self.index(*i);
                    let len = self.l.length(text);
                    self.l.bounds_check(len, index, *open);
                    (self.l.byte_address(text, index), Type::U8)
                }
                Projection::Index(i, open, start) => {
                    let element = element_of(&ty);
                    let array = match mode {
                        // A copy is reported where the indexed array starts.
                        Mode::Write
                            if !(self.owned.iter()).any(|p| {
                                let here = Place {
                                    local: place.local,
                                    projection: place.projection[..n].to_vec(),
                                };
                                crate::mir::same_array(p, &here)
                            }) =>
                        {
                            self.l.own(at, &ty, *start)
                        }
                        Mode::Write => {
                            let ptr = self.l.context.ptr_type(Default::default());
                            (self.l.builder)
                                .build_load(ptr, at, "array")
                                .expect(POSITIONED)
                                .into_pointer_value()
                        }
                        Mode::Read => {
                            let ptr = self.l.context.ptr_type(Default::default());
                            (self.l.builder)
                                .build_load(ptr, at, "array")
                                .expect(POSITIONED)
                                .into_pointer_value()
                        }
                    };
                    let index = self.index(*i);
                    let len = self.l.length(array);
                    self.l.bounds_check(len, index, *open);
                    let size = self.l.element_size(&element);
                    (self.l.element_address(array, index, size), element)
                }
            };
        }
        (at, ty, !place.projection.is_empty())
    }

    /// The index local `i` holds.
    /// Loaded at its own type and widened by its sign, as codegen's are.
    fn index(&self, i: crate::mir::Local) -> inkwell::values::IntValue<'ctx> {
        let ty = &self.tys[i.0 as usize];
        let index = (self.l.builder)
            .build_load(
                llvm_type(self.l.context, ty),
                self.slots[i.0 as usize],
                "index",
            )
            .expect(POSITIONED)
            .into_int_value();
        self.l.widen_index(index, ty)
    }

    /// The LLVM struct type of struct or enum `ty`, declared up front.
    pub(super) fn struct_type(&self, ty: &Type) -> inkwell::types::StructType<'ctx> {
        self.l
            .context
            .get_struct_type(&ty.to_string())
            .expect("structs and enums are declared before bodies")
    }

    /// What `place` holds.
    pub(super) fn load(&mut self, place: &Place) -> BasicValueEnum<'ctx> {
        let (at, ty, inside) = self.address(place);
        if inside {
            return self.l.load_element(at, &ty);
        }
        (self.l.builder)
            .build_load(llvm_type(self.l.context, &ty), at, "load")
            .expect(POSITIONED)
    }

    /// Writes `value` into `place`, each array on the way made the
    /// writer's own first.
    pub(super) fn store(&mut self, place: &Place, value: BasicValueEnum<'ctx>) {
        let (at, ty, inside) = self.address_for(place, Mode::Write);
        // An element of C's memory one C's integer can't hold panics.
        let value = match (&ty, place.projection.last()) {
            (Type::CInt(_), Some(Projection::Index(_, open, _))) => {
                self.l
                    .c_int_out(value, &ty, crate::span::Span::new(*open, *open))
            }
            _ => value,
        };
        if inside {
            self.l.store_element(at, &ty, value);
        } else {
            self.l.builder.build_store(at, value).expect(POSITIONED);
        }
    }

    /// The type of what `place` holds.
    pub(super) fn place_type(&mut self, place: &Place) -> Type {
        let mut ty = self.tys[place.local.0 as usize].clone();
        for step in &place.projection {
            ty = match step {
                // C's own integer reads as the `i64`/`u64` Lugha sees.
                Projection::Field { index, .. } => crate::codegen::c_ints::lugha_view(
                    &self.l.structs[&ty.to_string()][*index as usize].1,
                ),
                Projection::Capture { index, .. } => self.captures[*index as usize].clone(),
                Projection::Inside(inside) => {
                    (self.types.check(inside)).expect("the gap check found every type")
                }
                Projection::Payload { variant, index, .. } => {
                    self.l.variant(&ty, variant).1[*index as usize].clone()
                }
                Projection::Index(..) if ty == Type::String => Type::U8,
                Projection::Index(..) if let Type::View(_, element) = &ty => {
                    crate::codegen::c_ints::lugha_view(element)
                }
                Projection::Index(..) => element_of(&ty),
            };
        }
        ty
    }

    /// Enters block `here`: writes through each array a loop it is in
    /// made unique beforehand skip the test.
    pub(super) fn enter_hoists(&mut self, hoists: &[Hoist], here: BlockId) {
        self.owned = (hoists.iter())
            .filter(|h| h.blocks.contains(&here))
            .map(|h| h.place.clone())
            .collect();
    }

    /// At the end of block `here`, makes unique each array of the loop it
    /// enters, once: a one-level copy of a shared one.
    pub(super) fn own_before(&mut self, hoists: &[Hoist], here: BlockId) {
        for hoist in hoists.iter().filter(|h| h.before == here) {
            let after = self.in_bounds(&hoist.place);
            // Each array on the way made unique too: the loop writes them.
            let (slot, ty, _) = self.address_for(&hoist.place, Mode::Write);
            self.l.own_labelled(slot, &ty, ("hoist", hoist.at));
            if let Some(after) = after {
                self.l
                    .builder
                    .build_unconditional_branch(after)
                    .expect(POSITIONED);
                self.l.builder.position_at_end(after);
            }
        }
    }

    /// For an array inside others (`grid[i]`), goes on only when each
    /// index is in bounds, giving the block where the rest goes on;
    /// otherwise nothing is made unique, and the loop's own write panics
    /// at the index as it would have. A loop that never runs panics at
    /// none.
    fn in_bounds(&mut self, place: &Place) -> Option<inkwell::basic_block::BasicBlock<'ctx>> {
        let function = self.l.function.expect("inside a body's function");
        let mut after = None;
        for (n, step) in place.projection.iter().enumerate() {
            let Projection::Index(i, _, _) = step else {
                continue;
            };
            let after = *after
                .get_or_insert_with(|| self.l.context.append_basic_block(function, "hoist.skip"));
            let outer = Place {
                local: place.local,
                projection: place.projection[..n].to_vec(),
            };
            let array = self.load(&outer).into_pointer_value();
            let len = self.l.length(array);
            let index = self.index(*i);
            // Unsigned: a negative index is out of bounds too.
            let ok = (self.l.builder)
                .build_int_compare(inkwell::IntPredicate::ULT, index, len, "in_bounds")
                .expect(POSITIONED);
            let next = self.l.context.append_basic_block(function, "hoist.in");
            (self.l.builder)
                .build_conditional_branch(ok, next, after)
                .expect(POSITIONED);
            self.l.builder.position_at_end(next);
        }
        after
    }
}
