//! Struct patterns: `Point { x, y }`, `Event { name: "a", data, .. }`. A
//! struct is one constructor whose slots are its fields in declaration
//! order, so exhaustiveness and irrefutability treat it as a tuple; a field
//! not written is `_`.

use super::patterns::{Bindings, Ctor, Pat};
use super::{Checker, Type, errors};
use crate::ast::{Pattern, StructPattern};

impl Checker {
    /// Types struct pattern `sp` against `ty`, giving the ways it matches.
    pub(super) fn struct_pattern(
        &mut self,
        pattern: &Pattern,
        sp: &StructPattern,
        ty: &Type,
        bindings: &mut Bindings,
    ) -> Vec<Pat> {
        let key = self.struct_key(sp.module.as_ref(), &sp.name, pattern.span);
        let target = match (&key, ty) {
            (None, _) | (_, Type::Error | Type::Never) => None,
            (Some(key), Type::Struct(k, args)) if k == key && self.patterned(key) => {
                Some((key.clone(), args.clone()))
            }
            (Some(_), _) => {
                let help = self.instead(sp, ty);
                let d = errors::struct_pattern_mismatch(&sp.name.name, ty, pattern.span, help);
                self.report(d);
                None
            }
        };
        let Some((key, args)) = target else {
            // The written names still bind, so their uses aren't E0301 too.
            for (_, p) in &sp.fields {
                self.pattern_at(p, &Type::Error, bindings, false);
            }
            return vec![Pat::Wild];
        };
        self.written_args(sp, ty, &args, pattern);
        if let Some(decl) = self.type_decl(&key) {
            self.hover.define(sp.name.span, decl);
        }
        let declared: Vec<String> = self.structs[&key]
            .fields
            .iter()
            .map(|(f, _)| f.clone())
            .collect();
        let mut slots: Vec<Vec<Pat>> = vec![vec![Pat::Wild]; declared.len()];
        for (i, (field, p)) in sp.fields.iter().enumerate() {
            if let Some((first, _)) = sp.fields[..i].iter().find(|(f, _)| f.name == field.name) {
                let d = errors::field_given_twice(&field.name, field.span, first.span);
                self.report(d);
            }
            let Some(at) = declared.iter().position(|f| *f == field.name) else {
                self.report(errors::no_field(&field.name, ty.clone(), field.span));
                self.pattern_at(p, &Type::Error, bindings, false);
                continue;
            };
            self.field_visible(&key, &field.name, field.span);
            // A bare name is the binding's own place; written out, the
            // field name leads to the field.
            match sp.is_shorthand(i) {
                true => {
                    self.shorthand_bindings.insert(field.span);
                    self.hover.shorthand(&key, field);
                }
                false => self.hover.field_use(&key, field),
            }
            let field_ty = self
                .field_type(&key, &args, &field.name)
                .expect("found among the declared fields");
            slots[at] = self.pattern_at(p, &field_ty, bindings, false);
        }
        let missing: Vec<&str> = declared
            .iter()
            .map(String::as_str)
            .filter(|f| !f.starts_with('$') && !sp.fields.iter().any(|(g, _)| g.name == *f))
            .collect();
        if !sp.rest && !missing.is_empty() {
            let mut d = errors::pattern_missing_fields(&missing, &sp.name.name, pattern.span);
            // A field this module can't name can only be skipped.
            if let Some(hidden) = missing.iter().find(|f| !self.field_usable(&key, f)) {
                d.help = Some(format!(
                    "end the pattern with `..`: `{hidden}` is private to `{}`'s module",
                    sp.name.name
                ));
            }
            self.report(d);
        }
        // Every combination of the fields' alternatives.
        let mut rows: Vec<Vec<Pat>> = vec![Vec::new()];
        for ways in &slots {
            rows = rows
                .iter()
                .flat_map(|row| {
                    ways.iter()
                        .map(move |w| [row.clone(), vec![w.clone()]].concat())
                })
                .collect();
        }
        let ctor = struct_ctor(&key, declared);
        rows.into_iter()
            .map(|subs| Pat::Ctor(ctor.clone(), subs))
            .collect()
    }

    /// True if a pattern may take `key` apart: a struct of the program's or
    /// the prelude's, not a tuple, an `extern union`, or a type built from
    /// entries or items outside its own module, whose braces aren't fields.
    pub(super) fn patterned(&self, key: &str) -> bool {
        if key.starts_with(super::tuples::TUPLE) || self.c_unions.contains(key) {
            return false;
        }
        if !self.structs.contains_key(key) {
            return false;
        }
        let collection = self.impls.get(key).is_some_and(|blocks| {
            blocks.iter().any(|b| {
                b.key == super::collections::FROM_ENTRIES || b.key == super::collections::FROM_ITEMS
            })
        });
        let module = key.rsplit_once('.').map_or("", |(m, _)| m);
        !collection || module == self.module.join(".")
    }

    /// E0518's help: what would match a `ty`.
    fn instead(&self, sp: &StructPattern, ty: &Type) -> String {
        let name = &sp.name.name;
        match ty {
            Type::Option(inner) if matches!(&**inner, Type::Struct(..)) => {
                format!("an `Option` holds it: `.Some({name} {{ … }})`")
            }
            Type::Interface(..) => {
                format!("test the type first, `p: {name} =>`, then read `p`'s fields")
            }
            Type::Struct(key, _) if !self.patterned(key) && self.structs.contains_key(key) => {
                "its braces aren't fields here: read what it holds through its methods".to_string()
            }
            _ => format!("match a `{name}` value, or name the matched value's own type"),
        }
    }

    /// E0518 for written type arguments that aren't the matched value's.
    fn written_args(&mut self, sp: &StructPattern, ty: &Type, args: &[Type], pattern: &Pattern) {
        let Some(written) = &sp.args else {
            return;
        };
        let same = written.args.len() == args.len()
            && written.args.iter().zip(args).all(|(w, a)| match w {
                Some(w) => {
                    let w = self.resolve(w);
                    w == *a || matches!(w, Type::Error)
                }
                None => true,
            });
        if !same {
            let help = "leave the type arguments out: the matched value gives them".to_string();
            let d = errors::struct_pattern_mismatch(&sp.name.name, ty, pattern.span, help);
            self.report(d);
        }
    }
}

/// The constructor of struct `key` with fields `declared`.
pub(super) fn struct_ctor(key: &str, declared: Vec<String>) -> Ctor {
    let name = key.rsplit('.').next().unwrap_or(key).to_string();
    Ctor::Struct(name, declared)
}

#[cfg(test)]
mod tests {
    use crate::check::Type;
    use crate::check::test_util::{errors, let_type, ok, warnings};

    const TYPES: &str = "struct P { x: i64, y: i64 }\nstruct Q<T> { v: T, n: i64 }\nstruct L { a: P, b: P }\nextern union U { i: i64, f: f64 }\n";

    fn main(body: &str) -> String {
        format!(
            "{TYPES}fun main() {{ let p = P {{ x: 1, y: 2 }}; let q = Q {{ v: \"s\", n: 1 }}; {body} }}"
        )
    }

    #[test]
    fn fields_bind_at_their_types() {
        assert_eq!(
            let_type(&main("let P { x, y } = p; let a = x;"), "a"),
            Type::I64
        );
        let src = main("let Q { v, .. } = q; let b = v;");
        assert_eq!(let_type(&src, "b"), Type::String);
        let src = main("let Q<string> { v: w, .. } = q; let c = w;");
        assert_eq!(let_type(&src, "c"), Type::String);
        ok(&main("let P { mut x, .. } = p; x += 1; debug(x);"));
        ok(&main(
            "let l = L { a: p, b: p }; let L { a: P { x, .. }, b: P { y, .. } } = l; debug(x + y);",
        ));
    }

    #[test]
    fn every_field_is_written_once_or_skipped() {
        assert_eq!(
            errors(&main("let P { x } = p; debug(x);")),
            [("E0413", "P { x }")]
        );
        assert_eq!(
            errors(&main("let P { x, x: z, .. } = p; debug(x + z);")),
            [("E0414", "x")]
        );
        assert_eq!(
            errors(&main("let P { w, .. } = p; debug(w);")),
            [("E0410", "w")]
        );
    }

    #[test]
    fn only_the_matched_struct_is_e0518_free() {
        let mismatched = |body: &str| {
            errors(&main(body))
                .into_iter()
                .map(|e| e.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(mismatched("let Q { .. } = p;"), ["E0518"]);
        assert_eq!(mismatched("let P { .. } = 1;"), ["E0518"]);
        assert_eq!(
            mismatched("let o: Option<P> = None; if let P { .. } = o { }"),
            ["E0518"]
        );
        assert_eq!(mismatched("let Q<i64> { .. } = q;"), ["E0518"]);
        assert_eq!(
            mismatched("let u = U { i: 1 }; let U { .. } = u;"),
            ["E0518"]
        );
        assert_eq!(
            mismatched("let s = Set { 1 }; let Set { .. } = s;"),
            ["E0518"]
        );
        // Unknown names still bind: no E0301 after the E0305.
        assert_eq!(mismatched("let Nope { a } = p; debug(a);"), ["E0305"]);
    }

    #[test]
    fn a_struct_is_one_constructor() {
        assert_eq!(
            errors(&main("let P { x: 1, y } = p; debug(y);")),
            [("E0433", "P { x: 1, y }")]
        );
        assert_eq!(
            errors(&main("let n = match p { P { x: 0, .. } => 1 }; debug(n);")),
            [("E0417", "match p")]
        );
        ok(&main(
            "let n = match p { P { x: 0, .. } => 1, P { .. } => 2 }; debug(n);",
        ));
        ok(&main(
            "let o: Option<P> = None; let n = match o { .Some(P { x, .. }) => x, .None => 0 }; debug(n);",
        ));
        assert_eq!(
            warnings(&main(
                "let n = match p { P { .. } => 1, P { x: 1, .. } => 2 }; debug(n);"
            )),
            [("W0102", "P { x: 1, .. }")]
        );
        assert_eq!(
            warnings(&main("if let P { x, y } = p { debug(x + y); }")),
            [("W0109", "P { x, y }")]
        );
    }

    #[test]
    fn a_shorthand_binding_unused_says_how_to_skip_it() {
        let src = main("let n = match p { P { x, y } => x }; debug(n);");
        assert_eq!(warnings(&src), [("W0103", "y")]);
    }

    #[test]
    fn or_patterns_bind_the_same_names() {
        ok(&main(
            "let n = match p { P { x: 1, y: v } | P { x: v, y: 1 } => v, _ => 0 }; debug(n);",
        ));
        assert_eq!(
            errors(&main(
                "let n = match p { P { x: 1, y } | P { x, y: 1 } => 1, _ => 0 }; debug(n);"
            ))[0]
                .0,
            "E0428"
        );
    }
}
