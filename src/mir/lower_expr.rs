//! Lowering expressions: literals, names, operators and calls. Each gives
//! the operand holding its value, or `None` when control left on the way.

use super::lower::{CONSOLE, Lowerer, unsupported};
use super::lower_text::float;
use super::{BinOp, Callee, Const, Operand, Rvalue, Terminator, Ty, UnOp, Unsupported};
use crate::ast::{self, Expr, ExprKind};

/// What a lowered expression gives: its value, or `None` when control left.
pub(super) type Value = Result<Option<Operand>, Unsupported>;

impl Lowerer<'_> {
    /// Lowers `expr`.
    pub fn expr(&mut self, expr: &Expr) -> Value {
        // A spawned call's part its spawner evaluated.
        if let Some(name) = self.presets.get(&expr.id) {
            let place = self
                .named(name)
                .expect("a spawn binds what it evaluates first");
            return Ok(Some(Operand::Place(place)));
        }
        match self.checked.conversions.get(&expr.id) {
            Some(to) if !self.unconverted.contains(&expr.id) => {
                self.converted_to(expr, &to.clone())
            }
            _ => self.plain(expr),
        }
    }

    /// Lowers `expr` as its own type, any conversion aside.
    pub(super) fn plain(&mut self, expr: &Expr) -> Value {
        match &expr.kind {
            ExprKind::Int(n) => match self.ty_of(expr)? {
                Some(Ty::Int(ty)) => Ok(Some(Operand::Const(Const::Int(i128::from(*n), ty)))),
                Some(Ty::Float(ty)) => Ok(Some(Operand::Const(float(*n as f64, ty)))),
                _ => Err(unsupported("a literal of this type", expr.span)),
            },
            ExprKind::Float(x) => self.float_literal(expr, *x),
            ExprKind::Str(text) => Ok(Some(Operand::Const(Const::Str(text.clone())))),
            ExprKind::Interp(parts, _) => self.interpolation(parts),
            // `format`: its template's parts, lowered as interpolation.
            ExprKind::Format(call) => {
                let pieces = crate::template::pieces(&call.template)
                    .expect("the checker accepted the template");
                let exact = crate::check::template_exact(call);
                let parts = crate::template::parts(&pieces, &call.args, call.template_span, exact);
                self.interpolation(&parts)
            }
            ExprKind::Bool(b) => Ok(Some(Operand::Const(Const::Bool(*b)))),
            ExprKind::Char(code) => {
                let c = char::from_u32(*code).expect("the lexer took only scalar values");
                Ok(Some(Operand::Const(Const::Char(c))))
            }
            ExprKind::Name(_) | ExprKind::Field(..)
                if self.checked.variant_values.contains_key(&expr.id) =>
            {
                self.variant_value(expr)
            }
            // A function used as a value: the checker named it.
            ExprKind::Name(_) | ExprKind::Field(..)
                if self.checked.callees.contains_key(&expr.id) =>
            {
                self.function_value(expr)
            }
            ExprKind::Name(_) | ExprKind::Field(..)
                if self.checked.const_uses.contains_key(&expr.id) =>
            {
                self.global(expr)
            }
            ExprKind::Closure(closure) => self.closure(expr, closure),
            ExprKind::Name(name) => self.name(expr, name),
            ExprKind::Unary(op, operand) => self.unary(expr, *op, operand),
            ExprKind::Binary(ast::BinOp::And, _, lhs, rhs) => self.short_circuit(true, lhs, rhs),
            ExprKind::Binary(ast::BinOp::Or, _, lhs, rhs) => self.short_circuit(false, lhs, rhs),
            ExprKind::Binary(op, op_span, lhs, rhs) => {
                let op = binary(*op).expect("`&&` and `||` are matched above");
                self.binary(expr, (op, op_span.start), lhs, rhs)
            }
            ExprKind::Cast(inner, _) => self.cast(expr, inner),
            ExprKind::Call(callee, args) => self.call(expr, callee, args),
            ExprKind::If { cond, then, else_ } => self.if_(expr, cond, then, else_.as_deref()),
            ExprKind::Block(block) => self.scoped(block),
            ExprKind::Loop { label, body } => self.loop_(expr, label.as_ref(), body),
            ExprKind::StructLit(lit) if !self.checked.collections.contains(&expr.id) => {
                self.struct_literal(expr, lit)
            }
            ExprKind::Tuple(items) => self.tuple(expr, items),
            ExprKind::Array(items) => self.array(expr, items),
            ExprKind::Repeat(value, count) => self.repeat(expr, value, count),
            ExprKind::Field(base, field) => self.field(expr, base, field),
            ExprKind::Index(base, open, index) if self.is_map(base) => {
                self.map_read(expr, base, open.start, index)
            }
            ExprKind::Index(base, _, index) if self.indexes_by_method(base) => {
                self.by_method(expr, (base, "index"), std::slice::from_ref(index), None)
            }
            ExprKind::Index(base, open, index) => self.index(expr, (base, open.start), index),
            ExprKind::Match(scrutinee, arms) => self.match_(expr, scrutinee, arms),
            ExprKind::IfLet(if_let) => self.if_let(expr, if_let),
            ExprKind::Try(inner) => self.try_(inner),
            ExprKind::Scope(scope) => self.scope_expr(expr, scope),
            ExprKind::Shield(block) => self.shield_expr(expr, block),
            ExprKind::Spawn(scope, closure) => self.spawn(expr, scope.as_deref(), closure),
            ExprKind::Select(arms) => self.select(expr, arms),
            other => Err(unsupported(describe(other), expr.span)),
        }
    }

    /// A local's name.
    fn name(&mut self, expr: &Expr, name: &str) -> Value {
        if self.checked.const_uses.contains_key(&expr.id) {
            return Err(unsupported("a constant", expr.span));
        }
        match self.named(name) {
            Some(place) => Ok(Some(Operand::Place(place))),
            None if name == "None" => self.construct(expr, "None", &[]),
            None => Err(unsupported("a function used as a value", expr.span)),
        }
    }

    /// `-x` or `!x`; `-` on a literal is the negative constant.
    fn unary(&mut self, expr: &Expr, op: ast::UnOp, operand: &Expr) -> Value {
        let op = match op {
            ast::UnOp::Neg => match self.block_operator(expr, "neg", operand, None) {
                Some(value) => return value,
                None => UnOp::Neg,
            },
            ast::UnOp::Not => UnOp::Not,
            ast::UnOp::BitNot => UnOp::BitNot,
        };
        match (op, &operand.kind, self.ty_of(expr)?) {
            (UnOp::Neg, ExprKind::Int(n), Some(Ty::Int(ty))) => {
                return Ok(Some(Operand::Const(Const::Int(-i128::from(*n), ty))));
            }
            (UnOp::Neg, ExprKind::Float(x), Some(Ty::Float(ty))) => {
                return Ok(Some(Operand::Const(float(-x, ty))));
            }
            _ => {}
        }
        let Some(value) = self.expr(operand)? else {
            return Ok(None);
        };
        let ty = self.value_ty(expr)?;
        let unary = Rvalue::Unary(op, ty.clone(), value, expr.span.start);
        Ok(Some(self.temp(ty, unary)))
    }

    /// `inner as T` between integer types, from a `char` to its code
    /// point, from a `u8` to its `char`, or to a float.
    fn cast(&mut self, expr: &Expr, inner: &Expr) -> Value {
        let (from, to) = (self.checked_ty(inner), self.checked_ty(expr));
        if to == crate::check::Type::Char && from.is_integer() {
            let Some(value) = self.expr(inner)? else {
                return Ok(None);
            };
            return Ok(Some(self.temp(Ty::Char, Rvalue::CharOf(value))));
        }
        if to.is_float() && (from.is_integer() || from.is_float()) {
            let Some(Ty::Float(float)) = self.ty_of(expr)? else {
                unreachable!("a float type converts to a float")
            };
            let Some(value) = self.expr(inner)? else {
                return Ok(None);
            };
            return Ok(Some(
                self.temp(Ty::Float(float), Rvalue::ToFloat(value, float)),
            ));
        }
        let integers = (from.is_integer() || from == crate::check::Type::Char) && to.is_integer();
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
        Ok(Some(self.temp(Ty::Int(to), Rvalue::Cast(value, to))))
    }

    /// `lhs op rhs` on integers, `bool`s, floats or strings, `op` at `at`.
    fn binary(&mut self, expr: &Expr, (op, at): (BinOp, usize), lhs: &Expr, rhs: &Expr) -> Value {
        if let Some(value) = self.operator(expr, op, lhs, rhs) {
            return value;
        }
        let operand_ty = self.value_ty(lhs)?;
        if !matches!(
            operand_ty,
            Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Float(_) | Ty::Str
        ) {
            return Err(unsupported("an operator on this type", expr.span));
        }
        let Some(a) = self.expr(lhs)? else {
            return Ok(None);
        };
        let a = self.settle(a, &[rhs], operand_ty.clone());
        let Some(b) = self.expr(rhs)? else {
            return Ok(None);
        };
        if operand_ty == Ty::Str {
            return Ok(Some(self.string_binary(op, a, b)));
        }
        let ty = self.value_ty(expr)?;
        let binary = Rvalue::Binary(op, operand_ty, a, b, at);
        Ok(Some(self.temp(ty, binary)))
    }

    /// A call of a function lowered beside this one, or `console.print`.
    pub(super) fn call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Value {
        if let Some(value) = self.call_through_index(call, callee, args) {
            return value;
        }
        if let Some(op) = self.checked.derive_calls.get(&call.id) {
            return self.derive_call(call, &op.clone(), args);
        }
        if self.called_through_call(callee) {
            return self.call(call, &crate::check::through_call(call, callee), args);
        }
        if let Some(value) = self.float_from_bits(call, callee, args) {
            return value;
        }
        if let Some(value) = self.builtin_call(call, callee, args) {
            return value;
        }
        if let Some(value) = self.box_call(call, callee, args) {
            return value;
        }
        if let Some(value) = self.runtime_call(call, callee, args) {
            return value;
        }
        if let ExprKind::Field(base, name) = &callee.kind
            && let Some(value) = self.builtin_method(call, base, name, args)
        {
            return value;
        }
        if let ExprKind::Field(base, name) = &callee.kind {
            // An iterator helper, before the receiver's conversion to
            // `Iter<T>` makes it look like a call through an interface.
            if let Some(value) = self.helper_call(call, base, args) {
                return value;
            }
            // `Shape.area(s)` is `s.area()`.
            let (receiver, rest) = match args {
                [first, rest @ ..] if self.checked.qualified.contains(&call.id) => (first, rest),
                _ => (&**base, args),
            };
            if Self::is_interface_value(&self.checked_ty(receiver)) {
                return self.dynamic_call(call, receiver, &name.name, rest);
            }
            if let Some(value) = self.method_call(call, base, name, args) {
                return value;
            }
            // A type's item its interface's default gives.
            if let Some(key) = self.checked.callees.get(&call.id).cloned()
                && let Some(value) = self.default_call(call, &key, receiver, rest)
            {
                return value;
            }
        }
        if let ExprKind::Name(name) = &callee.kind
            && name == "panic"
            && !self.checked.callees.contains_key(&call.id)
            && self.named(name).is_none()
        {
            return self.panic(call, args);
        }
        let Some(key) = self.checked.callees.get(&call.id).cloned() else {
            if let Some(variant) = self.constructed_variant(callee) {
                return self.construct(call, &variant, args);
            }
            if self.is_function_value(callee) {
                return self.call_value(call, callee, args);
            }
            let what = match callee.kind {
                ExprKind::Field(..) => "a method call",
                _ => "a call of a function value",
            };
            return Err(unsupported(what, call.span));
        };
        if let Some((newline, stderr)) = print_newline(&key) {
            return self.print(call, callee, args, (newline, stderr));
        }
        if let Some(value) = self.console_call(call, &key) {
            return value;
        }
        // `geo.two()` names a function in a module, not a variant.
        if !self.funs.contains_key(key.as_str())
            && let Some(variant) = self.constructed_variant(callee)
        {
            return self.construct(call, &variant, args);
        }
        // A generic function's instance, at the arguments this one gives.
        let targs: Vec<crate::check::Type> = match self.checked.instances.get(&call.id) {
            Some(args) => args.iter().map(|a| self.concrete(a)).collect(),
            None => Vec::new(),
        };
        match self.funs.get(key.as_str()) {
            Some(f) if f.owner.is_none() && f.decl.type_params.len() == targs.len() => {}
            Some(_) => return Err(unsupported("a call of a generic function", call.span)),
            None if self.externs.contains_key(key.as_str()) => {
                return self.extern_call(call, key, args);
            }
            None => {
                return Err(unsupported(
                    &format!("a call of `{}`", key.trim_start_matches("$prelude.")),
                    call.span,
                ));
            }
        }
        if !matches!(callee.kind, ExprKind::Name(_) | ExprKind::Field(..)) {
            return Err(unsupported("a call of a computed function", call.span));
        }
        self.call_instance(call, key, targs, None, args)
    }

    /// `console.print(x)` or `console.println(x)` of an integer, a `bool`,
    /// a float or a string.
    fn print(&mut self, call: &Expr, callee: &Expr, args: &[Expr], how: (bool, bool)) -> Value {
        let (newline, stderr) = how;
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
        // The argument prints as its own type: the interpreter prints
        // these itself, not through `Display`.
        self.unconverted.insert(arg.id);
        let printed = self.ty_of(arg);
        let value = match printed {
            Ok(Some(Ty::Int(_) | Ty::Bool | Ty::Float(_) | Ty::Str)) => self.expr(arg),
            // The interpreter prints a value as it is held, and a `char`
            // is held as its code point: its text is printed instead.
            // A `char`, held as its code point, and anything printed
            // through `show`, print their text.
            Ok(_) => self.display_text(arg, "printing"),
            Err(e) => Err(e),
        };
        self.unconverted.remove(&arg.id);
        let Some(value) = value? else {
            return Ok(None);
        };
        self.finish_call(
            call,
            Callee::Print { newline, stderr },
            vec![console, value],
            Vec::new(),
        )
    }

    /// `panic(msg)`: control leaves here, unwinding.
    fn panic(&mut self, call: &Expr, args: &[Expr]) -> Value {
        let [message] = args else {
            return Err(unsupported("a `panic` call of this form", call.span));
        };
        let Some(mut message) = self.expr(message)? else {
            return Ok(None);
        };
        // Compiled code reports where the panic was written, or in a
        // `@caller_location` function its caller's place.
        message = match (self.located, message) {
            (Some(place), message) => {
                self.temp(Ty::Str, Rvalue::Concat(message, Operand::local(place)))
            }
            (None, Operand::Const(Const::Str(text))) => {
                Operand::Const(Const::Str(text + &self.place_text(call.span.start)))
            }
            (None, message) => {
                let place = Operand::Const(Const::Str(self.place_text(call.span.start)));
                self.temp(Ty::Str, Rvalue::Concat(message, place))
            }
        };
        self.terminate(Terminator::Panic(message));
        Ok(None)
    }

    /// ` at file:line:col` for offset `at`, as compiled code spells it.
    pub(super) fn place_text(&self, at: usize) -> String {
        match self.place_of_offset(at) {
            Some((file, line, col)) => format!(" at {file}:{line}:{col}"),
            None => String::new(),
        }
    }

    /// The file, line and column of byte offset `at`.
    pub(super) fn place_of_offset(&self, at: usize) -> Option<(String, usize, usize)> {
        let module = self.module_at(at)?;
        let text = &module.text.as_bytes()[..(at - module.base).min(module.text.len())];
        let line = text.iter().filter(|&&b| b == b'\n').count() + 1;
        let start = text.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let file = module.file.to_string_lossy().into_owned();
        Some((file, line, text.len() - start + 1))
    }

    /// The source text `span` covers.
    pub(super) fn source_text(&self, span: crate::span::Span) -> Option<String> {
        let module = self.module_at(span.start)?;
        let text = module
            .text
            .get(span.start - module.base..span.end - module.base)?;
        Some(text.to_string())
    }

    /// Ends the block with the call; its value is in a new local.
    pub fn finish_call(
        &mut self,
        call: &Expr,
        callee: Callee,
        args: Vec<super::Operand>,
        mutable: Vec<u32>,
    ) -> Value {
        let ty = match self.returns.remove(&call.id) {
            Some(ty) => ty,
            None => match self.ty_of(call)? {
                Some(ty) => ty,
                None => return Err(unsupported("a call that never returns", call.span)),
            },
        };
        let dest = self.local(ty, None);
        // A call's result is written once, by the call.
        self.fixed.insert(dest);
        let next = self.block();
        self.terminate(Terminator::Call {
            callee,
            args,
            dest,
            next,
            mutable,
        });
        self.enter(next);
        Ok(Some(Operand::local(dest)))
    }

    /// The type of an expression that has a value.
    pub fn value_ty(&self, expr: &Expr) -> Result<Ty, Unsupported> {
        self.ty_of(expr)?
            .ok_or_else(|| unsupported("an operand that never has a value", expr.span))
    }
}

/// Whether `key` is `Console.println` (`true`) or `Console.print`.
fn print_newline(key: &str) -> Option<(bool, bool)> {
    let method = key.strip_prefix(CONSOLE)?.strip_prefix('.')?;
    match method {
        "println" => Some((true, false)),
        "print" => Some((false, false)),
        "eprintln" => Some((true, true)),
        "eprint" => Some((false, true)),
        _ => None,
    }
}

/// The MIR's operation for `op`; `None` for `&&` and `||`, which branch.
pub(super) fn binary(op: ast::BinOp) -> Option<BinOp> {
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
        A::BitAnd => BinOp::BitAnd,
        A::BitOr => BinOp::BitOr,
        A::BitXor => BinOp::BitXor,
        A::Shl => BinOp::Shl,
        A::Shr => BinOp::Shr,
        A::And | A::Or => return None,
    })
}

/// How an expression the MIR doesn't lower yet is named.
fn describe(kind: &ExprKind) -> &'static str {
    match kind {
        ExprKind::Try(_) => "`?`",
        ExprKind::Closure(_) => "a closure",
        ExprKind::StructLit(_) => "a collection literal",
        ExprKind::Pass(..) => "an extern argument",
        _ => "this expression",
    }
}

#[cfg(test)]
#[path = "generics_tests.rs"]
mod tests;
