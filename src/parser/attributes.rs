//! Attributes: `@name` before an item or a method. `@test` before a `fun`
//! marks a test (`@test(integration)` one that touches the real world), and `@caller_location` before a `fun` or a method makes its
//! panics report its caller's place; `@json(…)` before a struct, an enum,
//! a field or a variant holds options for the JSON it derives (the checker
//! reads them). Any other name, or one in the wrong place, is E0210, and
//! the item is still parsed.

use super::{PResult, Parser};
use crate::ast::{Attribute, AttributeArg, Ident, Item};
use crate::diagnostic::Diagnostic;
use crate::lexer::TokenKind;
use crate::span::Span;

/// A test.
const TEST: &str = "test";

/// The one argument `@test` takes: a test given the real world.
const INTEGRATION: &str = "integration";

/// A function whose panics report its caller's place.
const CALLER_LOCATION: &str = "caller_location";

/// Options for derived JSON.
const JSON: &str = "json";

impl Parser<'_> {
    /// `@name` (one or more), then the item they go before.
    pub(super) fn attributed_item(&mut self) -> PResult<Item> {
        let mut test: Option<Span> = None;
        let mut integration = false;
        let mut located: Option<Span> = None;
        let mut json: Vec<Attribute> = Vec::new();
        while self.at(&TokenKind::At) {
            let (name, span) = self.attribute()?;
            match name.as_str() {
                TEST => {
                    integration |= self.test_argument()?;
                    test.get_or_insert(span);
                }
                CALLER_LOCATION => {
                    located.get_or_insert(span);
                }
                JSON => json.push(self.option_attribute(name, span)?),
                _ => self.unknown_attribute(&name, span),
            }
        }
        let mut item = self.item()?;
        if let Some(first) = json.first() {
            let span = first.span;
            match &mut item {
                Item::Struct(s) if s.actor.is_none() && s.c_layout.is_none() => s.attributes = json,
                Item::Enum(e) => e.attributes = json,
                _ => {
                    let message = "`@json` goes before a struct, an enum, a field or a variant";
                    self.error(Diagnostic::error("E0210", message, span).with_help(
                        "write `@json(…)` on the line above a `struct` or `enum` that derives `json.Json`",
                    ));
                }
            }
        }
        if let Some(span) = test {
            match &mut item {
                Item::Fun(f) => {
                    f.test = Some(span);
                    f.integration = integration;
                }
                _ => {
                    let message = "`@test` goes before a function";
                    self.error(
                        Diagnostic::error("E0210", message, span)
                            .with_help("write `@test` on the line above `fun name() { … }`"),
                    );
                }
            }
        }
        if let Some(span) = located {
            match &mut item {
                Item::Fun(f) => f.caller_location = Some(span),
                _ => {
                    let message = "`@caller_location` goes before a function or a method";
                    self.error(Diagnostic::error("E0210", message, span).with_help(
                        "write `@caller_location` on the line above `fun name(…) { … }`",
                    ));
                }
            }
        }
        Ok(item)
    }

    /// `@caller_location` (the one attribute a method may have) before a
    /// method in an `impl` block; any other is E0210.
    pub(super) fn method_attributes(&mut self) -> PResult<Option<Span>> {
        let mut located = None;
        while self.at(&TokenKind::At) {
            let (name, span) = self.attribute()?;
            match name.as_str() {
                CALLER_LOCATION => {
                    located.get_or_insert(span);
                }
                _ => self.unknown_attribute(&name, span),
            }
        }
        Ok(located)
    }

    /// After `@test`, an optional `(integration)`: true when written. Any
    /// other argument is E0210, and the test is a plain one.
    fn test_argument(&mut self) -> PResult<bool> {
        if !self.eat(&TokenKind::LParen) {
            return Ok(false);
        }
        let argument = self.ident("`integration`")?;
        self.expect(&TokenKind::RParen)?;
        if argument.name == INTEGRATION {
            return Ok(true);
        }
        let message = format!("`@test` takes only `integration`, not `{}`", argument.name);
        self.error(
            Diagnostic::error("E0210", message, argument.span)
                .with_help("write `@test` or `@test(integration)`"),
        );
        Ok(false)
    }

    /// `@json(…)` before a struct's field or an enum's variant; any other
    /// attribute there is E0210.
    pub(super) fn member_attributes(&mut self) -> PResult<Vec<Attribute>> {
        let mut out = Vec::new();
        while self.at(&TokenKind::At) {
            let (name, span) = self.attribute()?;
            if name == JSON {
                out.push(self.option_attribute(name, span)?);
            } else {
                let message = format!("`@{name}` can't go before a field or a variant");
                self.error(
                    Diagnostic::error("E0210", message, span)
                        .with_help("only `@json(…)` goes before a field or a variant"),
                );
            }
        }
        Ok(out)
    }

    /// After `@name`, an optional `(arg, name = "text", …)`.
    fn option_attribute(&mut self, name: String, span: Span) -> PResult<Attribute> {
        let at = span.start;
        let name_span = Span::new(at + 1, span.end);
        let mut args = Vec::new();
        if self.at(&TokenKind::LParen) {
            let open = self.bump();
            args = self.comma_list(open, TokenKind::RParen, |p| {
                let name = p.ident("an option's name")?;
                let mut value = None;
                if p.eat(&TokenKind::Eq) {
                    let TokenKind::Str(text) = p.peek() else {
                        return Err(p.expected("a string, as in `rename = \"key\"`"));
                    };
                    let text = text.clone();
                    value = Some((text, p.bump()));
                }
                Ok(AttributeArg { name, value })
            })?;
        }
        Ok(Attribute {
            name: Ident {
                name,
                span: name_span,
            },
            args,
            span: Span::new(at, self.prev_end()),
        })
    }

    /// `@name`: the name and its span.
    fn attribute(&mut self) -> PResult<(String, Span)> {
        let at = self.bump();
        let name = self.ident("attribute name")?;
        Ok((name.name, Span::new(at.start, name.span.end)))
    }

    /// E0210 for an attribute `@name` that isn't one, or not here.
    fn unknown_attribute(&mut self, name: &str, span: Span) {
        let message = format!("unknown attribute `@{name}`");
        self.error(Diagnostic::error("E0210", message, span).with_help(
            "the attributes are `@test` before a function, `@caller_location` before a function or a method, and `@json(…)` before a struct, an enum, a field or a variant",
        ));
    }
}

#[cfg(test)]
mod tests {
    use crate::parser::test_util::{errors, program};

    #[test]
    fn test_marks_a_function() {
        assert_eq!(
            program("@test\nfun adds() { }"),
            "(@test fun adds () void (block))"
        );
        assert_eq!(
            program("@test private fun adds() { }"),
            "(@test private fun adds () void (block))"
        );
        assert_eq!(
            program("@test(integration)\nfun real() { }"),
            "(@test(integration) fun real () void (block))"
        );
        // `test` stays an ordinary name.
        assert_eq!(program("fun test() { }"), "(fun test () void (block))");
        assert_eq!(errors("@test(unit) fun t() { }"), [("E0210", "unit")]);
    }

    #[test]
    fn caller_location_marks_a_function_or_a_method() {
        use crate::ast::Item;
        use crate::parser::test_util::parse_src;
        let items = parse_src("@caller_location fun f() { }\nimpl P { @caller_location fun g(self) { } fun h(self) { } }")
            .unwrap_or_else(|d| panic!("{d:?}"))
            .items;
        let [Item::Fun(f), Item::Impl(i)] = items.as_slice() else {
            panic!("{items:?}")
        };
        assert!(f.caller_location.is_some());
        assert!(i.methods[0].caller_location.is_some() && i.methods[1].caller_location.is_none());
        assert_eq!(
            errors("@caller_location struct S { }"),
            [("E0210", "@caller_location")]
        );
        assert_eq!(
            errors("impl P { @test fun g(self) { } }"),
            [("E0210", "@test")]
        );
    }

    #[test]
    fn unknown_attributes_and_misplaced_tests_are_e0210() {
        assert_eq!(errors("@inline fun f() { }"), [("E0210", "@inline")]);
        assert_eq!(errors("@test struct S { }"), [("E0210", "@test")]);
        assert_eq!(
            errors("@test extern fun abs(x: i32): i32;"),
            [("E0210", "@test")]
        );
    }

    #[test]
    fn json_options_go_before_types_fields_and_variants() {
        assert_eq!(
            program(
                "@json(case = \"camel\")\nstruct R { @json(rename = \"k\", omit_none) a: i64, b: i64 }"
            ),
            "(@json(case \"camel\") struct R (@json(rename \"k\" omit_none) a i64) (b i64))"
        );
        assert_eq!(
            program(
                "@json(tag = \"type\") enum B { @json(other) U, @json(rename = \"t\") T(i64), V }"
            ),
            "(@json(tag \"type\") enum B (@json(other) U) (@json(rename \"t\") T i64) V)"
        );
        assert_eq!(
            errors("@json(skip) fun f() { }"),
            [("E0210", "@json(skip)")]
        );
        assert_eq!(errors("struct S { @test a: i64 }"), [("E0210", "@test")]);
        assert_eq!(
            errors("struct S { @json(rename = 3) a: i64 }"),
            [("E0201", "3")]
        );
        assert_eq!(errors("struct S { @json(rename a: i64 }"), [("E0201", "a")]);
    }
}
