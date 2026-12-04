//! The names the checker writes down for the language server: constants,
//! fields, variants, and the bare field names of shorthand (`P { x }`),
//! each where it is written and where it is declared.

use super::Type;
use super::partial::{Name, Recorder};
use crate::ast::Ident;
use crate::span::Span;

impl Recorder {
    /// Constant `name` written at `at`, declared at `decl`.
    pub(super) fn constant(&mut self, at: Span, decl: Span, name: &str, ty: &Type) {
        let name = name.to_string();
        let ty = ty.clone();
        self.names.insert(at, Name::Const { name, ty, decl });
        self.define(at, decl);
    }

    /// Field `name` of struct `key`, at its declaration.
    pub(super) fn field(&mut self, key: &str, name: &Ident, ty: &Type) {
        self.fields
            .insert((key.to_string(), name.name.clone()), name.span);
        self.define(name.span, name.span);
        let field = Name::Field {
            name: name.name.clone(),
            ty: ty.clone(),
        };
        self.names.insert(name.span, field);
    }

    /// A written use of field `name` of struct `key`, at `at`.
    pub(super) fn field_use(&mut self, key: &str, name: &Ident) {
        if let Some(decl) = self.fields.get(&(key.to_string(), name.name.clone())) {
            self.define(name.span, *decl);
        }
    }

    /// Variant `name` of enum `key`, at its declaration.
    pub(super) fn variant(&mut self, key: &str, name: &Ident) {
        self.variants
            .insert((key.to_string(), name.name.clone()), name.span);
        self.define(name.span, name.span);
    }

    /// A written use of variant `name` of enum `key`, at `at`.
    pub(super) fn variant_use(&mut self, key: &str, name: &Ident) {
        if let Some(decl) = self.variants.get(&(key.to_string(), name.name.clone())) {
            self.define(name.span, *decl);
        }
    }

    /// A bare field name, `x` in `P { x }` or the pattern `P { x }`, of
    /// struct `key`: one word that is both the field and a value or
    /// binding. The value or binding is its definition; the field is kept
    /// here, so a rename can spell both out.
    pub(super) fn shorthand(&mut self, key: &str, name: &Ident) {
        if let Some(decl) = self.fields.get(&(key.to_string(), name.name.clone())) {
            self.shorthands.insert(name.span, *decl);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::check::Target;
    use crate::check::test_util::partial;
    use crate::span::Span;

    #[test]
    fn a_shorthand_is_its_value_and_keeps_its_field() {
        let src = "struct P { x: i64 }\nfun main() { let x = 1; let p = P { x }; let P { x: _ } = p; debug(x); }";
        let p = partial(src);
        let field = Span::new(11, 12);
        let at = src.find("P { x }").expect("written") + 4;
        let used = Span::new(at, at + 1);
        assert_eq!(p.shorthands.get(&used), Some(&field));
        // The word itself leads to the local, not the field.
        let local = src.find("let x").expect("written") + 4;
        assert_eq!(
            p.definitions.get(&used),
            Some(&Target::Decl(Span::new(local, local + 1)))
        );
        assert_eq!(p.shorthands.len(), 1, "`x: _` is no shorthand");
    }
}
