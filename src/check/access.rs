//! Field access and indexing: `.len` and elements of strings and
//! arrays, and struct fields.

use super::{Checker, Type, errors};
use crate::ast::{Expr, ExprKind, Ident};

impl Checker {
    /// `base.field`: `.len` of strings and arrays, or a struct's field.
    pub(super) fn field(&mut self, base: &Expr, field: &Ident) -> Type {
        // `i16.MAX`: an integer keyword is no value, so nothing else applies.
        if let ExprKind::Name(keyword) = &base.kind
            && let Some(int) = Type::int_keyword(keyword)
        {
            self.record(base, Type::Unit);
            if Type::int_limit(base, &field.name).is_none() {
                self.report(errors::no_method(&field.name, &int, field.span, None));
                return Type::Error;
            }
            return int;
        }
        let ty = self.value(base, None);
        match (ty, field.name.as_str()) {
            (Type::Error | Type::Never, _) => Type::Error,
            (Type::String | Type::Array(_) | Type::View(..), "len") => Type::I64,
            // An actor's fields are private to it.
            (Type::Actor(key, _), _) => {
                self.handle_field(&key, field);
                Type::Error
            }
            (Type::Struct(s, args), name) if self.struct_field(&s, name).is_some() => {
                self.field_visible(&s, name, field.span);
                self.hover.field_use(&s, field);
                self.field_type(&s, &args, name).expect("just found")
            }
            (ty, name) => {
                let d = errors::no_field_on(name, ty, field.span);
                let d = match self.hidden_module_help(base, name) {
                    Some(help) => d.with_help(help),
                    None => d,
                };
                self.report(d);
                Type::Error
            }
        }
    }

    /// `base[index]`: a string's byte (`u8`), an array's element, a map's
    /// value, or the result of the base's own `index` method.
    pub(super) fn index(&mut self, expr: &Expr, base: &Expr, index: &Expr) -> Type {
        let mark = self.changes_mark();
        let ty = self.value(base, None);
        // `m[k]` on a map: its `$entry`, whose `Err` codegen
        // turns into a panic at the `[`; the value is the `Ok`'s.
        if matches!(&ty, Type::Struct(k, _) if k == super::maps::MAP) {
            let at = crate::ast::Ident {
                name: "$entry".to_string(),
                span: index.span,
            };
            let args = std::slice::from_ref(index);
            return match self.on_value(expr, (base, &ty), &at, args, (mark, None)) {
                Type::Enum(_, args) => args[0].clone(),
                other => other,
            };
        }
        // A struct, enum, interface value or `T`: its `index` method.
        if super::indexing::by_method(&ty) {
            return self.index_call(expr, (base, &ty), index, mark);
        }
        // Any integer type indexes; a bare literal is an `i64`.
        let at = self.value(index, None);
        if !at.is_integer() && !matches!(at, Type::Error | Type::Never) {
            self.report(errors::mismatch(Type::I64, at, index.span, None));
        }
        match ty {
            Type::Error | Type::Never => Type::Error,
            Type::String => Type::U8,
            Type::Array(element) => *element,
            // A C integer element reads as Lugha's `i64` or `u64`.
            Type::View(_, element) => super::c_ints::seen(&element),
            ty => {
                self.report(errors::not_indexable(ty, base.span));
                Type::Error
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::check::Type;
    use crate::check::test_util::{errors, let_type};

    #[test]
    fn strings_have_len_and_bytes() {
        assert_eq!(
            let_type("fun main() { let n = \"abc\".len; }", "n"),
            Type::I64
        );
        assert_eq!(
            let_type("fun main() { let s = \"abc\"; let b = s[0]; }", "b"),
            Type::U8
        );
        assert_eq!(
            errors("fun main() { let n = \"s\".size; }"),
            [("E0410", "size")]
        );
        assert_eq!(
            errors("fun main() { let n = (5).len; }"),
            [("E0410", "len")]
        );
        assert_eq!(
            errors("fun main() { let n = 5; let d = n[0]; }"),
            [("E0411", "n")]
        );
        assert_eq!(
            errors("fun main() { let s = \"ab\"; let b = s[1.5]; }"),
            [("E0403", "1.5")]
        );
        assert_eq!(
            // Any integer indexes; a `bool` doesn't.
            errors("fun main() { let s = \"ab\"; let k = true; let b = s[k]; }"),
            [("E0403", "k")]
        );
    }

    #[test]
    fn strings_are_immutable() {
        assert_eq!(
            errors("fun main() { let mut s = \"hi\"; s[0] = 104; }"),
            [("E0506", "s[0]")]
        );
        assert_eq!(
            errors("fun main() { let mut s = \"hi\"; s.len = 2; }"),
            [("E0506", "s.len")]
        );
    }

    #[test]
    fn string_operators() {
        assert_eq!(
            let_type("fun main() { let s = \"a\" + \"b\"; }", "s"),
            Type::String
        );
        assert_eq!(
            let_type("fun main() { let e = \"a\" == \"b\"; }", "e"),
            Type::Bool
        );
        // Strings are ordered bytewise.
        assert_eq!(
            let_type("fun main() { let o = \"a\" < \"b\"; }", "o"),
            Type::Bool
        );
        assert_eq!(
            errors("fun main() { let o = \"a\" + 1; }"),
            [("E0404", "\"a\" + 1")]
        );
    }

    #[test]
    fn any_integer_indexes_and_bytes() {
        use crate::check::test_util::ok;
        ok(
            "fun main() { let xs = [1, 2]; let a: u8 = 0; let b: u32 = 1; let c: i32 = 0; let d: u64 = 1;\n\
            let n = xs[a] + xs[b] + xs[c] + xs[d]; let s = \"ab\"; let e: u16 = 1; let y = s[e]; }",
        );
        assert_eq!(
            errors("fun main() { let xs = [1]; let f = 0.5; let n = xs[f]; }"),
            [("E0403", "f")]
        );
        assert_eq!(
            let_type("fun main() { let b = \"hé\".to_bytes(); }", "b"),
            Type::Array(Box::new(Type::U8))
        );
        assert_eq!(
            let_type("fun main(c: Console) { let r = c.read_bytes(); }", "r"),
            Type::Enum(
                crate::check::RESULT.to_string(),
                vec![Type::Array(Box::new(Type::U8)), Type::String]
            )
        );
        assert_eq!(
            errors("fun read_bytes(p: string): i64 = 1;\nfun main() {}"),
            [("E0302", "read_bytes")]
        );
    }
}
