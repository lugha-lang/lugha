//! Types, patterns, type parameters and parameter lists: short pieces
//! printed as one string each, names copied from the source.

use super::Printer;
use super::doc::{Doc, list, text};
use crate::ast::{
    Bound, Ident, Param, Pattern, PatternKind, Receiver, Type, TypeKind, TypeParam, Visibility,
    VisibilityKind,
};
use crate::span::Span;

impl Printer<'_> {
    /// A written type with one space after `,` and `:`; `Self` stays `Self`.
    pub(super) fn ty(&self, t: &Type) -> String {
        if self.text(t.span) == "Self" {
            return "Self".to_string();
        }
        let types = |ts: &[Type]| ts.iter().map(|t| self.ty(t)).collect::<Vec<_>>().join(", ");
        match &t.kind {
            // `(fun(): T)[]`: without the parentheses `[]` is the return type's.
            TypeKind::Array(inner) if matches!(inner.kind, TypeKind::Fun(..)) => {
                format!("({})[]", self.ty(inner))
            }
            TypeKind::Array(inner) => format!("{}[]", self.ty(inner)),
            TypeKind::Option(inner) => format!("Option<{}>", self.ty(inner)),
            TypeKind::Applied(applied) => {
                let mut out = match &applied.module {
                    Some(m) => format!("{}.", self.ident(m)),
                    None => String::new(),
                };
                out.push_str(&self.ident(&applied.name));
                if !applied.args.is_empty() {
                    out.push_str(&format!("<{}>", types(&applied.args)));
                }
                out
            }
            TypeKind::Tuple(elements) => format!("({})", types(elements)),
            TypeKind::Fun(params, ret) => {
                let ret = ret.as_ref().map(|r| format!(": {}", self.ty(r)));
                format!("fun({}){}", types(params), ret.unwrap_or_default())
            }
            // A keyword or a name: one token.
            _ => self.name(t.span),
        }
    }

    /// An identifier as written.
    /// A literal as written. A multiline string's later lines move with
    /// the line it starts on, so its margin moves with its text.
    pub(super) fn literal(&self, span: Span) -> Doc {
        let written = self.text(span);
        // Only a block (`"""`, `r"""`, `r#"""`) spans lines: no other literal can.
        if !written.contains('\n') {
            return text(written);
        }
        let line = &self.src[self.src[..span.start].rfind('\n').map_or(0, |i| i + 1)..];
        let base = line.len() - line.trim_start_matches([' ', '\t']).len();
        let mut lines = written
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string());
        let first = lines.next().unwrap_or_default();
        Doc::Block {
            first,
            rest: lines.collect(),
            base,
        }
    }

    pub(super) fn ident(&self, i: &Ident) -> String {
        self.name(i.span)
    }

    /// A pattern; an or-pattern nested in another keeps its parentheses.
    pub(super) fn pattern(&self, p: &Pattern) -> String {
        let all = |ps: &[Pattern]| ps.iter().map(|p| self.pattern(p)).collect::<Vec<_>>();
        match &p.kind {
            PatternKind::Wildcard => "_".to_string(),
            PatternKind::Binding(name) => self.ident(name),
            PatternKind::Variant(name, None) => format!(".{}", self.ident(name)),
            PatternKind::Variant(name, Some(slots)) => {
                format!(".{}({})", self.ident(name), all(slots).join(", "))
            }
            PatternKind::Int { .. } | PatternKind::Bool(_) => self.name(p.span),
            PatternKind::Str(_) => self.text(p.span).to_string(),
            PatternKind::Type(name, ty) => {
                let name = name.as_ref().map_or("_".to_string(), |n| self.ident(n));
                format!("{name}: {}", self.ty(ty))
            }
            PatternKind::Tuple(elements) => format!("({})", all(elements).join(", ")),
            PatternKind::Or(alternatives) => alternatives
                .iter()
                .map(|a| match a.kind {
                    PatternKind::Or(_) => format!("({})", self.pattern(a)),
                    _ => self.pattern(a),
                })
                .collect::<Vec<_>>()
                .join(" | "),
            PatternKind::Mut(inner) => format!("mut {}", self.pattern(inner)),
            PatternKind::Char(_) => self.text(p.span).to_string(),
            PatternKind::Range { lo, hi, inclusive } => {
                let op = if *inclusive { "..=" } else { ".." };
                format!("{}{op}{}", self.pattern(lo), self.pattern(hi))
            }
            PatternKind::Const(name) => format!("== {}", self.text(name.span)),
            PatternKind::Struct(sp) => {
                let mut name = match &sp.module {
                    Some(m) => format!("{}.", self.ident(m)),
                    None => String::new(),
                };
                name.push_str(&self.ident(&sp.name));
                if let Some(args) = &sp.args {
                    name.push_str(&self.written_args(args));
                }
                let mut fields: Vec<String> = (0..sp.fields.len())
                    .map(|i| {
                        let (field, pattern) = &sp.fields[i];
                        match sp.is_shorthand(i) {
                            true => self.pattern(pattern),
                            false => format!("{}: {}", self.ident(field), self.pattern(pattern)),
                        }
                    })
                    .collect();
                if sp.rest {
                    fields.push("..".to_string());
                }
                match fields.is_empty() {
                    true => format!("{name} {{}}"),
                    false => format!("{name} {{ {} }}", fields.join(", ")),
                }
            }
        }
    }

    /// `<T: Eq + Ord, U>`, or nothing.
    pub(super) fn type_params(&self, params: &[TypeParam]) -> String {
        if params.is_empty() {
            return String::new();
        }
        let shown: Vec<String> = params
            .iter()
            .map(|p| match p.bounds.as_slice() {
                [] => self.ident(&p.name),
                bounds => {
                    let bounds: Vec<String> = bounds.iter().map(|b| self.bound(b)).collect();
                    format!("{}: {}", self.ident(&p.name), bounds.join(" + "))
                }
            })
            .collect();
        format!("<{}>", shown.join(", "))
    }

    pub(super) fn bound(&self, b: &Bound) -> String {
        // A function type as a bound prints as written: `fun(A): R`, and
        // `fun(A)` for a result of `()`.
        if b.module.is_none()
            && b.name.name.starts_with("$Fun")
            && let Some((ret, params)) = b.args.split_last()
        {
            let unit = matches!(&ret.kind, crate::ast::TypeKind::Tuple(ts) if ts.is_empty());
            let ret = (!unit).then(|| Box::new(ret.clone()));
            let fun = Type {
                kind: crate::ast::TypeKind::Fun(params.to_vec(), ret),
                span: b.span,
            };
            return self.ty(&fun);
        }
        let mut out = match &b.module {
            Some(m) => format!("{}.", self.ident(m)),
            None => String::new(),
        };
        out.push_str(&self.ident(&b.name));
        if !b.args.is_empty() {
            let args: Vec<String> = b.args.iter().map(|t| self.ty(t)).collect();
            out.push_str(&format!("<{}>", args.join(", ")));
        }
        out
    }

    /// `(self, a: T, …)`, broken one per line when too long.
    pub(super) fn params(&self, receiver: Option<Receiver>, params: &[Param]) -> Doc {
        let mut items: Vec<Doc> = receiver
            .map(|r| text(if r.mutable { "mut self" } else { "self" }))
            .into_iter()
            .collect();
        items.extend(params.iter().map(|p| {
            // `out`, `ptr` or `mut` before an extern's parameter.
            let mode = p
                .mode
                .map_or(String::new(), |(m, _)| format!("{} ", m.word()));
            // `direct` or `spawned` before an extern callback's `fun`.
            let run = p
                .run
                .map_or(String::new(), |(r, _)| format!("{} ", r.word()));
            text(format!(
                "{mode}{}: {run}{}",
                self.ident(&p.name),
                self.ty(&p.ty)
            ))
        }));
        let kept = self.kept(params.last().map(|p| p.ty.span.end));
        list("(", items, ")", kept)
    }

    /// `: T`, or nothing for `void`.
    pub(super) fn ret(&self, ret: &Option<Type>) -> String {
        ret.as_ref()
            .map(|t| format!(": {}", self.ty(t)))
            .unwrap_or_default()
    }
}

/// `private `, `public ` or nothing.
pub(super) fn visibility(v: Option<Visibility>) -> &'static str {
    match v.map(|v| v.kind) {
        Some(VisibilityKind::Private) => "private ",
        Some(VisibilityKind::Public) => "public ",
        None => "",
    }
}
