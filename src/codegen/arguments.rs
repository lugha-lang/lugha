//! A call's arguments, as codegen passes them: a struct or enum, a `mut`
//! argument and a method's `self` as a pointer, the rest as values.

use inkwell::values::BasicMetadataValueEnum;

use super::body::Emitter;
use super::places::Mode;
use crate::codegen::lower::POSITIONED;
use crate::codegen::value::is_aggregate;
use crate::mir::{Operand, Place};

impl<'ctx> Emitter<'_, 'ctx> {
    /// The arguments of a direct call of body `name`: as [`Self::arguments`]
    /// passes them, but a method taking `self` by pointer (see
    /// [`super::types::Types::by_pointer`]) gets a pointer to a copy.
    pub(super) fn call_arguments(
        &mut self,
        name: &str,
        args: &[Operand],
        mutable: &[u32],
    ) -> Vec<BasicMetadataValueEnum<'ctx>> {
        if !self.types.by_pointer(name) {
            return self.arguments(args, mutable);
        }
        // Never lent: a `mut self` is passed by pointer anyway.
        let ty = self.operand_type(&args[0]);
        let value = self.operand(&args[0]);
        let slot = self.l.entry_alloca(&ty, "self");
        self.l.builder.build_store(slot, value).expect(POSITIONED);
        let rest: Vec<u32> = mutable.iter().filter_map(|i| i.checked_sub(1)).collect();
        let mut values = vec![slot.into()];
        values.extend(self.arguments(&args[1..], &rest));
        values
    }

    /// A call's arguments: each `mut` one its place's address, the rest as
    /// `argument` passes them.
    pub(super) fn arguments(
        &mut self,
        args: &[Operand],
        mutable: &[u32],
    ) -> Vec<BasicMetadataValueEnum<'ctx>> {
        (0u32..)
            .zip(args)
            .map(|(i, a)| match (mutable.contains(&i), a) {
                // Lent: the caller's place, each array on the way made the
                // caller's own first.
                (true, Operand::Place(place)) => self.address_for(place, Mode::Write).0.into(),
                _ => self.argument(a),
            })
            .collect()
    }

    /// `a` as a call passes it: a struct or enum as a pointer to where it
    /// is, which the callee copies in, so it is never loaded whole.
    fn argument(&mut self, a: &Operand) -> BasicMetadataValueEnum<'ctx> {
        let place = match a {
            Operand::Place(place) => place.clone(),
            Operand::Move(local) => Place::local(*local),
            Operand::Const(_) => return self.operand(a).into(),
        };
        if is_aggregate(&self.place_type(&place)) {
            return self.address(&place).0.into();
        }
        self.load(&place).into()
    }
}
