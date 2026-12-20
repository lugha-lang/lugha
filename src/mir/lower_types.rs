//! The checker's types as the MIR's: a function instance's types with
//! its type parameters replaced, and the MIR type each converts to.

use super::lower::{CONSOLE, Lowerer, unsupported};
use super::{IntTy, Ty, Unsupported};
use crate::ast::Expr;
use crate::check::Type;
use crate::span::Span;

/// The prelude's `Scope`.
pub(super) const SCOPE: &str = "$prelude.Scope";

impl Lowerer<'_> {
    /// The checker's type of `expr`, as a MIR type; `None` for `Never`.
    pub fn ty_of(&self, expr: &Expr) -> Result<Option<Ty>, Unsupported> {
        convert(&self.checked_ty(expr), expr.span)
    }

    /// The checker's type of `expr`, in this instance: the interface it
    /// converts to, if any, unless its own value is being lowered.
    pub fn checked_ty(&self, expr: &Expr) -> Type {
        if !self.unconverted.contains(&expr.id)
            && let Some(to @ Type::Interface(..)) = self.checked.conversions.get(&expr.id)
        {
            return self.concrete(to);
        }
        self.concrete(&self.checked.types[expr.id.0 as usize])
    }

    /// `ty` with this instance's type parameters replaced.
    pub fn concrete(&self, ty: &Type) -> Type {
        if self.subst.is_empty() {
            ty.clone()
        } else {
            ty.substitute(&self.subst)
        }
    }

    /// The variants of enum or `Option` type `ty`, with their payload
    /// types, in declaration order.
    pub fn variants(&self, ty: &Type, span: Span) -> Result<Vec<(String, Vec<Type>)>, Unsupported> {
        match ty {
            Type::Enum(..) => Ok(self.checked.enums[&ty.to_string()].clone()),
            Type::Option(inner) => Ok(vec![
                ("None".into(), Vec::new()),
                ("Some".into(), vec![(**inner).clone()]),
            ]),
            other => Err(unsupported(&format!("a variant of `{other}`"), span)),
        }
    }

    /// The fields of struct type `ty`, with their types, in declaration
    /// order.
    pub fn fields(&self, ty: &Type, span: Span) -> Result<Vec<(String, Type)>, Unsupported> {
        match ty {
            Type::Struct(..) => self
                .checked
                .structs
                .get(&ty.to_string())
                .cloned()
                .ok_or_else(|| unsupported(&format!("a value of type `{ty}`"), span)),
            other => Err(unsupported(&format!("a field of `{other}`"), span)),
        }
    }

    /// `ty` as a MIR type, which must have values.
    pub fn convert_value(&self, ty: &Type, span: Span) -> Result<Ty, Unsupported> {
        convert(ty, span)?.ok_or_else(|| unsupported("a value that never exists", span))
    }

    /// The type a written type resolved to.
    pub(super) fn written(&self, ty: &crate::ast::Type) -> Result<Ty, Unsupported> {
        let resolved = self
            .checked
            .annotations
            .get(&ty.span)
            .expect("the checker resolves every written type");
        convert(&self.concrete(resolved), ty.span)?
            .ok_or_else(|| unsupported("`Never` as a type", ty.span))
    }
}

/// The prelude's real console, the one `main` is given.
const REAL_CONSOLE: &str = "$prelude.$Console";

/// `ty` as a MIR type: `None` for `Never`.
pub(super) fn convert(ty: &Type, span: Span) -> Result<Option<Ty>, Unsupported> {
    let int = |bits, signed| Ok(Some(Ty::Int(IntTy { bits, signed })));
    match ty {
        Type::I8 => int(8, true),
        Type::I16 => int(16, true),
        Type::I32 => int(32, true),
        Type::I64 => int(64, true),
        Type::U8 => int(8, false),
        Type::U16 => int(16, false),
        Type::U32 => int(32, false),
        Type::U64 => int(64, false),
        Type::F32 => Ok(Some(Ty::Float(super::FloatTy::F32))),
        Type::F64 => Ok(Some(Ty::Float(super::FloatTy::F64))),
        Type::String => Ok(Some(Ty::Str)),
        Type::Bool => Ok(Some(Ty::Bool)),
        Type::Char => Ok(Some(Ty::Char)),
        Type::Unit => Ok(Some(Ty::Unit)),
        Type::Never => Ok(None),
        // C's own integer, in a struct's field or an extern's parameter,
        // is the `i64` or `u64` Lugha code sees.
        Type::CInt(c) => convert(&c.kind.lugha(), span),
        Type::Struct(key, _) | Type::Interface(key, _) if key == CONSOLE => Ok(Some(Ty::Console)),
        // The real console, whose `read_line` is lowered, is `main`'s.
        Type::Struct(key, _) if key == REAL_CONSOLE => Ok(Some(Ty::Console)),
        Type::Struct(key, _) if key == SCOPE => Ok(Some(Ty::Scope)),
        // By its state's type, so two instances of a generic actor differ.
        Type::Actor(key, args) => Ok(Some(Ty::Actor(
            Type::Struct(key.clone(), args.clone()).to_string(),
        ))),
        Type::Task(inner) => Ok(Some(Ty::Task(Box::new(
            convert(inner, span)?.unwrap_or(Ty::Unit),
        )))),
        // A ring's writing end is a channel's sender that only tries.
        Type::Chan(crate::check::End::Send | crate::check::End::Ring, inner) => {
            Ok(Some(Ty::Sender(Box::new(value(inner, span)?))))
        }
        Type::Chan(crate::check::End::Recv, inner) => {
            Ok(Some(Ty::Receiver(Box::new(value(inner, span)?))))
        }
        Type::Interface(..) => Ok(Some(super::lower_interfaces::interface_ty(ty))),
        Type::Handle(key) if key == crate::check::RESOURCE => Ok(Some(Ty::Resource)),
        Type::Handle(key) => Ok(Some(Ty::Handle(key.clone()))),
        Type::View(_, element) => Ok(Some(Ty::View(
            ty.to_string(),
            Box::new(value(element, span)?),
        ))),
        Type::Struct(..) => Ok(Some(Ty::Struct(ty.to_string()))),
        Type::Enum(..) => Ok(Some(Ty::Enum(ty.to_string()))),
        Type::Option(inner) => Ok(Some(Ty::Option(Box::new(value(inner, span)?)))),
        Type::Ref(inner) => Ok(Some(Ty::Ref(Box::new(value(inner, span)?)))),
        Type::Weak(inner) => Ok(Some(Ty::Weak(Box::new(value(inner, span)?)))),
        Type::Array(inner) => Ok(Some(Ty::Array(Box::new(value(inner, span)?)))),
        Type::Fun(params, ret) => {
            let params = params
                .iter()
                .map(|p| value(p, span))
                .collect::<Result<_, _>>()?;
            Ok(Some(Ty::Fun(
                params,
                Box::new(convert(ret, span)?.unwrap_or(Ty::Unit)),
            )))
        }
        // One function's own type is a function value here: its pair is
        // called through, which behaves as calling its code directly.
        Type::Own(own) => convert(
            &Type::Fun(own.params.clone(), Box::new(own.ret.clone())),
            span,
        ),
        other => Err(unsupported(&format!("a value of type `{other}`"), span)),
    }
}

/// `ty` as a MIR type, which must have values.
pub(super) fn value(ty: &Type, span: Span) -> Result<Ty, Unsupported> {
    convert(ty, span)?.ok_or_else(|| unsupported("a value that never exists", span))
}

/// An actor's name as its panics, failures and handles show it: its key's
/// last part.
pub(super) fn actor_name(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

#[cfg(test)]
#[path = "chars_tests.rs"]
mod chars_tests;
