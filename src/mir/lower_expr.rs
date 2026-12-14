//! Lowering expressions: literals, names, operators and calls. Each gives
//! the operand holding its value, or `None` when control left on the way.

use super::lower::{CONSOLE, Lowerer, unsupported};
use super::{BinOp, Callee, Const, Operand, Rvalue, Terminator, Ty, UnOp, Unsupported};
use crate::ast::{self, Expr, ExprKind};

/// What a lowered expression gives: its value, or `None` when control left.
pub(super) type Value = Result<Option<Operand>, Unsupported>;

impl Lowerer<'_> {
    /// Lowers `expr`.
    pub fn expr(&mut self, expr: &Expr) -> Value {
        match &expr.kind {
            ExprKind::Int(n) => match self.ty_of(expr)? {
                Some(Ty::Int(ty)) => Ok(Some(Operand::Const(Const::Int(i128::from(*n), ty)))),
                _ => Err(unsupported("a float literal", expr.span)),
            },
            ExprKind::Bool(b) => Ok(Some(Operand::Const(Const::Bool(*b)))),
            ExprKind::Name(name) => self.name(expr, name),
            ExprKind::Unary(op, operand) => self.unary(expr, *op, operand),
            ExprKind::Binary(ast::BinOp::And, _, lhs, rhs) => self.short_circuit(true, lhs, rhs),
            ExprKind::Binary(ast::BinOp::Or, _, lhs, rhs) => self.short_circuit(false, lhs, rhs),
            ExprKind::Binary(op, _, lhs, rhs) => {
                let op = binary(*op).ok_or_else(|| unsupported("a bit operator", expr.span))?;
                self.binary(expr, op, lhs, rhs)
            }
            ExprKind::Cast(inner, _) => self.cast(expr, inner),
            ExprKind::Call(callee, args) => self.call(expr, callee, args),
            ExprKind::If { cond, then, else_ } => self.if_(expr, cond, then, else_.as_deref()),
            ExprKind::Block(block) => self.scoped(block),
            ExprKind::Loop { label, body } => self.loop_(expr, label.as_ref(), body),
            other => Err(unsupported(describe(other), expr.span)),
        }
    }

    /// A local's name.
    fn name(&mut self, expr: &Expr, name: &str) -> Value {
        if self.checked.const_uses.contains_key(&expr.id) {
            return Err(unsupported("a constant", expr.span));
        }
        match self.lookup(name) {
            Some(local) => Ok(Some(Operand::Local(local))),
            None => Err(unsupported("a function used as a value", expr.span)),
        }
    }

    /// `-x` or `!x`; `-` on a literal is the negative constant.
    fn unary(&mut self, expr: &Expr, op: ast::UnOp, operand: &Expr) -> Value {
        let op = match op {
            ast::UnOp::Neg => UnOp::Neg,
            ast::UnOp::Not => UnOp::Not,
            ast::UnOp::BitNot => return Err(unsupported("a bit operator", expr.span)),
        };
        if let (UnOp::Neg, ExprKind::Int(n), Some(Ty::Int(ty))) =
            (op, &operand.kind, self.ty_of(expr)?)
        {
            return Ok(Some(Operand::Const(Const::Int(-i128::from(*n), ty))));
        }
        let Some(value) = self.expr(operand)? else {
            return Ok(None);
        };
        let ty = self.value_ty(expr)?;
        let result = self.local(ty, None);
        self.assign(result, Rvalue::Unary(op, value));
        Ok(Some(Operand::Local(result)))
    }

    /// `inner as T` between integer types.
    fn cast(&mut self, expr: &Expr, inner: &Expr) -> Value {
        let types = &self.checked.types;
        let integers = [inner, expr]
            .iter()
            .all(|e| types[e.id.0 as usize].is_integer());
        if !integers {
            return Err(unsupported(
                "`as` to or from a type other than an integer",
                expr.span,
            ));
        }
        let Some(Ty::Int(to)) = self.ty_of(expr)? else {
            unreachable!("an integer type converts to an integer")
        };
        let Some(value) = self.expr(inner)? else {
            return Ok(None);
        };
        let result = self.local(Ty::Int(to), None);
        self.assign(result, Rvalue::Cast(value, to));
        Ok(Some(Operand::Local(result)))
    }

    /// `lhs op rhs`, both sides integers or `bool`s.
    fn binary(&mut self, expr: &Expr, op: BinOp, lhs: &Expr, rhs: &Expr) -> Value {
        let operand_ty = self.value_ty(lhs)?;
        if !matches!(operand_ty, Ty::Int(_) | Ty::Bool) {
            return Err(unsupported("an operator on this type", expr.span));
        }
        let Some(a) = self.expr(lhs)? else {
            return Ok(None);
        };
        let a = self.settle(a, &[rhs], operand_ty);
        let Some(b) = self.expr(rhs)? else {
            return Ok(None);
        };
        let ty = self.value_ty(expr)?;
        let result = self.local(ty, None);
        self.assign(result, Rvalue::Binary(op, a, b));
        Ok(Some(Operand::Local(result)))
    }

    /// A call of a function lowered beside this one, or `console.print`.
    fn call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Value {
        let Some(key) = self.checked.callees.get(&call.id).cloned() else {
            return Err(unsupported("a call of a function value", call.span));
        };
        if let Some(newline) = print_newline(&key) {
            return self.print(call, callee, args, newline);
        }
        let generic = self.checked.instances.contains_key(&call.id);
        let decl = match self.funs.get(key.as_str()) {
            Some(decl) if !generic && decl.type_params.is_empty() => *decl,
            Some(_) => return Err(unsupported("a call of a generic function", call.span)),
            None => {
                return Err(unsupported(
                    &format!("a call of `{}`", key.trim_start_matches("$prelude.")),
                    call.span,
                ));
            }
        };
        if decl.params.len() != args.len() {
            return Err(unsupported(
                "a call leaving out default arguments",
                call.span,
            ));
        }
        if !matches!(callee.kind, ExprKind::Name(_) | ExprKind::Field(..)) {
            return Err(unsupported("a call of a computed function", call.span));
        }
        let mut operands = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            let later: Vec<&Expr> = args[i + 1..].iter().collect();
            operands.push(self.settle(value, &later, ty));
        }
        if !self.called.contains(&key) {
            self.called.push(key.clone());
        }
        self.finish_call(call, Callee::Fn(key), operands)
    }

    /// `console.print(x)` or `console.println(x)` of an integer, a `bool`
    /// or a string literal.
    fn print(&mut self, call: &Expr, callee: &Expr, args: &[Expr], newline: bool) -> Value {
        let ExprKind::Field(receiver, _) = &callee.kind else {
            return Err(unsupported(
                "a qualified call of `Console.print`",
                call.span,
            ));
        };
        let [arg] = args else {
            return Err(unsupported("a print call", call.span));
        };
        let Some(console) = self.expr(receiver)? else {
            return Ok(None);
        };
        let value = match &arg.kind {
            ExprKind::Str(text) => Operand::Const(Const::Str(text.clone())),
            _ => {
                if !matches!(self.ty_of(arg)?, Some(Ty::Int(_) | Ty::Bool)) {
                    return Err(unsupported("printing a value of this type", arg.span));
                }
                match self.expr(arg)? {
                    Some(value) => value,
                    None => return Ok(None),
                }
            }
        };
        self.finish_call(call, Callee::Print { newline }, vec![console, value])
    }

    /// Ends the block with the call; its value is in a new local.
    fn finish_call(&mut self, call: &Expr, callee: Callee, args: Vec<super::Operand>) -> Value {
        let Some(ty) = self.ty_of(call)? else {
            return Err(unsupported("a call that never returns", call.span));
        };
        let dest = self.local(ty, None);
        let next = self.block();
        self.terminate(Terminator::Call {
            callee,
            args,
            dest,
            next,
        });
        self.enter(next);
        Ok(Some(Operand::Local(dest)))
    }

    /// The type of an expression that has a value.
    pub fn value_ty(&self, expr: &Expr) -> Result<Ty, Unsupported> {
        self.ty_of(expr)?
            .ok_or_else(|| unsupported("an operand that never has a value", expr.span))
    }
}

/// Whether `key` is `Console.println` (`true`) or `Console.print`.
fn print_newline(key: &str) -> Option<bool> {
    let method = key.strip_prefix(CONSOLE)?.strip_prefix('.')?;
    match method {
        "println" => Some(true),
        "print" => Some(false),
        _ => None,
    }
}

/// The MIR's operation for `op`; `None` for the bit operators.
fn binary(op: ast::BinOp) -> Option<BinOp> {
    use ast::BinOp as A;
    Some(match op {
        A::Add => BinOp::Add,
        A::Sub => BinOp::Sub,
        A::Mul => BinOp::Mul,
        A::Div => BinOp::Div,
        A::Rem => BinOp::Rem,
        A::Eq => BinOp::Eq,
        A::Ne => BinOp::Ne,
        A::Lt => BinOp::Lt,
        A::Le => BinOp::Le,
        A::Gt => BinOp::Gt,
        A::Ge => BinOp::Ge,
        A::And | A::Or | A::BitOr | A::BitXor | A::BitAnd | A::Shl | A::Shr => return None,
    })
}

/// How an expression the MIR doesn't lower yet is named.
fn describe(kind: &ExprKind) -> &'static str {
    match kind {
        ExprKind::Tuple(_) => "a tuple",
        ExprKind::Char(_) => "a char literal",
        ExprKind::Float(_) => "a float literal",
        ExprKind::Str(_) | ExprKind::Interp(..) | ExprKind::Format(_) => "a string",
        ExprKind::Try(_) => "`?`",
        ExprKind::Closure(_) => "a closure",
        ExprKind::Index(..) => "indexing",
        ExprKind::Field(..) => "a field",
        ExprKind::StructLit(_) => "a struct literal",
        ExprKind::Array(_) | ExprKind::Repeat(..) => "an array",
        ExprKind::Pass(..) => "an extern argument",
        ExprKind::IfLet(_) => "`if let`",
        ExprKind::Match(..) => "`match`",
        ExprKind::Spawn(..) | ExprKind::Scope(_) | ExprKind::Select(_) => "a task",
        ExprKind::Shield(_) => "`shield`",
        _ => "this expression",
    }
}
