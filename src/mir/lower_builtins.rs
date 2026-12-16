//! Lowering the built-in functions a program calls by name, unless a local
//! of that name shadows them: `to_string`, `parse_i64`, `string_from_utf8`,
//! `include_str` and `swap`, and the prelude's `$string.from_bytes`. None
//! has a body in the MIR: each is an rvalue, a constant or a statement.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Const, Operand, Rvalue, Statement, Ty};
use crate::ast::{Expr, ExprKind};

impl Lowerer<'_> {
    /// `callee(args)` when it calls one of the built-in functions; `None`
    /// for anything else.
    pub fn builtin_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Option<Value> {
        // Bytes the prelude built from strings, so already UTF-8.
        if crate::check::string_op(callee) == Some("from_bytes")
            && let [bytes] = args
        {
            return Some(self.builtin_rvalue(call, bytes, Rvalue::FromBytes));
        }
        let ExprKind::Name(name) = &callee.kind else {
            return None;
        };
        if self.named(name).is_some() || self.checked.callees.contains_key(&call.id) {
            return None;
        }
        match (name.as_str(), args) {
            ("to_string", [x]) => Some(self.text_of(x)),
            ("parse_i64", [s]) => Some(self.builtin_rvalue(call, s, Rvalue::ParseInt)),
            ("string_from_utf8", [b]) => Some(self.builtin_rvalue(call, b, Rvalue::FromUtf8)),
            ("include_str", [_]) => {
                let included = self.checked.includes.get(&call.id)?;
                // The checker read the file and found it UTF-8.
                let text = String::from_utf8_lossy(&included.bytes).into_owned();
                Some(Ok(Some(Operand::Const(Const::Str(text)))))
            }
            ("swap", [a, b]) => Some(self.swap(a, b)),
            _ => None,
        }
    }

    /// `to_string(x)`: a number's or `bool`'s text, the string itself, or
    /// an interface value's `show`.
    fn text_of(&mut self, x: &Expr) -> Value {
        // As its own type, not the `Display` it converts to.
        self.unconverted.insert(x.id);
        let text = self.own_text(x);
        self.unconverted.remove(&x.id);
        text
    }

    /// [`Self::text_of`], `x` lowered as its own type.
    fn own_text(&mut self, x: &Expr) -> Value {
        if Self::is_interface_value(&self.checked_ty(x)) {
            return self.shown(x);
        }
        let ty = self.value_ty(x)?;
        if !matches!(
            ty,
            Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Float(_) | Ty::Str
        ) {
            return Err(unsupported("`to_string` of a value of this type", x.span));
        }
        let Some(value) = self.expr(x)? else {
            return Ok(None);
        };
        Ok(Some(match ty {
            Ty::Str => value,
            _ => self.temp(Ty::Str, Rvalue::Text(value, ty)),
        }))
    }

    /// `make(arg)`'s value, of the call's type, in a new local.
    fn builtin_rvalue(&mut self, call: &Expr, arg: &Expr, make: fn(Operand) -> Rvalue) -> Value {
        let ty = self.value_ty(call)?;
        let Some(value) = self.expr(arg)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(ty, make(value))))
    }

    /// `swap(a, b)`: the two places exchange their values.
    fn swap(&mut self, a: &Expr, b: &Expr) -> Value {
        let Some(first) = self.place_of(a)? else {
            return Ok(None);
        };
        let Some(second) = self.place_of(b)? else {
            return Ok(None);
        };
        let current = self.current.expect("statements go only where control is");
        self.blocks[current.0 as usize]
            .0
            .push(Statement::Swap(first, second));
        Ok(Some(super::lower::unit()))
    }
}
