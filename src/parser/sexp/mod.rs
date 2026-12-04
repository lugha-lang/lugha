//! S-expression printer for the AST, used by tests and `--emit=ast`.
//!
//! Ids and spans are omitted so the output only changes when the tree's
//! shape does.

mod item;

pub use item::program;

use item::{qualified, ty};

use crate::ast::{
    Block, Expr, ExprKind, ForIter, Part, Pattern, PatternKind, SelectArm, SelectKind, Stmt,
    StmtKind, UnOp, spawned_call,
};

/// Prints one block: `(block stmt… tail)`.
pub fn block(block: &Block) -> String {
    let mut parts = vec!["block".to_string()];
    parts.extend(block.stmts.iter().map(stmt));
    parts.extend(block.tail.iter().map(|tail| expr(tail)));
    format!("({})", parts.join(" "))
}

fn stmt(s: &Stmt) -> String {
    match &s.kind {
        StmtKind::Let {
            mutable,
            name,
            ty: annotation,
            init,
        } => {
            let m = if *mutable { " mut" } else { "" };
            let t = annotation
                .as_ref()
                .map(|t| format!(" {}", ty(t)))
                .unwrap_or_default();
            format!("(let{m} {}{t} {})", name.name, expr(init))
        }
        StmtKind::Assign {
            op, place, value, ..
        } => {
            format!("({} {} {})", op.symbol(), expr(place), expr(value))
        }
        StmtKind::Expr {
            expr: e,
            semicolon: true,
        } => format!("(; {})", expr(e)),
        StmtKind::Expr {
            expr: e,
            semicolon: false,
        } => format!("(stmt {})", expr(e)),
        StmtKind::While { label, cond, body } => {
            format!("(while{} {} {})", lbl(label), expr(cond), block(body))
        }
        StmtKind::Defer(inner) => format!("(defer {})", stmt(inner)),
        StmtKind::WhileLet {
            label,
            pattern: p,
            scrutinee,
            body,
        } => format!(
            "(while-let{} {} {} {})",
            lbl(label),
            pattern(p),
            expr(scrutinee),
            block(body)
        ),
        StmtKind::LetElse {
            pattern: p,
            init,
            else_,
        } => match else_ {
            Some(e) => format!("(let-else {} {} {})", pattern(p), expr(init), block(e)),
            None => format!("(let-pat {} {})", pattern(p), expr(init)),
        },
        StmtKind::For {
            label,
            var,
            iter,
            body,
        } => {
            let iter = match iter {
                ForIter::Range {
                    start,
                    end,
                    inclusive,
                } => {
                    let op = if *inclusive { "range=" } else { "range" };
                    format!("({op} {} {})", expr(start), expr(end))
                }
                ForIter::Array(xs) => format!("(of {})", expr(xs)),
                ForIter::MutOf(xs) => format!("(of-mut {})", expr(xs)),
            };
            format!("(for{} {} {iter} {})", lbl(label), var.name, block(body))
        }
        StmtKind::Return(Some(value)) => format!("(return {})", expr(value)),
        StmtKind::Return(None) => "(return)".into(),
        StmtKind::Break { label, value } => {
            let value = value.as_ref().map(|v| format!(" {}", expr(v)));
            format!("(break{}{})", lbl(label), value.unwrap_or_default())
        }
        StmtKind::Continue { label } => format!("(continue{})", lbl(label)),
    }
}

/// A loop's or jump's label as printed: ` name:`, or nothing.
fn lbl(label: &Option<crate::ast::Ident>) -> String {
    label
        .as_ref()
        .map(|l| format!(" {}:", l.name))
        .unwrap_or_default()
}

/// Prints one expression.
pub fn expr(expr: &Expr) -> String {
    let plain = bare(expr);
    match &expr.type_args {
        Some(written) => {
            let args: Vec<String> = written
                .args
                .iter()
                .map(|a| a.as_ref().map_or("_".to_string(), self::ty))
                .collect();
            format!("(targs {plain} {})", args.join(" "))
        }
        None => plain,
    }
}

/// `expr` without its written type arguments.
fn bare(expr: &Expr) -> String {
    let list = |head: &str, items: &[&Expr]| {
        let mut parts = vec![head.to_string()];
        parts.extend(items.iter().map(|e| self::expr(e)));
        format!("({})", parts.join(" "))
    };
    match &expr.kind {
        ExprKind::Int(value) => value.to_string(),
        ExprKind::Float(value) => format!("{value:?}"),
        ExprKind::Char(code) => char_text(*code),
        ExprKind::Str(value) => format!("{value:?}"),
        ExprKind::Interp(parts, tag) => {
            let shown: Vec<String> = parts
                .iter()
                .map(|p| match p {
                    Part::Text(t) => format!("{t:?}"),
                    Part::Expr(e, None) => self::expr(e),
                    Part::Expr(e, Some(f)) => format!("(fmt {} {:?})", self::expr(e), f.text),
                })
                .collect();
            match tag {
                Some(t) => format!("(interp:{} {})", t.name, shown.join(" ")),
                None => format!("(interp {})", shown.join(" ")),
            }
        }
        ExprKind::Format(call) => {
            let mut parts = vec![format!("(format {:?}", call.template)];
            parts.extend(call.args.iter().map(self::expr));
            format!("{})", parts.join(" "))
        }
        ExprKind::Bool(value) => value.to_string(),
        ExprKind::Name(name) => name.clone(),
        ExprKind::Unary(UnOp::Neg, e) => list("neg", &[e]),
        ExprKind::Unary(UnOp::Not, e) => list("not", &[e]),
        ExprKind::Unary(UnOp::BitNot, e) => list("bitnot", &[e]),
        ExprKind::Try(e) => list("?", &[e]),
        ExprKind::Binary(op, _, l, r) => list(op.symbol(), &[l, r]),
        ExprKind::Cast(e, t) => format!("(as {} {})", self::expr(e), ty(t)),
        ExprKind::Call(callee, args) => {
            let mut items = vec![&**callee];
            items.extend(args.iter());
            list("call", &items)
        }
        ExprKind::Index(base, _, index) => list("index", &[base, index]),
        ExprKind::Closure(c) => {
            let params: Vec<String> = c
                .params
                .iter()
                .map(|(n, t)| format!("({} {})", n.name, t.as_ref().map_or("_".into(), ty)))
                .collect();
            let ret = c.ret.as_ref().map_or("_".into(), ty);
            format!("(closure ({}) {ret} {})", params.join(" "), block(&c.body))
        }
        ExprKind::Field(base, field) => format!("(. {} {})", self::expr(base), field.name),
        // Braces only a collection can take: entries or items as written.
        ExprKind::StructLit(lit) if lit.collection.as_ref().is_some_and(|c| !c.as_fields) => {
            let c = lit.collection.as_ref().expect("checked by the guard");
            let elements: String = c
                .elements
                .iter()
                .map(|(k, v)| match v {
                    Some(v) => format!(" (: {} {})", self::expr(k), self::expr(v)),
                    None => format!(" {}", self::expr(k)),
                })
                .collect();
            format!(
                "(collection {}{elements})",
                qualified(&lit.module, &lit.name)
            )
        }
        ExprKind::StructLit(lit) => {
            let fields: String = lit
                .fields
                .iter()
                .enumerate()
                .map(|(i, (f, v))| match lit.is_shorthand(i) {
                    true => format!(" {}", f.name),
                    false => format!(" ({} {})", f.name, self::expr(v)),
                })
                .collect();
            let base = lit
                .base
                .as_ref()
                .map_or(String::new(), |b| format!(" (.. {})", self::expr(b)));
            format!(
                "(struct-lit {}{fields}{base})",
                qualified(&lit.module, &lit.name)
            )
        }
        ExprKind::Array(elements) => list("array", &elements.iter().collect::<Vec<_>>()),
        ExprKind::Tuple(elements) => list("tuple", &elements.iter().collect::<Vec<_>>()),
        ExprKind::Repeat(value, count) => list("repeat", &[value, count]),
        ExprKind::Pass(mode, place) => list(mode.word(), &[place]),
        ExprKind::Loop { label, body } => format!("(loop{} {})", lbl(label), block(body)),
        ExprKind::If { cond, then, else_ } => {
            let otherwise = else_
                .as_ref()
                .map(|e| format!(" {}", self::expr(e)))
                .unwrap_or_default();
            format!("(if {} {}{otherwise})", self::expr(cond), block(then))
        }
        ExprKind::IfLet(parts) => {
            let otherwise = parts
                .else_
                .as_ref()
                .map(|e| format!(" {}", self::expr(e)))
                .unwrap_or_default();
            format!(
                "(if-let {} {} {}{otherwise})",
                pattern(&parts.pattern),
                self::expr(&parts.scrutinee),
                block(&parts.then)
            )
        }
        ExprKind::Block(b) => block(b),
        ExprKind::Match(scrutinee, arms) => {
            let arms: String = arms
                .iter()
                .map(|a| {
                    let guard = a
                        .guard
                        .as_ref()
                        .map(|g| format!(" (guard {})", self::expr(g)))
                        .unwrap_or_default();
                    format!(
                        " (=> {}{guard} {})",
                        pattern(&a.pattern),
                        self::expr(&a.body)
                    )
                })
                .collect();
            format!("(match {}{arms})", self::expr(scrutinee))
        }
        ExprKind::Spawn(None, closure) => {
            format!("(spawn {})", self::expr(spawned_call(closure)))
        }
        ExprKind::Spawn(Some(scope), closure) => format!(
            "(spawn {} {})",
            self::expr(scope),
            self::expr(spawned_call(closure))
        ),
        ExprKind::Scope(scope) => format!("(scope {} {})", scope.name.name, block(&scope.body)),
        ExprKind::Shield(b) => {
            let (within, body) = crate::ast::shield_parts(b);
            format!("(shield {} {})", self::expr(within), block(body))
        }
        ExprKind::Select(arms) => {
            let arms: String = arms.iter().map(|a| format!(" {}", select_arm(a))).collect();
            format!("(select{arms})")
        }
    }
}

/// `(recv m inbox body)`, `(send out 42 body)`, `(after 500 body)`, `(default body)`.
fn select_arm(arm: &SelectArm) -> String {
    let body = self::expr(&arm.body);
    let args = |call: &Expr| match &call.kind {
        ExprKind::Call(_, args) => args.iter().map(|a| format!(" {}", self::expr(a))).collect(),
        _ => String::new(),
    };
    let chan = arm.kind.channel().map(self::expr).unwrap_or_default();
    match &arm.kind {
        SelectKind::Recv { binding, .. } => format!("(recv {} {chan} {body})", binding.name),
        SelectKind::Send(call) => format!("(send {chan}{} {body})", args(call)),
        SelectKind::After(ms) => format!("(after {} {body})", self::expr(ms)),
        SelectKind::Default(_) => format!("(default {body})"),
    }
}

/// A character as its literal: `'a'`, `'\n'`.
fn char_text(c: u32) -> String {
    format!("{:?}", char::from_u32(c).unwrap_or('\u{FFFD}'))
}

fn pattern(pattern: &Pattern) -> String {
    match &pattern.kind {
        PatternKind::Wildcard => "_".into(),
        PatternKind::Binding(name) => name.name.clone(),
        PatternKind::Variant(name, None) => format!(".{}", name.name),
        PatternKind::Variant(name, Some(slots)) => {
            let slots: Vec<String> = slots.iter().map(self::pattern).collect();
            format!("(.{} {})", name.name, slots.join(" "))
        }
        PatternKind::Int { value, negative } => {
            format!("{}{value}", if *negative { "-" } else { "" })
        }
        PatternKind::Str(text) => format!("{text:?}"),
        PatternKind::Bool(value) => value.to_string(),
        PatternKind::Type(name, ty) => {
            let name = name.as_ref().map_or("_", |n| n.name.as_str());
            format!("(: {name} {})", self::ty(ty))
        }
        PatternKind::Or(alternatives) => {
            let parts: Vec<String> = alternatives.iter().map(self::pattern).collect();
            format!("(| {})", parts.join(" "))
        }
        PatternKind::Mut(inner) => format!("(mut {})", self::pattern(inner)),
        PatternKind::Char(c) => char_text(*c),
        PatternKind::Range { lo, hi, inclusive } => {
            let op = if *inclusive { "..=" } else { ".." };
            format!("({op} {} {})", self::pattern(lo), self::pattern(hi))
        }
        PatternKind::Const(name) => match &name.kind {
            ExprKind::Field(module, member) => format!("(== {}.{})", expr(module), member.name),
            _ => format!("(== {})", expr(name)),
        },
        PatternKind::Struct(sp) => {
            let mut name = qualified(&sp.module, &sp.name);
            if let Some(args) = &sp.args {
                let args: Vec<String> = args
                    .args
                    .iter()
                    .map(|a| a.as_ref().map_or("_".to_string(), self::ty))
                    .collect();
                name = format!("(targs {name} {})", args.join(" "));
            }
            let fields: String = (0..sp.fields.len())
                .map(|i| {
                    let (field, p) = &sp.fields[i];
                    match sp.is_shorthand(i) {
                        true => format!(" {}", self::pattern(p)),
                        false => format!(" ({} {})", field.name, self::pattern(p)),
                    }
                })
                .collect();
            let rest = if sp.rest { " .." } else { "" };
            format!("(struct {name}{fields}{rest})")
        }
        PatternKind::Tuple(elements) => {
            let shown: Vec<String> = elements.iter().map(self::pattern).collect();
            format!(
                "(tuple{})",
                shown.iter().map(|s| format!(" {s}")).collect::<String>()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::parser::test_util::program;

    #[test]
    fn items_print_one_per_line() {
        let src = "struct E {}\nextern fun abs(x: i32): i32;\nfun f() {}";
        assert_eq!(
            program(src),
            "(struct E)\n(extern abs ((x i32)) i32)\n(fun f () void (block))"
        );
    }

    #[test]
    fn literals_print_in_rust_debug_form() {
        use crate::parser::test_util::expr;
        assert_eq!(
            expr("[1, 2.5, \"a\\n\", true, false]"),
            r#"(array 1 2.5 "a\n" true false)"#
        );
    }
}
