//! Struct patterns: `Point { x, y }`, `Event { name: "a", data, .. }`,
//! `geo.Point { x, .. }`, `Pair<i64> { first, mut second }`. A field is
//! `name: pattern`, a bare `name` binding it, or `mut name`; `..` last skips
//! the rest.

use super::{PResult, Parser};
use crate::ast::{Ident, Pattern, PatternKind, StructPattern};
use crate::diagnostic::Diagnostic;
use crate::lexer::TokenKind;
use crate::span::Span;

/// One element between a struct pattern's braces.
enum Element {
    /// A field and its pattern.
    Field(Ident, Pattern),
    /// `..` at `Span`.
    Rest(Span),
}

impl Parser<'_> {
    /// True if a name here starts a struct pattern: `T {`, `m.T {`, `T<`.
    /// A bare name before anything else is a binding, as always.
    pub(super) fn at_struct_pattern(&self) -> bool {
        if !matches!(self.peek(), TokenKind::Ident(n) if n != "_") {
            return false;
        }
        match self.peek_at(1) {
            TokenKind::LBrace | TokenKind::Lt => true,
            TokenKind::Dot => {
                matches!(self.peek_at(2), TokenKind::Ident(_))
                    && matches!(self.peek_at(3), TokenKind::LBrace | TokenKind::Lt)
            }
            _ => false,
        }
    }

    /// `T { … }` at its type's name.
    pub(super) fn struct_pattern(&mut self) -> PResult<Pattern> {
        let start = self.span().start;
        let first = self.ident("a struct's name")?;
        let (module, name) = match self.eat(&TokenKind::Dot) {
            true => (Some(first), self.ident("a struct's name after `.`")?),
            false => (None, first),
        };
        let args = match self.at(&TokenKind::Lt) {
            true => match self.try_type_args() {
                Some(args) => Some(args),
                None => return Err(self.expected("type arguments, then `{`")),
            },
            false => None,
        };
        let open = self.expect(&TokenKind::LBrace)?;
        let elements = self.comma_list(open, TokenKind::RBrace, |p| p.field_pattern())?;
        let (mut fields, mut rest) = (Vec::new(), false);
        let last = elements.len().saturating_sub(1);
        for (i, element) in elements.into_iter().enumerate() {
            match element {
                Element::Field(field, pattern) => fields.push((field, pattern)),
                Element::Rest(_) if i == last && !rest => rest = true,
                Element::Rest(at) => {
                    let message = "`..` must come last in a struct pattern, once";
                    let help = "write the fields first, then `..`: `P { x, .. }`";
                    self.error(Diagnostic::error("E0201", message, at).with_help(help));
                }
            }
        }
        let kind = PatternKind::Struct(Box::new(StructPattern {
            module,
            name,
            args,
            fields,
            rest,
        }));
        Ok(Pattern {
            kind,
            span: Span::new(start, self.prev_end()),
        })
    }

    /// `name: pattern`, `name`, `mut name` or `..`.
    fn field_pattern(&mut self) -> PResult<Element> {
        if self.at(&TokenKind::DotDot) {
            return Ok(Element::Rest(self.bump()));
        }
        let start = self.span().start;
        if self.eat(&TokenKind::Mut) {
            let field = self.ident("a field's name after `mut`")?;
            let binding = Pattern {
                kind: PatternKind::Binding(field.clone()),
                span: field.span,
            };
            let pattern = Pattern {
                kind: PatternKind::Mut(Box::new(binding)),
                span: Span::new(start, field.span.end),
            };
            return Ok(Element::Field(field, pattern));
        }
        let field = self.ident("a field's name")?;
        if self.eat(&TokenKind::Colon) {
            return Ok(Element::Field(field, self.pattern()?));
        }
        let pattern = Pattern {
            kind: PatternKind::Binding(field.clone()),
            span: field.span,
        };
        Ok(Element::Field(field, pattern))
    }
}

#[cfg(test)]
mod tests {
    use crate::parser::test_util::{body, errors, expr};

    #[test]
    fn fields_are_named_bare_or_mut_and_end_with_rest() {
        assert_eq!(
            expr("match p { P { x, y: 0, mut z } => 1 }"),
            "(match p (=> (struct P x (y 0) (mut z)) 1))"
        );
        assert_eq!(
            expr("match e { E { name: \"a\" | \"b\", .. } => 1, E { .. } => 2 }"),
            "(match e (=> (struct E (name (| \"a\" \"b\")) ..) 1) (=> (struct E ..) 2))"
        );
        assert_eq!(
            expr("match o { .Some(geo.P { x, .. }) => x, _ => 0 }"),
            "(match o (=> (.Some (struct geo.P x ..)) x) (=> _ 0))"
        );
        assert_eq!(
            expr("match q { Pair<i64> { first, .. } => first }"),
            "(match q (=> (struct (targs Pair i64) first ..) first))"
        );
        assert_eq!(
            expr("match t { (P { x, .. }, n) => n }"),
            "(match t (=> (tuple (struct P x ..) n) n))"
        );
    }

    #[test]
    fn let_if_let_and_for_take_one() {
        assert_eq!(
            body("let P { x, y } = p;"),
            "(block (let-pat (struct P x y) p))"
        );
        assert_eq!(
            body("if let P { x: 1, .. } = p { }"),
            "(block (if-let (struct P (x 1) ..) p (block)))"
        );
        let looped = body("for P { x, y } of ps { f(x); }");
        assert!(looped.contains("(struct P x y)"), "{looped}");
    }

    #[test]
    fn a_bare_name_is_still_a_binding() {
        assert_eq!(expr("match p { other => 1 }"), "(match p (=> other 1))");
    }

    #[test]
    fn rest_must_come_last_once() {
        assert_eq!(
            errors("fun f() { match p { P { .., x } => 1 } }"),
            [("E0201", "..")]
        );
        assert_eq!(
            errors("fun f() { match p { P { x, .., .. } => 1 } }"),
            [("E0201", "..")]
        );
    }
}
