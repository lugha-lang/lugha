//! Lowering interface values: a value converted where an interface is
//! expected goes into a box paired with its type's table (`box _4 as Shape
//! via Circle`), a call through one names the method (`call dyn
//! _8.describe()`), one interface value becomes another it extends by
//! `upcast`, and a type pattern tests `holds` before reading the value
//! inside. A table names, for each method in the interface's order, the
//! type's own method or the interface's default at the type, as codegen's
//! tables do.

use super::lower::{Lowerer, unsupported};
use super::lower_calls::body_name;
use super::lower_expr::Value;
use super::{Callee, Operand, Rvalue, Shapes, Table, Ty, Unsupported};
use crate::ast::{Expr, ExprKind, PassMode};
use crate::check::{SELF, Type};
use crate::span::Span;

/// The name of the table of `ty` as interface `interface`.
pub fn table_name(ty: &Type, interface: &Type) -> String {
    format!("{ty} as {interface}")
}

impl Lowerer<'_> {
    /// `expr`, which the checker converts to interface `to`: its own value,
    /// boxed, or upcast when it is an interface value already.
    pub(super) fn converted(&mut self, expr: &Expr, to: &Type) -> Value {
        let to = self.concrete(to);
        self.unconverted.insert(expr.id);
        let from = self.checked_ty(expr);
        let lowered = self.plain(expr);
        self.unconverted.remove(&expr.id);
        let Some(value) = lowered? else {
            return Ok(None);
        };
        // In an instance whose type argument is the interface itself.
        if from == to {
            return Ok(Some(value));
        }
        let interface = self.convert_value(&to, expr.span)?;
        let rvalue = match &from {
            Type::Interface(..) => Rvalue::Upcast(value, to.to_string()),
            _ => Rvalue::Box(value, self.table(&from, &to, expr.span)?),
        };
        Ok(Some(self.temp(interface, rvalue)))
    }

    /// The table of `ty` as interface `to`, made the first time it is
    /// needed, the bodies it names lowered with the program.
    pub(super) fn table(&mut self, ty: &Type, to: &Type, at: Span) -> Result<String, Unsupported> {
        let name = table_name(ty, to);
        if self.tables.iter().any(|t| t.name == name) {
            return Ok(name);
        }
        let Type::Interface(key, args) = to else {
            unreachable!("checked: a table is of an interface")
        };
        // Calls on a `Console` lower to the built-in printing and reading,
        // so a program's own would be passed over.
        if key == super::lower::CONSOLE {
            return Err(unsupported("a program's own `Console`", at));
        }
        let mut methods = Vec::new();
        for m in self.checked.interfaces[key].methods_at(args) {
            let owner_args: Vec<Type> = m.owner_args.iter().map(|a| self.concrete(a)).collect();
            let item = (m.owner.as_str(), owner_args.as_slice(), m.name.as_str());
            let body = match ty {
                // A function value's `call`: through the pair its box holds.
                Type::Fun(..) if m.name == "call" => self.fun_call_slot(ty, at)?,
                // An actor's handle: a message running its state's item.
                Type::Actor(k, targs) => {
                    let state = Type::Struct(k.clone(), targs.clone());
                    let run = self.slot_item(&state, item, to, at)?;
                    self.send_slot(ty, &m, run, at)?
                }
                _ => self.slot_item(ty, item, to, at)?,
            };
            methods.push((m.name.clone(), body));
        }
        // A type without a debug form the MIR shows has none here either:
        // only a debug of the interface value would need it.
        let mut shapes = Shapes::default();
        let shapes = self.shape(ty, at, &mut shapes).ok().map(|()| shapes);
        let concrete = self.convert_value(ty, at)?;
        self.tables.push(Table {
            name: name.clone(),
            concrete,
            shapes,
            methods,
        });
        Ok(name)
    }

    /// The body a value of `ty` runs for interface `owner`'s item `name`
    /// at `owner_args`, lowered with the program.
    fn slot_item(
        &mut self,
        ty: &Type,
        (owner, owner_args, name): (&str, &[Type], &str),
        to: &Type,
        at: Span,
    ) -> Result<String, Unsupported> {
        let Some((target, targs)) = self.item_of(ty, owner, owner_args, name) else {
            return Err(unsupported(
                &format!("the method `{name}` of `{ty}` as `{to}`"),
                at,
            ));
        };
        let callable = &self.funs[&target];
        if callable.block.len() != targs.len() || !callable.decl.type_params.is_empty() {
            return Err(unsupported("a generic method in a table", at));
        }
        let body = body_name(&target, callable, &targs);
        let instance = (target, targs);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        Ok(body)
    }

    /// The function a value of `ty` runs for item `name` of interface
    /// `key` at `args`, and its instance's type arguments: a built-in
    /// type's block item, the type's own block's method, else the
    /// interface's default at `ty`.
    pub(super) fn item_of(
        &self,
        ty: &Type,
        key: &str,
        args: &[Type],
        name: &str,
    ) -> Option<(String, Vec<Type>)> {
        let program_type =
            matches!(ty, Type::Struct(k, _) | Type::Enum(k, _) if !k.starts_with('$'));
        if !program_type
            && let Some(t) = (self.checked.derives).target_at(key, Some(args), name, ty, |_| false)
            && self.funs.contains_key(&t.key)
        {
            return Some((t.key, t.args));
        }
        if let Type::Struct(owner, targs) | Type::Enum(owner, targs) = ty
            && let Some(entry) =
                crate::check::find_impl(&self.checked.impls, owner, targs, key, args)
        {
            let own = format!("{owner}.{}", entry.method(name));
            if self.funs.contains_key(&own) {
                return Some((own, targs.clone()));
            }
        }
        let default = format!("{key}.{name}");
        self.funs.contains_key(&default).then(|| {
            let all = std::iter::once(ty.clone()).chain(args.iter().cloned());
            (default, all.collect())
        })
    }

    /// `receiver.name(args)` on an interface value: the method its table
    /// names, a `mut self` one lent the receiver's place.
    pub(super) fn dynamic_call(
        &mut self,
        call: &Expr,
        receiver: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Value {
        let Type::Interface(key, targs) = self.checked_ty(receiver) else {
            unreachable!("a dynamic call is on an interface value")
        };
        let methods = self.checked.interfaces[&key].methods_at(&targs);
        let Some(method) = methods.into_iter().find(|m| m.name == name) else {
            return Err(unsupported("a method call", call.span));
        };
        let mut operands = Vec::new();
        let mut mutable = Vec::new();
        let all: Vec<&Expr> = std::iter::once(receiver).chain(args).collect();
        for (i, arg) in all.iter().enumerate() {
            let lent = match (i, &arg.kind) {
                (0, _) => method.mutable.then_some(*arg),
                (_, ExprKind::Pass(PassMode::Mut, place)) => Some(&**place),
                _ => None,
            };
            if let Some(at) = lent {
                let Some(place) = self.place_of(at)? else {
                    return Ok(None);
                };
                mutable.push(i as u32);
                operands.push(Operand::Place(place));
                continue;
            }
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            operands.push(self.settle(value, &all[i + 1..], ty));
        }
        self.finish_call(call, Callee::Dynamic(name.to_string()), operands, mutable)
    }

    /// `"{e}"` of an interface value whose interface extends `Display`:
    /// its `show`, through the table.
    pub(super) fn shown(&mut self, e: &Expr) -> Value {
        let Type::Interface(key, targs) = self.checked_ty(e) else {
            unreachable!("shown only for interface values")
        };
        let methods = self.checked.interfaces[&key].methods_at(&targs);
        if !methods
            .iter()
            .any(|m| m.name == "show" && m.params.is_empty())
        {
            return Err(unsupported("interpolating a value of this type", e.span));
        }
        let Some(value) = self.expr(e)? else {
            return Ok(None);
        };
        let dest = self.local(Ty::Str, None);
        self.fixed.insert(dest);
        let next = self.block();
        self.terminate(super::Terminator::Call {
            callee: Callee::Dynamic("show".into()),
            args: vec![value],
            dest,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
        Ok(Some(Operand::local(dest)))
    }

    /// Whether `ty` is an interface value's type the MIR calls through.
    pub(super) fn is_interface_value(ty: &Type) -> bool {
        matches!(ty, Type::Interface(key, _) if key != super::lower::CONSOLE)
    }

    /// `p.describe()` where `p`'s type takes `describe` from its
    /// interface's default: the default's instance at that type, the
    /// interface's arguments after it.
    pub(super) fn default_call(
        &mut self,
        call: &Expr,
        key: &str,
        receiver: &Expr,
        args: &[Expr],
    ) -> Option<Value> {
        let callable = self.funs.get(key)?;
        let is_default = matches!(&callable.owner, Some((Type::Param(p), _)) if p == SELF);
        if !is_default {
            return None;
        }
        let given = self.checked.nominal_calls.get(&call.id);
        let given: Vec<Type> = given.map_or_else(Vec::new, |(_, a)| a.to_vec());
        let iface: Vec<Type> = given.iter().map(|a| self.concrete(a)).collect();
        if callable.decl.receiver.is_none() {
            return self.associated_call(call, key, receiver, iface, args);
        }
        let ty = self.checked_ty(receiver);
        let targs: Vec<Type> = std::iter::once(ty).chain(iface).collect();
        Some(self.call_instance(call, key.to_string(), targs, Some(receiver), args))
    }
}

impl Lowerer<'_> {
    /// `T.f(args)` where the checker found interface item `key`, an
    /// associated function: the item of the type `T` is at this instance,
    /// its own or the interface's default.
    fn associated_call(
        &mut self,
        call: &Expr,
        key: &str,
        named: &Expr,
        iface: Vec<Type>,
        args: &[Expr],
    ) -> Option<Value> {
        let crate::ast::ExprKind::Name(name) = &named.kind else {
            return None;
        };
        let ty = self.concrete(&Type::Param(name.clone()));
        if matches!(ty, Type::Param(_)) {
            return None;
        }
        let (interface, item) = key.rsplit_once('.')?;
        let (key, targs) = self.item_of(&ty, interface, &iface, item)?;
        Some(self.call_instance(call, key, targs, None, args))
    }
}

/// The MIR type of interface type `ty`.
pub(super) fn interface_ty(ty: &Type) -> Ty {
    Ty::Interface(ty.to_string())
}

#[cfg(test)]
#[path = "interfaces_tests.rs"]
mod tests;
