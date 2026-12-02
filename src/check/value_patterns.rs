//! Patterns that test a value against literals or a constant: characters
//! (`'a'`), ranges of integers or characters (`'0'..='9'`, `0..10`) and
//! constants (`== LIMIT`). Literals and ranges are intervals for the
//! usefulness check; a constant's value is unknown until the program runs,
//! so its arm covers nothing but itself.

use super::patterns::{Bindings, Ctor, Pat};
use super::{Checker, Type, errors};
use crate::ast::{Expr, ExprKind, Pattern};
use crate::span::Span;

impl Checker {
    /// An arm's pattern where it tests a value (`match`, `if let`,
    /// `while let`, `let … else`): a bare name naming a constant is E0468
    /// there, since it would bind rather than test.
    pub(super) fn tested_pattern(
        &mut self,
        pattern: &Pattern,
        ty: &Type,
        bindings: &mut Bindings,
    ) -> Vec<(Pat, Span)> {
        let saved = std::mem::replace(&mut self.pattern_tests, true);
        let pats = self.arm_pattern(pattern, ty, bindings);
        self.pattern_tests = saved;
        pats
    }

    /// True if binding `name` in the pattern being checked would hide a
    /// constant the programmer meant to test against.
    pub(super) fn binds_constant(&self, name: &str) -> bool {
        self.pattern_tests
            && self.local(name).is_none()
            && self.consts.contains_key(&self.key(name))
    }

    /// A character literal: one value of a `char`.
    pub(super) fn char_pattern(&mut self, c: u32, ty: &Type, span: Span) -> Pat {
        if !matches!(ty, Type::Char | Type::Error | Type::Never) {
            self.report(errors::pattern_mismatch(ty, span));
        }
        let value = i128::from(c);
        Pat::Ctor(Ctor::Range(value, value), Vec::new())
    }

    /// `lo..=hi` or `lo..hi`: both ends of `ty`'s kind (integers or
    /// characters) and in its range, the first not past the last (E0516).
    pub(super) fn range_pattern(
        &mut self,
        pattern: &Pattern,
        (lo, hi, inclusive): (&Pattern, &Pattern, bool),
        ty: &Type,
    ) -> Pat {
        let unknown = matches!(ty, Type::Error | Type::Never);
        if !unknown && !ty.is_integer() && *ty != Type::Char {
            self.report(errors::pattern_mismatch(ty, pattern.span));
            return Pat::Wild;
        }
        let mut fine = true;
        for end in [lo, hi] {
            let is_char = matches!(end.kind, crate::ast::PatternKind::Char(_));
            if !unknown && is_char != (*ty == Type::Char) {
                self.report(errors::pattern_mismatch(ty, end.span));
                fine = false;
            } else if let crate::ast::PatternKind::Int { value, negative } = end.kind
                && ty.is_integer()
            {
                let (max, neg) = ty.literal_range();
                if (negative && value > neg) || (!negative && value > max) {
                    self.report(errors::out_of_range(ty.clone(), end.span));
                    fine = false;
                }
            }
        }
        let (Some(first), Some(end)) = (lo.literal_value(), hi.literal_value()) else {
            unreachable!("the parser makes a range's ends literals")
        };
        let last = if inclusive { end } else { end - 1 };
        if fine && first > last {
            let text = |p: &Pattern| self.text_of(p);
            let d = errors::empty_range(&text(lo), &text(hi), inclusive, pattern.span);
            self.report(d);
            fine = false;
        }
        match fine && !unknown {
            true => Pat::Ctor(Ctor::Range(first, last), Vec::new()),
            false => Pat::Wild,
        }
    }

    /// `== NAME`: a constant of the matched type, which has `==`.
    pub(super) fn const_pattern(&mut self, name: &Expr, ty: &Type) -> Pat {
        let found = self.expr(name, None);
        if found == Type::Error {
            // Undefined, or a mistake already reported.
            return Pat::Wild;
        }
        let Some(key) = self.const_uses.get(&name.id).cloned() else {
            self.report(errors::not_a_constant(&written(name), name.span));
            return Pat::Wild;
        };
        if matches!(ty, Type::Error | Type::Never) {
            return Pat::Ctor(Ctor::Const(key), Vec::new());
        }
        if found != *ty {
            self.report(errors::mismatch(ty.clone(), found, name.span, None));
            return Pat::Wild;
        }
        if super::derive::compared_through_eq(ty) {
            if !self.meets_derived(super::derive::EQ, ty, name.span) {
                return Pat::Wild;
            }
        } else if !self.eq_ok(ty) {
            let types = [ty.clone(), ty.clone()];
            self.report(errors::bad_operands_on("==", &types, name.span));
            return Pat::Wild;
        }
        self.equality_used(name, ty);
        Pat::Ctor(Ctor::Const(key), Vec::new())
    }

    /// A range end as written in the error: `9`, `-1`, `'z'`.
    fn text_of(&self, end: &Pattern) -> String {
        match end.kind {
            crate::ast::PatternKind::Char(c) => {
                format!("{:?}", char::from_u32(c).unwrap_or('\u{FFFD}'))
            }
            _ => end.literal_value().unwrap_or_default().to_string(),
        }
    }
}

/// `NAME` or `m.NAME`, as written after `==`.
fn written(name: &Expr) -> String {
    match &name.kind {
        ExprKind::Name(n) => n.clone(),
        ExprKind::Field(module, member) => format!("{}.{}", written(module), member.name),
        _ => "this".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use crate::check::test_util::{errors, ok, warnings};

    fn main(body: &str) -> String {
        format!(
            "const LIMIT: i64 = 10;\nconst NEWLINE: char = '\\n';\nconst WORD: string = \"hi\";\nstruct P {{ x: i64 }}\nconst ORIGIN: P = P {{ x: 0 }};\nfun main() {{ let n = 3; let c = 'x'; let s = \"a\"; let o = Some(4); {body} }}"
        )
    }

    #[test]
    fn characters_ranges_and_constants_check() {
        ok(&main(
            "let a = match c { 'a' | 'e' => 1, '0'..='9' => 2, 'a'..'z' => 3, == NEWLINE => 4, _ => 5 };",
        ));
        ok(&main(
            "let a = match n { -9..=-1 => 1, 0..10 => 2, == LIMIT => 3, _ => 4 }; let b = match o { .Some(== LIMIT) => 1, _ => 2 };",
        ));
        ok(&main(
            "let a = match s { == WORD => 1, _ => 2 }; if let '0'..='9' = c { } let t = match (c, n) { (== NEWLINE, 0..=3) => 1, _ => 2 };",
        ));
    }

    #[test]
    fn a_range_matching_nothing_is_e0516() {
        for (range, at) in [
            ("9..=0", "9..=0"),
            ("5..5", "5..5"),
            ("'z'..='a'", "'z'..='a'"),
        ] {
            let scrutinee = if range.starts_with('\'') { "c" } else { "n" };
            assert_eq!(
                errors(&main(&format!(
                    "match {scrutinee} {{ {range} => {{}} _ => {{}} }}"
                ))),
                [("E0516", at)],
                "{range}"
            );
        }
    }

    #[test]
    fn a_pattern_of_the_wrong_kind_is_e0403_and_an_end_out_of_range_e0402() {
        assert_eq!(
            errors(&main("match n { 'a' => {} _ => {} }")),
            [("E0403", "'a'")]
        );
        assert_eq!(
            errors(&main("match c { 'a'..=9 => {} _ => {} }")),
            [("E0403", "9")]
        );
        assert_eq!(
            errors(&main("match s { 1..=2 => {} _ => {} }")),
            [("E0403", "1..=2")]
        );
        assert_eq!(
            errors(&main("let b: u8 = 1; match b { 0..=300 => {} _ => {} }")),
            [("E0402", "300")]
        );
        assert_eq!(
            errors(&main("match n { == NEWLINE => {} _ => {} }")),
            [("E0403", "NEWLINE")]
        );
    }

    #[test]
    fn only_a_constant_follows_eq_eq() {
        assert_eq!(
            errors(&main("match n { == n => {} _ => {} }")),
            [("E0517", "n")]
        );
        assert_eq!(
            errors(&main("match n { == main => {} _ => {} }")),
            [("E0517", "main")]
        );
        assert_eq!(
            errors(&main("match n { == NOPE => {} _ => {} }"))[0].0,
            "E0301"
        );
    }

    #[test]
    fn a_constant_without_eq_is_refused() {
        let src = main("let p = P { x: 1 }; match p { == ORIGIN => {} _ => {} }");
        let found = errors(&src);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].1, "ORIGIN");
    }

    #[test]
    fn a_constant_bound_where_a_pattern_tests_is_e0468() {
        assert_eq!(
            errors(&main("match n { LIMIT => {} }")),
            [("E0468", "LIMIT")]
        );
        assert_eq!(
            errors(&main("if let .Some(LIMIT) = o { }")),
            [("E0468", "LIMIT")]
        );
        assert_eq!(
            errors(&main("let .Some(LIMIT) = o else { return; };")),
            [("E0468", "LIMIT")]
        );
        // A plain `let`, a destructuring and a local hiding it still bind.
        ok(&main(
            "let LIMIT = 4; let (WORD, _) = (1, 2); debug(LIMIT + WORD);",
        ));
        ok(&main(
            "let NEWLINE = 'a'; match c { NEWLINE => debug(NEWLINE) }",
        ));
    }

    #[test]
    fn a_literal_or_range_already_covered_is_w0102() {
        assert_eq!(
            warnings(&main("match c { 'a'..='z' => {} 'e' => {} _ => {} }")),
            [("W0102", "'e'")]
        );
        assert_eq!(
            warnings(&main(
                "match n { 0..=5 | 6..=9 => {} 5..=7 => {} 3..=12 => {} _ => {} }"
            )),
            [("W0102", "5..=7")]
        );
        assert_eq!(
            warnings(&main("match n { == LIMIT => {} == LIMIT => {} _ => {} }")),
            [("W0102", "== LIMIT")]
        );
        // Ranges never complete an integer match, so `_` is needed.
        ok(&main(
            "let b: u8 = 1; match b { 0..=127 => {} 128..=255 => {} _ => {} }",
        ));
        assert_eq!(
            errors(&main("let b: u8 = 1; match b { 0..=255 => {} }"))[0].0,
            "E0417"
        );
        // A constant's arm covers nothing but itself.
        assert_eq!(
            errors(&main("match o { .Some(== LIMIT) => {} .None => {} }")),
            [("E0417", "match o")]
        );
    }
}
