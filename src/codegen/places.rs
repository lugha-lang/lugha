//! Places written to, with copy-on-write arrays: a write reaches its target through the slot of every array on the
//! way, making each unique (`own`) just before the write.
//!
//! A write happens in two phases. `place_plan` evaluates the place's index
//! operands, root outward, and bounds-checks them, before the value
//! written is evaluated.
//! `place_commit` then walks the place again with those indexes, owning
//! each array, and gives the target's address. Statements that evaluate
//! values between the two (assignment, `push`, a `mut self` call's
//! arguments) commit after them, so a value that shares the target's array
//! (`xs[0] = { c = xs; 1 }`) is never written through.

use inkwell::values::{IntValue, PointerValue};

use super::CodegenError;
use super::heap::element_of;
use super::lower::{Lowerer, POSITIONED};
use super::value::llvm_type;
use crate::ast::{Expr, ExprKind};
use crate::check::Type;

/// A place's index values, root outward, evaluated and bounds-checked.
pub(super) type Plan<'ctx> = Vec<IntValue<'ctx>>;

/// A `for x of mut xs` variable: it names element `counter` of the
/// array at `place`, re-reached through `place` on every use, so a copy of
/// the array made in the loop's body is never written through.
#[derive(Debug, Clone)]
pub(super) struct Alias<'ctx> {
    pub place: Expr,
    pub plan: Plan<'ctx>,
    pub counter: PointerValue<'ctx>,
    pub element: Type,
}

impl<'ctx> Lowerer<'ctx> {
    /// Evaluates `place`'s index operands in order and bounds-checks each
    /// against its array as it is now.
    pub(super) fn place_plan(&mut self, place: &Expr) -> Result<Plan<'ctx>, CodegenError> {
        match &place.kind {
            ExprKind::Name(_) => Ok(Vec::new()),
            ExprKind::Field(base, _) => self.place_plan(base),
            // A map's entry: its slot in the map's values, found now (a
            // missing key panics at the `[`), so the write lands in place.
            ExprKind::Index(base, open, index) if self.is_map(base) => {
                let mut plan = self.place_plan(base)?;
                let map = self.place_read(base, &plan);
                let slot = self.map_slot(place, (base, map), index, open.start)?;
                plan.push(slot);
                Ok(plan)
            }
            ExprKind::Index(base, open, index) => {
                let mut plan = self.place_plan(base)?;
                let (slot, _, _) = self.walk(base, &plan, &mut 0, false);
                let array = self.load_pointer(slot);
                let index_ty = self.ty(index);
                let i = self.get(index, &index_ty)?.into_int_value();
                let i = self.widen_index(i, &index_ty);
                let len = self.length(array);
                self.bounds_check(len, i, open.start);
                plan.push(i);
                Ok(plan)
            }
            _ => unreachable!("checked: E0502 rejects other places"),
        }
    }

    /// The address, type and element-ness of `place` with the indexes of
    /// `plan`, every array on the way made unique.
    /// The address of `place`, a `mut` argument, ready for the callee to
    /// change: arrays on the way made unique, as for an assignment.
    pub(super) fn mut_place(
        &mut self,
        place: &Expr,
    ) -> Result<inkwell::values::PointerValue<'ctx>, CodegenError> {
        let plan = self.place_plan(place)?;
        Ok(self.place_commit(place, &plan).0)
    }

    pub(super) fn place_commit(
        &mut self,
        place: &Expr,
        plan: &Plan<'ctx>,
    ) -> (PointerValue<'ctx>, Type, bool) {
        self.walk(place, plan, &mut 0, true)
    }

    /// The address of `place` from its root, taking indexes from `plan` in
    /// order; with `own`, each array is made unique before it is indexed.
    fn walk(
        &mut self,
        place: &Expr,
        plan: &Plan<'ctx>,
        next: &mut usize,
        own: bool,
    ) -> (PointerValue<'ctx>, Type, bool) {
        match &place.kind {
            ExprKind::Name(name) => {
                let local = self.scopes.lookup(name);
                (self.local_address(local.ptr, own), local.ty, false)
            }
            ExprKind::Field(base, field) => {
                let (base_address, base_ty, _) = self.walk(base, plan, next, own);
                let (index, field_ty) = self.field_index(&base_ty, &field.name);
                // Every field of a union is at its start.
                if self.is_union(&base_ty) {
                    return (base_address, field_ty, true);
                }
                let llvm = llvm_type(self.context, &base_ty).into_struct_type();
                let address = self
                    .builder
                    .build_struct_gep(llvm, base_address, index, &field.name)
                    .expect("checked: the field exists");
                (address, field_ty, true)
            }
            ExprKind::Index(base, _, _) if self.is_map(base) => {
                let (map, map_ty, _) = self.walk(base, plan, next, own);
                let (field, values_ty) = self.field_index(&map_ty, "$vals");
                let llvm = llvm_type(self.context, &map_ty).into_struct_type();
                let slot = self
                    .builder
                    .build_struct_gep(llvm, map, field, "values")
                    .expect("a map has its values");
                let values = if own {
                    self.own_place(slot, place, &values_ty)
                } else {
                    self.load_pointer(slot)
                };
                let i = plan[*next];
                *next += 1;
                let element = element_of(&values_ty);
                let address = self.element_address(values, i, self.element_size(&element));
                (address, element, true)
            }
            ExprKind::Index(base, _, _) => {
                let (slot, base_ty, _) = self.walk(base, plan, next, own);
                let array = if own {
                    self.own_place(slot, base, &base_ty)
                } else {
                    self.load_pointer(slot)
                };
                let i = plan[*next];
                *next += 1;
                let element = element_of(&base_ty);
                let address = self.element_address(array, i, self.element_size(&element));
                (address, element, true)
            }
            _ => unreachable!("checked: E0502 rejects other places"),
        }
    }

    /// Where local `ptr` is: itself, or for a `for … of mut` variable the
    /// element it names, reached afresh (with `own`, for writing).
    pub(super) fn local_address(
        &mut self,
        ptr: PointerValue<'ctx>,
        own: bool,
    ) -> PointerValue<'ctx> {
        let Some(alias) = self.aliases.get(&ptr).cloned() else {
            return ptr;
        };
        let (slot, array_ty, _) = self.walk(&alias.place, &alias.plan, &mut 0, own);
        let array = if own {
            self.own_place(slot, &alias.place, &array_ty)
        } else {
            self.load_pointer(slot)
        };
        let i64_type = self.context.i64_type();
        let k = self
            .builder
            .build_load(i64_type, alias.counter, "k")
            .expect(POSITIONED)
            .into_int_value();
        self.element_address(array, k, self.element_size(&alias.element))
    }

    /// The current value of `place` with the indexes of `plan`, owning nothing.
    pub(super) fn place_read(
        &mut self,
        place: &Expr,
        plan: &Plan<'ctx>,
    ) -> inkwell::values::BasicValueEnum<'ctx> {
        let (address, ty, element) = self.walk(place, plan, &mut 0, false);
        if element {
            self.load_element(address, &ty)
        } else {
            let llvm = llvm_type(self.context, &ty);
            self.builder
                .build_load(llvm, address, "current")
                .expect(POSITIONED)
        }
    }

    /// The array in `slot`, which holds the array at `path`, made unique:
    /// by `own`, unless an enclosing loop already did (`codegen::hoist`).
    pub(super) fn own_place(
        &mut self,
        slot: PointerValue<'ctx>,
        path: &Expr,
        ty: &Type,
    ) -> PointerValue<'ctx> {
        if self.hoisted(path) {
            self.load_pointer(slot)
        } else {
            self.own(slot, ty, path.span.start)
        }
    }

    /// The pointer stored at `slot`.
    pub(super) fn load_pointer(&self, slot: PointerValue<'ctx>) -> PointerValue<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        self.builder
            .build_load(ptr, slot, "array")
            .expect(POSITIONED)
            .into_pointer_value()
    }
}
