//! The parameters of an exported function that the runtime gives it, as
//! it gives `main` its capabilities: C neither passes nor sees them, so
//! the header and the JNI door leave them out. Read from what was
//! written, a capability's name, unless the module declares or imports a
//! type of that name, which then is its own.

use std::collections::HashSet;

use crate::ast::{Item, Program, Type, TypeKind};

/// The type names `program` declares or imports by name, which hide the
/// prelude's capabilities of the same name.
pub(super) fn shadowing(program: &Program) -> HashSet<String> {
    let declared = program.items.iter().filter_map(|item| match item {
        Item::Struct(s) => Some(s.name.name.clone()),
        Item::Enum(e) => Some(e.name.name.clone()),
        Item::Interface(i) => Some(i.name.name.clone()),
        Item::ExternType(t) => Some(t.name.name.clone()),
        _ => None,
    });
    let imported = program
        .imports
        .iter()
        .flat_map(|i| &i.items)
        .map(|item| item.alias.as_ref().unwrap_or(&item.name).name.clone());
    declared.chain(imported).collect()
}

/// True when the runtime gives a parameter of type `ty` to an exported
/// function of a module whose own type names are `shadowed`.
pub(super) fn given(ty: &Type, shadowed: &HashSet<String>) -> bool {
    matches!(&ty.kind, TypeKind::Named(name)
        if !shadowed.contains(name) && crate::check::export_capability_named(name))
}

#[cfg(test)]
mod tests {
    use super::{given, shadowing};
    use crate::ast::Item;

    fn params(src: &str) -> Vec<bool> {
        let (tokens, _) = crate::lexer::lex(src).expect("lexes");
        let (program, _) = crate::parser::parse(&tokens).expect("parses");
        let shadowed = shadowing(&program);
        let f = program
            .items
            .iter()
            .find_map(|i| match i {
                Item::Fun(f) if f.export.is_some() => Some(f),
                _ => None,
            })
            .expect("an export");
        f.params.iter().map(|p| given(&p.ty, &shadowed)).collect()
    }

    #[test]
    fn a_capability_is_given_and_the_rest_are_c_s() {
        assert_eq!(
            params("extern fun f(n: i64, fs: Fs, clock: Clock, s: string) {}"),
            [false, true, true, false]
        );
        assert_eq!(
            params("extern fun f(d: Dir, s: Scope<Error>) {}"),
            [false, false]
        );
    }

    #[test]
    fn a_type_the_module_names_so_is_its_own() {
        assert_eq!(
            params("extern struct Clock { t: i64 }\nextern fun f(c: Clock, fs: Fs) {}"),
            [false, true]
        );
        assert_eq!(params("import m { Fs };\nextern fun f(fs: Fs) {}"), [false]);
    }
}
