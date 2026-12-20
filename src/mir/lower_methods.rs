//! Lowering the methods the MIR knows without generics: `x.debug()`, whose
//! form the spec fixes, the arrays' own `push`, `pop` and `clear`, a
//! string's `slice` and `to_bytes`, and `is` on channels.

use super::lower::{Lowerer, unit, unsupported};
use super::lower_expr::Value;
use super::{Operand, Rvalue, Shape, Shapes, Statement, Ty, Unsupported};
use crate::ast::{Expr, Ident};
use crate::check::Type;
use crate::span::Span;

/// Builds a method's rvalue from its operands, the receiver first, and
/// the offset of its name, where a panic says it started.
pub(super) type Make = fn(Vec<Operand>, usize) -> Rvalue;

impl Lowerer<'_> {
    /// `base.name(args)` when it is a method lowered here, else `None`.
    pub fn builtin_method(
        &mut self,
        call: &Expr,
        base: &Expr,
        name: &Ident,
        args: &[Expr],
    ) -> Option<Value> {
        let derived = self.checked.derived.get(&call.id);
        if name.name == "debug"
            && args.is_empty()
            && derived.is_some_and(|k| k == crate::check::DEBUG)
        {
            return Some(self.debug(base));
        }
        if let Some(value) = self.number_method(call, base, name, args) {
            return Some(value);
        }
        if let Some(value) = self.view_method(call, base, name, args) {
            return Some(value);
        }
        let rvalue: Option<Make> = match (self.checked_ty(base), name.name.as_str(), args.len()) {
            (Type::String, "slice", 2) => Some(|o, at| {
                let [s, from, to] = <[Operand; 3]>::try_from(o).expect("three operands");
                Rvalue::Slice(s, from, to, at)
            }),
            (Type::String, "to_bytes", 0) => Some(|o, _| {
                let [s] = <[Operand; 1]>::try_from(o).expect("one operand");
                Rvalue::Bytes(s)
            }),
            (Type::Chan(..), "is", 1) => Some(|o, _| {
                let [a, b] = <[Operand; 2]>::try_from(o).expect("two operands");
                Rvalue::Same(a, b)
            }),
            _ => None,
        };
        if let Some(make) = rvalue
            && !self.checked.callees.contains_key(&call.id)
        {
            return Some(self.runtime_method(call, base, args, (make, name.span.start)));
        }
        let array = matches!(self.checked_ty(base), Type::Array(_));
        let builtin = matches!(name.name.as_str(), "push" | "pop" | "clear");
        if array && builtin && !self.checked.callees.contains_key(&call.id) {
            return Some(self.array_method(call, base, &name.name, args));
        }
        None
    }

    /// `base.debug()`.
    fn debug(&mut self, base: &Expr) -> Value {
        if let Some(own) = self.own_debug(base) {
            return own;
        }
        let ty = self.checked_ty(base);
        let mut shapes = Shapes::default();
        self.shape(&ty, base.span, &mut shapes)?;
        let of = self.value_ty(base)?;
        let Some(value) = self.expr(base)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(Ty::Str, Rvalue::Debug(value, of, shapes))))
    }

    /// Adds the named types a value of type `ty` reaches to `shapes`.
    pub(super) fn shape(
        &self,
        ty: &Type,
        span: Span,
        shapes: &mut Shapes,
    ) -> Result<(), Unsupported> {
        let key = match ty {
            Type::Array(inner) | Type::Option(inner) | Type::Ref(inner) => {
                return self.shape(inner, span, shapes);
            }
            Type::Struct(key, _) | Type::Enum(key, _) => key,
            _ => return Ok(()),
        };
        let name = ty.to_string();
        if shapes.0.contains_key(&name) {
            return Ok(());
        }
        if key == super::lower::CONSOLE {
            return Err(unsupported("the debug form of a `Console`", span));
        }
        let own = self.checked.impls.get(key);
        if own.is_some_and(|blocks| blocks.iter().any(|b| b.key == crate::check::DEBUG)) {
            return Err(unsupported("a hand-written `impl Debug`", span));
        }
        // Held first, so a type reaching itself stops here.
        shapes.0.insert(name.clone(), Shape::Enum(Vec::new()));
        let shape = match ty {
            Type::Struct(..) => {
                let mut fields = Vec::new();
                for (field, t) in self.fields(ty, span)? {
                    self.shape(&t, span, shapes)?;
                    fields.push((field, self.shape_ty(&t, span)?));
                }
                Shape::Struct {
                    bare: bare(key),
                    tuple: crate::check::tuple_elements(ty).is_some(),
                    fields,
                }
            }
            _ => {
                let mut variants = Vec::new();
                for (variant, payloads) in self.variants(ty, span)? {
                    let mut types = Vec::new();
                    for t in &payloads {
                        self.shape(t, span, shapes)?;
                        types.push(self.shape_ty(t, span)?);
                    }
                    variants.push((variant, types));
                }
                Shape::Enum(variants)
            }
        };
        shapes.0.insert(name, shape);
        Ok(())
    }

    /// A part's type in a debug form's shape: an interface's by name.
    fn shape_ty(&self, ty: &Type, span: Span) -> Result<Ty, Unsupported> {
        match ty {
            Type::Interface(..) => Ok(Ty::Interface(ty.to_string())),
            _ => self.convert_value(ty, span),
        }
    }

    /// A method the runtime does, as one rvalue of the receiver and the
    /// arguments, in that order.
    pub(super) fn runtime_method(
        &mut self,
        call: &Expr,
        base: &Expr,
        args: &[Expr],
        (make, at): (Make, usize),
    ) -> Value {
        let ty = self.value_ty(call)?;
        let mut operands = Vec::with_capacity(args.len() + 1);
        for e in std::iter::once(base).chain(args) {
            let Some(operand) = self.expr(e)? else {
                return Ok(None);
            };
            operands.push(operand);
        }
        Ok(Some(self.temp(ty, make(operands, at))))
    }

    /// `base.push(v)`, `base.pop()` or `base.clear()` on an array.
    fn array_method(&mut self, call: &Expr, base: &Expr, name: &str, args: &[Expr]) -> Value {
        let Type::Array(element) = self.checked_ty(base) else {
            return Err(unsupported("a method call", call.span));
        };
        let Some(place) = self.place_of(base)? else {
            return Ok(None);
        };
        match (name, args) {
            ("push", [value]) => {
                let Some(value) = self.expr(value)? else {
                    return Ok(None);
                };
                self.statement(Statement::Push(place, value));
                Ok(Some(unit()))
            }
            ("pop", []) => {
                let boxed = self.boxed(&Type::Option(element.clone()), &element);
                let ty = self.value_ty(call)?;
                Ok(Some(self.temp(ty, Rvalue::Pop(place, boxed))))
            }
            ("clear", []) => {
                self.statement(Statement::Clear(place));
                Ok(Some(unit()))
            }
            _ => Err(unsupported("a method call", call.span)),
        }
    }

    /// `statement` in the current block.
    pub(super) fn statement(&mut self, statement: Statement) {
        let current = self.current.expect("statements go only where control is");
        self.blocks[current.0 as usize].0.push(statement);
    }
}

/// A type's name as its debug form shows it: no module path.
fn bare(key: &str) -> String {
    key.rsplit('.').next().unwrap_or(key).to_string()
}

#[cfg(test)]
#[path = "methods_tests.rs"]
mod tests;
