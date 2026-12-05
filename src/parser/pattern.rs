//! `match` expressions, their patterns and guards.

use super::{PResult, Parser};
use crate::ast::{Arm, Expr, ExprKind, Pattern, PatternKind};
use crate::diagnostic::Diagnostic;
use crate::lexer::TokenKind;
use crate::span::Span;

impl Parser<'_> {
    /// `match cond { pattern => expr, … }`. A `,` is optional after an arm
    /// whose body is a block.
    pub(super) fn match_expr(&mut self) -> PResult<Expr> {
        self.nested(|p| {
            let start = p.bump().start;
            // `match s { c: Circle => … }`: the `{` opens the arms.
            let saved = std::mem::replace(&mut p.scrutinee, true);
            let scrutinee = p.cond();
            p.scrutinee = saved;
            let scrutinee = scrutinee?;
            let open = p.expect(&TokenKind::LBrace)?;
            let mut arms = Vec::new();
            loop {
                if p.eat(&TokenKind::RBrace) {
                    break;
                }
                if p.at(&TokenKind::Eof) {
                    p.close(open, &TokenKind::RBrace)?;
                }
                let arm = match p.arm() {
                    Ok(arm) => arm,
                    Err(_) => {
                        // Skip to the next arm so one bad arm reports one error.
                        p.sync_arm();
                        continue;
                    }
                };
                let block_body = matches!(arm.body.kind, ExprKind::Block(_));
                arms.push(arm);
                if !p.eat(&TokenKind::Comma) && !block_body {
                    p.close(open, &TokenKind::RBrace)?;
                    break;
                }
            }
            Ok(p.mk(start, ExprKind::Match(Box::new(scrutinee), arms)))
        })
    }

    /// Skips past the next `,` at this nesting level, or up to the `}` that
    /// closes the `match`.
    pub(super) fn sync_arm(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                TokenKind::Eof => return,
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RBrace if depth == 0 => return,
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    depth = depth.saturating_sub(1);
                }
                TokenKind::Comma if depth == 0 => {
                    self.bump();
                    return;
                }
                _ => {}
            }
            self.bump();
        }
    }

    fn arm(&mut self) -> PResult<Arm> {
        let pattern = self.pattern()?;
        // A guard is a condition: `if x == P { … } =>` would be ambiguous.
        let guard = if self.eat(&TokenKind::If) {
            Some(self.cond()?)
        } else {
            None
        };
        self.expect(&TokenKind::FatArrow)?;
        // A block body ends the arm at its `}`: `{ … }` then `.Ok(v) =>` is
        // the next arm, not a method call on the block.
        let body = if self.at(&TokenKind::LBrace) {
            let start = self.span().start;
            let block = self.block()?;
            self.mk(start, ExprKind::Block(block))
        } else if let Some(word) = leaving_word(self.peek()) {
            // `return`, `break` and `continue` are statements, so an arm that
            // leaves needs a block around them.
            let message = format!("expected expression, found `{word}`");
            let shown = if word == "return" { "return …" } else { word };
            let help = format!(
                "`{word}` is a statement; an arm that leaves is a block: `=> {{ {shown}; }}`"
            );
            let span = self.span();
            return Err(self.error(Diagnostic::error("E0201", message, span).with_help(help)));
        } else {
            self.expr()?
        };
        let span = Span::new(pattern.span.start, body.span.end);
        Ok(Arm {
            pattern,
            guard,
            body,
            span,
        })
    }

    /// One pattern: alternatives separated by `|`. Payload slots are
    /// patterns too, each a nesting level, so deep nesting is E0206 rather
    /// than a stack overflow.
    pub(super) fn pattern(&mut self) -> PResult<Pattern> {
        self.nested(|p| {
            let start = p.span().start;
            let first = p.alternative()?;
            if !p.at(&TokenKind::Pipe) {
                return Ok(first);
            }
            let mut alternatives = vec![first];
            while p.eat(&TokenKind::Pipe) {
                alternatives.push(p.alternative()?);
            }
            Ok(Pattern {
                kind: PatternKind::Or(alternatives),
                span: Span::new(start, p.prev_end()),
            })
        })
    }

    /// One alternative: `mut` before a binding, `( pattern )`, or a
    /// single pattern form.
    fn alternative(&mut self) -> PResult<Pattern> {
        let start = self.span().start;
        if self.eat(&TokenKind::Mut) {
            // Only a name binds: `mut n` or `mut c: Circle`.
            let names = matches!(self.peek(), TokenKind::Ident(n) if n != "_");
            let named = names && !matches!(self.peek_at(1), TokenKind::LParen);
            if !named {
                return Err(self.expected("a name to bind after `mut`"));
            }
            let inner = self.pattern_here()?;
            return Ok(Pattern {
                kind: PatternKind::Mut(Box::new(inner)),
                span: Span::new(start, self.prev_end()),
            });
        }
        if self.at(&TokenKind::LParen) {
            let open = self.bump();
            // `()`: the unit pattern, an empty tuple.
            if self.eat(&TokenKind::RParen) {
                return Ok(Pattern {
                    kind: PatternKind::Tuple(Vec::new()),
                    span: Span::new(start, self.prev_end()),
                });
            }
            let inner = self.pattern()?;
            if self.at(&TokenKind::Comma) {
                return self.tuple_pattern(start, open, inner);
            }
            self.close(open, &TokenKind::RParen)?;
            return Ok(inner);
        }
        self.pattern_here()
    }

    fn pattern_here(&mut self) -> PResult<Pattern> {
        let start = self.span().start;
        let kind = match self.peek().clone() {
            TokenKind::Ident(name) if name == "_" => {
                self.bump();
                match self.eat(&TokenKind::Colon) {
                    true => PatternKind::Type(None, self.ty()?),
                    false => PatternKind::Wildcard,
                }
            }
            TokenKind::Ident(_) if self.at_struct_pattern() => return self.struct_pattern(),
            TokenKind::Ident(_) if matches!(self.peek_at(1), TokenKind::Colon) => {
                // `c: Circle`: a type pattern.
                let name = self.ident("pattern")?;
                self.bump();
                PatternKind::Type(Some(name), self.ty()?)
            }
            TokenKind::Dot => {
                self.bump();
                let name = self.ident("a variant name after `.`")?;
                PatternKind::Variant(name, self.payload_slots()?)
            }
            TokenKind::Ident(_) if matches!(self.peek_at(1), TokenKind::LParen) => {
                // `Name(…)` without the dot: report it, then read it as the
                // variant it was meant to be so later errors still show.
                let name = self.ident("pattern")?;
                let message = "a variant in a pattern takes a leading dot";
                let help = format!("write `.{}(…)`", name.name);
                let d = Diagnostic::error("E0212", message, name.span).with_help(help);
                self.error(d);
                PatternKind::Variant(name, self.payload_slots()?)
            }
            TokenKind::Ident(_) => PatternKind::Binding(self.ident("pattern")?),
            TokenKind::Minus if matches!(self.peek_at(1), TokenKind::Int(_)) => {
                self.literal_or_range()?
            }
            TokenKind::Int(_) | TokenKind::Char(_) => self.literal_or_range()?,
            TokenKind::EqEq => {
                self.bump();
                PatternKind::Const(Box::new(self.constant_path()?))
            }
            TokenKind::Str(text) => {
                self.bump();
                PatternKind::Str(text)
            }
            TokenKind::True | TokenKind::False => {
                let value = self.at(&TokenKind::True);
                self.bump();
                PatternKind::Bool(value)
            }
            _ => return Err(self.expected("a pattern")),
        };
        Ok(Pattern {
            kind,
            span: Span::new(start, self.prev_end()),
        })
    }

    /// An integer or character literal, or a range from one to another:
    /// `-1`, `'a'`, `0..=9`, `'a'..'z'`.
    fn literal_or_range(&mut self) -> PResult<PatternKind> {
        let lo = self.range_end()?;
        let inclusive = match self.peek() {
            TokenKind::DotDotEq => true,
            TokenKind::DotDot => false,
            _ => return Ok(lo.kind),
        };
        self.bump();
        let hi = self.range_end()?;
        Ok(PatternKind::Range {
            lo: Box::new(lo),
            hi: Box::new(hi),
            inclusive,
        })
    }

    /// `-1`, `7` or `'a'`: a literal, or one end of a range.
    fn range_end(&mut self) -> PResult<Pattern> {
        let start = self.span().start;
        let negative = self.eat(&TokenKind::Minus);
        let kind = match *self.peek() {
            TokenKind::Int(value) => PatternKind::Int { value, negative },
            TokenKind::Char(c) if !negative => PatternKind::Char(c),
            _ => return Err(self.expected("an integer or a character")),
        };
        self.bump();
        Ok(Pattern {
            kind,
            span: Span::new(start, self.prev_end()),
        })
    }

    /// After `==`: a constant's name, `NAME` or `m.NAME`, as the expression
    /// reading it.
    fn constant_path(&mut self) -> PResult<Expr> {
        let start = self.span().start;
        let first = self.ident("a constant's name after `==`")?;
        let name = self.mk(start, ExprKind::Name(first.name));
        if !self.eat(&TokenKind::Dot) {
            return Ok(name);
        }
        let member = self.ident("a constant's name after `.`")?;
        Ok(self.mk(start, ExprKind::Field(Box::new(name), member)))
    }

    /// A variant pattern's `(p, …)`, if it has one.
    fn payload_slots(&mut self) -> PResult<Option<Vec<Pattern>>> {
        if !self.at(&TokenKind::LParen) {
            return Ok(None);
        }
        let open = self.bump();
        Ok(Some(
            self.comma_list(open, TokenKind::RParen, |p| p.pattern())?,
        ))
    }
}

/// The keyword of a statement that leaves, which can't be an arm's body
/// without a block.
fn leaving_word(kind: &TokenKind) -> Option<&'static str> {
    match kind {
        TokenKind::Return => Some("return"),
        TokenKind::Break => Some("break"),
        TokenKind::Continue => Some("continue"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::parser::test_util::{body, errors, expr};

    #[test]
    fn match_is_an_expression_with_flat_patterns() {
        assert_eq!(
            expr("match s { .Circle(r) => r * r, .Rect(w, _) => w, .Empty => 0.0, _ => 1.0 }"),
            "(match s (=> (.Circle r) (* r r)) (=> (.Rect w _) w) (=> .Empty 0.0) (=> _ 1.0))"
        );
        assert_eq!(
            expr("match n { 0 => \"zero\", -1 => \"minus\", _ => \"other\", }"),
            "(match n (=> 0 \"zero\") (=> -1 \"minus\") (=> _ \"other\"))"
        );
        assert_eq!(
            expr("match b { true => 1, false => 0 }"),
            "(match b (=> true 1) (=> false 0))"
        );
    }

    #[test]
    fn block_arms_need_no_comma_and_match_is_block_like() {
        assert_eq!(
            body("match x { .Some(v) => { f(v); } .None => {} } let y = 1;"),
            "(block (stmt (match x (=> (.Some v) (block (; (call f v)))) (=> .None (block)))) (let y 1))"
        );
        // The scrutinee is a condition: `Name {` ends it.
        assert_eq!(expr("match e { .A => 1 }"), "(match e (=> .A 1))");
    }

    #[test]
    fn patterns_nest_and_arms_take_guards() {
        assert_eq!(
            expr(
                "match s { .Some(.Circle(r)) if r > 1.0 => r, .Rect(_, .Some(1)) => 0.0, .Some(\"x\") => 1.0, .Some(-2) => 2.0, _ => 3.0 }"
            ),
            "(match s (=> (.Some (.Circle r)) (guard (> r 1.0)) r) (=> (.Rect _ (.Some 1)) 0.0) (=> (.Some \"x\") 1.0) (=> (.Some -2) 2.0) (=> _ 3.0))"
        );
        // On a thread of `lughac`'s main thread's size (8 MiB): a test
        // thread's 2 MiB is too close to the nesting limit's depth.
        let deep = || {
            let deep = format!(
                "fun t() {{ match x {{ {}y{} => 1 }} }}",
                ".S(".repeat(300),
                ")".repeat(300)
            );
            assert!(
                errors(&deep).iter().any(|(code, _)| *code == "E0206"),
                "{:?}",
                errors(&deep)
            );
        };
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(deep)
            .expect("a thread starts")
            .join()
            .expect("no overflow");
    }

    #[test]
    fn type_patterns_name_a_type_after_a_colon() {
        assert_eq!(
            expr("match s { c: Circle => 1, _: geo.Sq => 2, .Some(x: Stack<i64>) => 3, _ => 4 }"),
            "(match s (=> (: c Circle) 1) (=> (: _ (applied geo.Sq)) 2) (=> (.Some (: x (applied Stack i64))) 3) (=> _ 4))"
        );
        assert_eq!(errors("fun t() { match s { c: => 1 } }")[0].0, "E0201");
    }

    #[test]
    fn or_patterns_and_mut_bindings_parse() {
        assert_eq!(
            expr(
                "match s { .A | .B => 1, .Some(1 | 2) => 2, (.C | .D) => 3, .Some(mut n) => n, mut m => 0 }"
            ),
            "(match s (=> (| .A .B) 1) (=> (.Some (| 1 2)) 2) (=> (| .C .D) 3) (=> (.Some (mut n)) n) (=> (mut m) 0))"
        );
        assert_eq!(
            expr("match s { .Some(mut c: Circle) | .Some(mut c: Square) => 1 }"),
            "(match s (=> (| (.Some (mut (: c Circle))) (.Some (mut (: c Square)))) 1))"
        );
        for bad in ["mut 1", "mut A(x)", "A |", "mut _"] {
            let src = format!("fun t() {{ match s {{ {bad} => 1 }} }}");
            assert_eq!(errors(&src)[0].0, "E0201", "{bad}");
        }
    }

    #[test]
    fn variants_take_a_dot_and_bare_names_bind() {
        assert_eq!(
            expr("match s { .Some(.Empty) => 1, .Some(x) => x, other => 0 }"),
            "(match s (=> (.Some .Empty) 1) (=> (.Some x) x) (=> other 0))"
        );
        // A block body ends the arm: `.Ok` begins the next one.
        assert_eq!(
            expr("match r { .Err(e) => { f(e) } .Ok(v) => v }"),
            "(match r (=> (.Err e) (block (call f e))) (=> (.Ok v) v))"
        );
        assert_eq!(
            errors("fun t() { match o { Some(x) => x, None => 0 } }"),
            [("E0212", "Some")]
        );
        assert_eq!(
            errors("fun t() { if let Ok(.Some(n)) = r { } }"),
            [("E0212", "Ok")]
        );
        assert_eq!(errors("fun t() { match o { . => 0 } }")[0].0, "E0201");
    }

    #[test]
    fn characters_ranges_and_constants_are_patterns() {
        assert_eq!(
            expr("match c { 'a' | '\\n' => 1, '0'..='9' => 2, 'a'..'z' => 3, _ => 4 }"),
            "(match c (=> (| 'a' '\\n') 1) (=> (..= '0' '9') 2) (=> (.. 'a' 'z') 3) (=> _ 4))"
        );
        assert_eq!(
            expr("match n { -9..=-1 => 1, 0..10 => 2, .Some(== LIMIT) => 3, == m.MAX => 4 }"),
            "(match n (=> (..= -9 -1) 1) (=> (.. 0 10) 2) (=> (.Some (== LIMIT)) 3) (=> (== m.MAX) 4))"
        );
        for bad in ["==", "== 1", "1..", "'a'..=x", "-'a'"] {
            let src = format!("fun t() {{ match s {{ {bad} => 1 }} }}");
            assert_eq!(errors(&src)[0].0, "E0201", "{bad}");
        }
    }

    #[test]
    fn an_arm_that_leaves_is_told_to_be_a_block() {
        for (word, shown) in [
            ("return 0", "{ return …; }"),
            ("break", "{ break; }"),
            ("continue", "{ continue; }"),
        ] {
            let src = format!("fun t() {{ match x {{ .None => {word}, _ => 1 }} }}");
            let diags = super::super::test_util::parse_src(&src).expect_err("an error");
            assert_eq!(diags[0].code, "E0201", "{word}");
            let help = diags[0].help.clone().unwrap_or_default();
            assert!(help.contains(shown), "{word}: {help}");
        }
    }

    #[test]
    fn malformed_arms_are_e0201_and_parsing_continues() {
        assert_eq!(
            errors("fun t() { match x { A 1, .B => 2 } let y = ; }"),
            [("E0201", "1"), ("E0201", ";")]
        );
        assert_eq!(
            errors("fun t() { match x { 1.5 => 0 } }"),
            [("E0201", "1.5")]
        );
    }
}
