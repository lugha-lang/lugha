//! Conditional patterns: `if let`, `while let`
//! and `let … else` test one pattern, typed as a `match` arm's, with no
//! exhaustiveness check; a `let … else` block must leave (E0429), and a
//! pattern that matches every value is W0109.

use super::expr::Expect;
use super::patterns::Bindings;
use super::{Binding, Checker, Type, errors};
use crate::ast::{Block, Expr, IfLet, Pattern};

impl Checker {
    /// `pattern` against `scrutinee`'s type, giving its bindings; W0109
    /// if it matches every value, `form` naming the statement.
    fn tested(&mut self, pattern: &Pattern, scrutinee: &Expr, form: &str) -> Bindings {
        let ty = self.value(scrutinee, None);
        let mut bindings = Bindings::new();
        self.tested_warned(pattern, &ty, &mut bindings, form);
        bindings
    }

    /// A conditional pattern typed against `ty`, with W0109 when it can't
    /// fail. A pattern with errors isn't judged: its broken parts match
    /// anything, so it would look as if it can't fail.
    fn tested_warned(&mut self, pattern: &Pattern, ty: &Type, b: &mut Bindings, form: &str) {
        let before = self.diagnostics.len();
        let pats = self.tested_pattern(pattern, ty, b);
        let broken = self.diagnostics[before..]
            .iter()
            .any(|d| d.severity == crate::diagnostic::Severity::Error);
        if broken || matches!(ty, Type::Error | Type::Never) {
            return;
        }
        let pats: Vec<_> = pats.into_iter().map(|(p, _)| p).collect();
        if self.match_every(&pats, ty) {
            self.report(errors::always_matches(form, pattern.span));
        }
    }

    /// Declares `bindings` in the current scope; `mut` ones are mutable.
    fn declare_bindings(&mut self, bindings: &Bindings) {
        for (name, ty, mutable) in bindings {
            let binding = match mutable {
                true => Binding::Let { mutable: true },
                false => Binding::Pattern,
            };
            self.declare(name, ty.clone(), binding);
        }
    }

    /// `if let pattern = scrutinee { then } [else …]`: like `if`, with the
    /// bindings in scope in `then` only.
    pub(super) fn if_let(&mut self, expr: &Expr, parts: &IfLet, expect: Option<&Expect>) -> Type {
        let (then, else_) = (&parts.then, parts.else_.as_deref());
        let bindings = self.tested(&parts.pattern, &parts.scrutinee, "if let");
        self.push();
        self.declare_bindings(&bindings);
        let then_ty = match else_ {
            Some(_) => self.block(then, expect),
            None => self.block(then, None),
        };
        self.unused(&bindings);
        self.pop();
        let Some(else_expr) = else_ else {
            return Type::Unit;
        };
        let else_ty = self.expr(else_expr, expect);
        self.join_branches(expr, then, then_ty, else_expr, else_ty)
    }

    /// `while let pattern = scrutinee { body }`: a loop body with the
    /// bindings in scope.
    pub(super) fn while_let(&mut self, pattern: &Pattern, scrutinee: &Expr, body: &Block) {
        let bindings = self.tested(pattern, scrutinee, "while let");
        self.push();
        self.declare_bindings(&bindings);
        self.loop_body(body);
        self.unused(&bindings);
        self.pop();
    }

    /// `let pattern = init else { … };`: the `else` block must leave
    /// (E0429); the bindings stay in scope for the rest of the block.
    pub(super) fn let_else(&mut self, pattern: &Pattern, init: &Expr, else_: Option<&Block>) {
        let ty = self.value(init, None);
        let mut bindings = Bindings::new();
        // Without `else`, a destructuring: its names may hide a constant.
        match else_ {
            Some(else_) => {
                self.tested_warned(pattern, &ty, &mut bindings, "let … else");
                let finished = self.block(else_, None);
                if !matches!(finished, Type::Never | Type::Error) {
                    self.report(errors::let_else_finishes(else_.span));
                }
            }
            // `let (a, b) = t;`: the pattern must always match (E0433).
            None => {
                let pats = self.arm_pattern(pattern, &ty, &mut bindings);
                let pats: Vec<_> = pats.into_iter().map(|(p, _)| p).collect();
                self.always_matches(&pats, &ty, pattern.span);
            }
        }
        self.declare_bindings(&bindings);
    }
}

#[cfg(test)]
mod tests {
    use crate::check::Type;
    use crate::check::test_util::{diagnostics_or_warnings, errors, let_type, ok};

    fn codes(body: &str) -> Vec<&'static str> {
        let src = format!("fun f(): i64 {{ {body} 0 }}\nfun main() {{}}");
        let found = errors(&src).into_iter().map(|(c, _)| c);
        found.filter(|c| c.starts_with('E')).collect()
    }

    #[test]
    fn bindings_live_where_they_should() {
        ok(
            "fun main(console: Console) { let o = Some(1); if let .Some(n) = o { console.println(n); } }",
        );
        ok(
            "fun main(console: Console) { let mut xs = [1]; while let .Some(x) = xs.pop() { console.println(x); } }",
        );
        ok("fun f(o: Option<i64>): i64 { let .Some(n) = o else { return 0; }; n }\nfun main() {}");
        assert_eq!(
            codes("let o = Some(1); if let .Some(n) = o { } else { debug(n); }"),
            ["E0301"]
        );
    }

    #[test]
    fn if_let_with_else_is_a_value() {
        let src =
            "fun main() { let o = Some(2); let v = if let .Some(n) = o { n * 2 } else { 0 }; }";
        assert_eq!(let_type(src, "v"), Type::I64);
        ok("fun main() { let o = Some(2); if let .Some(mut n) | .Some(mut n) = o { n += 1; } }");
        assert_eq!(
            codes("let o = Some(1); if let .Some(\"x\") = o { }"),
            ["E0403"]
        );
    }

    #[test]
    fn a_let_else_block_must_leave() {
        assert_eq!(
            codes("let o = Some(1); let .Some(n) = o else { debug(1); };"),
            ["E0429"]
        );
        ok(
            "fun f(): i64 { let o = Some(1); let .Some(n) = o else { panic(\"no\"); }; n }\nfun main() {}",
        );
        ok(
            "fun f(): i64 { let o = Some(1); let .Some(n) = o else { return 1; }; n }\nfun main() {}",
        );
        ok("fun main() { for x of [1] { let 0 = x else { continue; }; } }");
    }

    #[test]
    fn a_pattern_that_always_matches_is_w0109() {
        let w = |body: &str| {
            let src =
                format!("enum One {{ A(i64) }}\nenum Two {{ X, Y }}\nfun main() {{ {body} }}");
            let found = diagnostics_or_warnings(&src)
                .into_iter()
                .filter(|d| d.code == "W0109");
            let text =
                |d: &crate::diagnostic::Diagnostic| src[d.span.start..d.span.end].to_string();
            found.map(|d| (d.code, text(&d))).collect::<Vec<_>>()
        };
        for (body, at) in [
            ("let n = 1; if let x = n { debug(x); }", "x"),
            (
                "let t = (1, 2); if let (a, _) = t { debug(a); } else { }",
                "(a, _)",
            ),
            ("let n = 1; while let x = n { debug(x); break; }", "x"),
            ("let n = 1; let x = n else { return; }; debug(x);", "x"),
            ("let e = Two.X; if let .X | .Y = e { }", ".X | .Y"),
            ("let o = One.A(1); if let .A(v) = o { debug(v); }", ".A(v)"),
        ] {
            assert_eq!(w(body), [("W0109", at.to_string())], "{body}");
        }
        for body in [
            "let o = Some(1); if let .Some(x) = o { debug(x); }",
            "let e = Two.X; let .X = e else { return; };",
            "if let x = nope { debug(x); }",
            "let o = Some(1); if let .Nope(x) = o { debug(x); }",
            "let n = 1; match n { x => debug(x) }",
        ] {
            assert!(w(body).is_empty(), "{body}: {:?}", w(body));
        }
    }
}
