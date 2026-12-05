//! `match` and `select`: one arm per line, a comma after each arm whose
//! body isn't a block.

use super::Printer;
use super::doc::{Doc, concat, text};
use crate::ast::{Arm, Expr, ExprKind, SelectArm, SelectKind};

impl Printer<'_> {
    /// `match s { arms }`, one arm per line; a comma after each arm but
    /// one whose body is a block — unless the next arm starts with `(` or
    /// `-`, which would continue the block as a call or a subtraction
    /// (`{ 1 } (a, _)`), so the output wouldn't parse back.
    pub(super) fn matching(&mut self, whole: &Expr, scrutinee: &Expr, arms: &[Arm]) -> Doc {
        let head = concat(vec![text("match "), self.cond(scrutinee), text(" ")]);
        let open = self.after_brace(scrutinee.span.end, whole.span.end);
        let inner = crate::span::Span::new(open, whole.span.end - 1);
        let seps: Vec<&'static str> = arms
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let continues = arms
                    .get(i + 1)
                    .map(|next| self.pattern(&next.pattern))
                    .is_some_and(|p| p.starts_with(['(', '-']));
                match a.body.kind {
                    ExprKind::Block(_) if !continues => "",
                    _ => ",",
                }
            })
            .collect();
        let arms = self.allowing(|p| {
            p.sequence(
                inner,
                arms,
                |_, a| a.span,
                |a| {
                    let i = arms
                        .iter()
                        .position(|x| std::ptr::eq(x, a))
                        .expect("an arm of this match");
                    seps[i]
                },
                |p, a| p.arm(a),
            )
        });
        concat(vec![head, self.braced(arms)])
    }

    fn arm(&mut self, a: &Arm) -> Doc {
        let mut parts = vec![text(self.pattern(&a.pattern))];
        if let Some(guard) = &a.guard {
            parts.push(text(" if "));
            parts.push(self.cond(guard));
        }
        parts.push(text(" => "));
        parts.push(self.expr(&a.body));
        concat(parts)
    }

    /// `select { arms }`, one arm per line, commas as in `match`.
    pub(super) fn selecting(&mut self, whole: &Expr, arms: &[SelectArm]) -> Doc {
        let open = self.after_brace(whole.span.start, whole.span.end);
        let inner = crate::span::Span::new(open, whole.span.end - 1);
        let arms = self.allowing(|p| {
            p.sequence(
                inner,
                arms,
                |_, a| a.span,
                |a| match a.body.kind {
                    ExprKind::Block(_) => "",
                    _ => ",",
                },
                |p, a| p.select_arm(a),
            )
        });
        concat(vec![text("select "), self.braced(arms)])
    }

    fn select_arm(&mut self, a: &SelectArm) -> Doc {
        let head = match &a.kind {
            SelectKind::Recv { binding, call } => concat(vec![
                text(format!("{} = ", self.ident(binding))),
                self.expr(call),
            ]),
            SelectKind::Send(call) => self.expr(call),
            SelectKind::After(ms) => concat(vec![text("after("), self.expr(ms), text(")")]),
            SelectKind::Default(_) => text("default"),
        };
        concat(vec![head, text(" => "), self.expr(&a.body)])
    }
}
