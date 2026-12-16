//! Handing over arguments, as compiled code does: a function the checker
//! finds keeping a parameter (storing it on its last use) gets a second
//! body, its owning instance (`insert.$own`), which takes the kept
//! parameters as its own. A direct call from a function's body reaches
//! it: the counting pass moves each kept argument the caller is done with
//! and retains the others first. Every other path (function values,
//! tables, closures, constants) calls the ordinary body.

use super::lower::{Lowerer, OWN};
use super::{Callee, Local, Place};
use crate::ast::{Arm, Pattern, PatternKind};
use crate::check::Type;

impl Lowerer<'_> {
    /// The callee of a direct call of `instance`, whose body is `name`:
    /// its owning instance when it keeps a slot whose operand holds counts
    /// (`counts`: each operand's slot and whether it does), else the
    /// ordinary one.
    pub(super) fn direct(
        &mut self,
        name: String,
        instance: (String, Vec<Type>),
        counts: &[(usize, bool)],
    ) -> Callee {
        let keeps = (self.hands_over)
            .then(|| self.checked.keeps_any_type.get(&instance.0))
            .flatten();
        let slots = counts.iter().map(|&(i, _)| i + 1).max().unwrap_or(0);
        let mut kept = vec![false; slots];
        for &(i, counted) in counts {
            kept[i] = counted && keeps.is_some_and(|k| k.get(i).copied().unwrap_or(false));
        }
        if !kept.contains(&true) {
            if !self.called.contains(&instance) {
                self.called.push(instance);
            }
            return Callee::Fn(name);
        }
        if !self.owning.contains(&instance) {
            self.owning.push(instance);
        }
        Callee::Own {
            name: name + OWN,
            kept,
        }
    }
}

impl Lowerer<'_> {
    /// When `arm` borrows its bindings from the matched local at `place`:
    /// that local, and the names the arm binds `mut`, which are its own.
    pub(super) fn lent_by(&self, place: &Place, arm: &Arm) -> Option<(Local, Vec<String>)> {
        // A named local or parameter, which the arm leaves unchanged; a
        // temporary may be let go of while the arm still reads it.
        let named = self.locals[place.local.0 as usize].name.is_some();
        if !self.checked.borrowing_arms.contains(&arm.body.span)
            || !place.projection.is_empty()
            || !named
        {
            return None;
        }
        let mut own = Vec::new();
        mut_names(&arm.pattern, false, &mut own);
        Some((place.local, own))
    }
}

/// Adds to `out` the names `pattern` binds `mut` (`under`: inside `mut`).
fn mut_names(pattern: &Pattern, under: bool, out: &mut Vec<String>) {
    match &pattern.kind {
        PatternKind::Binding(name) | PatternKind::Type(Some(name), _) if under => {
            out.push(name.name.clone())
        }
        PatternKind::Mut(inner) => mut_names(inner, true, out),
        PatternKind::Variant(_, Some(parts))
        | PatternKind::Tuple(parts)
        | PatternKind::Or(parts) => parts.iter().for_each(|p| mut_names(p, under, out)),
        PatternKind::Struct(s) => s.fields.iter().for_each(|(_, p)| mut_names(p, under, out)),
        _ => {}
    }
}

#[cfg(test)]
#[path = "own_tests.rs"]
mod tests;
