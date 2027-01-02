//! What crosses units when a program is compiled in parts: each unit is a
//! module of its own, linked with the others, so a function or global one
//! unit defines and another uses needs a linkage both agree on.
//!
//! - A body defined in one unit (a plain function, its closures) is
//!   external and hidden, so the linker joins every call to it but a
//!   shared library never exports it.
//! - A body copied into every unit that uses it (a generic instance, an
//!   owning instance, a body the MIR made) is `weak_odr`: each copy is the
//!   same, and the linker keeps one.
//! - A global compared by its address (a type's identity, a derived
//!   interface table) is `weak_odr` too, so there is one in the program.

use inkwell::GlobalVisibility;
use inkwell::module::{Linkage, Module};
use inkwell::values::{FunctionValue, GlobalValue};

/// The prefixes of the symbols of bodies compiled from the MIR, which no C
/// function has: only these are declared in one unit and defined in
/// another.
const BODY_PREFIXES: [&str; 3] = ["lugha_fn_", "lugha_closure_", "lugha_ref_"];

/// Whether `name` is a body's symbol.
pub(super) fn is_body_symbol(name: &str) -> bool {
    BODY_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Whether `f` takes Lugha's calling convention rather than C's: a
/// function defined here that C doesn't call, or a body another unit
/// defines. Every pass that changes the convention rewrites both alike,
/// so a call in one unit matches the definition in another.
pub(super) fn lugha_function(f: FunctionValue<'_>) -> bool {
    match f.count_basic_blocks() {
        0 => is_body_symbol(&f.get_name().to_string_lossy()),
        _ => !super::c_stack::is_c_entry(f),
    }
}

/// Removes from a unit's `module` every declaration nothing in it uses:
/// each unit declares every body of the program, and the ones it never
/// calls would otherwise reach its object, its key (so a function added
/// anywhere would change every unit) and the passes that follow.
pub(super) fn strip_unused(
    module: &Module<'_>,
    target: super::Target,
) -> Result<(), super::CodegenError> {
    let machine = super::emit::target_machine(super::OptLevel::O0, super::Cpu::default(), target)?;
    module
        .run_passes(
            "strip-dead-prototypes",
            &machine,
            inkwell::passes::PassBuilderOptions::create(),
        )
        .map_err(|e| super::CodegenError::Emit(e.to_string()))
}

/// `f` as defined here and called from other units: external, hidden.
pub(super) fn home(f: FunctionValue<'_>) {
    f.set_linkage(Linkage::External);
    f.as_global_value().set_visibility(GlobalVisibility::Hidden);
}

/// `f` as declared here and defined in another unit.
pub(super) fn declared(f: FunctionValue<'_>) {
    home(f);
}

/// `f` as copied into each unit using it: `weak_odr`, hidden.
pub(super) fn copied(module: &Module<'_>, f: FunctionValue<'_>, comdats: bool) {
    one_of_many(module, f.as_global_value(), comdats);
}

/// A global whose address identifies something (a type, a derived table):
/// `weak_odr`, hidden, so every unit's is the same one once linked.
pub(super) fn identity(module: &Module<'_>, global: GlobalValue<'_>, comdats: bool) {
    one_of_many(module, global, comdats);
}

/// `global` as one of several equal definitions the linker merges. On
/// Windows' objects a `weak_odr` definition must be in a comdat of its own
/// name; Mach-O has no comdats and merges weak definitions by name, as
/// ELF and WebAssembly do.
fn one_of_many(module: &Module<'_>, global: GlobalValue<'_>, comdats: bool) {
    global.set_linkage(Linkage::WeakODR);
    global.set_visibility(GlobalVisibility::Hidden);
    if comdats {
        let name = global.get_name().to_string_lossy().into_owned();
        let comdat = module.get_or_insert_comdat(&name);
        comdat.set_selection_kind(inkwell::comdat::ComdatSelectionKind::Any);
        global.set_comdat(comdat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bodies_symbols_cross_units() {
        assert!(is_body_symbol("lugha_fn_geo/shapes.area"));
        assert!(is_body_symbol("lugha_closure_main.0"));
        assert!(is_body_symbol("lugha_ref_double"));
        assert!(!is_body_symbol("lugha_rt_alloc"));
        assert!(!is_body_symbol("puts"));
        assert!(!is_body_symbol("lugha_copy_5Shape_box"));
    }
}
