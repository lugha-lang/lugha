//! Lowering calls of the program's own functions and methods. A method is a
//! function whose first parameter is its receiver; a call names the method
//! of the receiver's type as codegen does: the type's own block, or the
//! `impl I for T` block the checker's nominal call names. Each instance is
//! named as its symbol is: `size<string>`, `Circle.area@Shape`,
//! `Stack<string>.tag<f64>`.

use std::collections::HashMap;

use super::Operand;
use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use crate::ast::{Expr, ExprKind, FunDecl, Ident, Item, PassMode};
use crate::check::{Checked, Type, Unit, qualify};
use crate::modules::impls::item_name;

/// A function or method the lowering can call.
/// The functions a body may call: Lugha's, then C's, by key.
pub(super) type Known<'a> = (
    &'a HashMap<String, Callable<'a>>,
    &'a HashMap<String, &'a crate::ast::ExternDecl>,
);

pub(super) struct Callable<'a> {
    pub decl: &'a FunDecl,
    /// A method's `impl` block's type parameters, which its instances'
    /// arguments give first.
    pub block: Vec<String>,
    /// A method's type, in the block's parameters, and its own key.
    pub owner: Option<(Type, String)>,
    /// A method of a block whose owner is hidden: a built-in type's
    /// `impl` (`Label@f64`) or the prelude's `Option` block. Its body is
    /// named as a function's is, `Label@f64.label`, the block's arguments
    /// after the item.
    pub hidden: bool,
}

/// The program's functions and the methods of its and the prelude's
/// `impl` blocks, by key: `geometry.dist`, `Circle.new`,
/// `Circle.area@Shape`, `Label@f64.label`, `$prelude.$option.unwrap`.
pub(super) fn callables<'a>(units: &'a [Unit], checked: &Checked) -> HashMap<String, Callable<'a>> {
    let (mut enums, mut handles) = (Vec::new(), Vec::new());
    for unit in units {
        for item in &unit.program.items {
            match item {
                Item::Enum(e) => enums.push(qualify(unit.path, &e.name.name)),
                Item::ExternType(t) => handles.push(qualify(unit.path, &t.name.name)),
                _ => {}
            }
        }
    }
    let mut found = HashMap::new();
    // Every module's functions, the prelude's and std's included, are
    // lowered where reached, as codegen compiles them.
    for unit in units {
        for item in &unit.program.items {
            match item {
                Item::Impl(i) if let Some(owner) = checked.derives.owner_at(i.span) => {
                    let block = checked.derives.params_of(owner).unwrap_or_default();
                    let params: Vec<Type> = block.iter().map(|p| Type::Param(p.clone())).collect();
                    let Some(ty) = checked.derives.self_type(owner, &params) else {
                        continue;
                    };
                    for f in &i.methods {
                        let callable = Callable {
                            decl: f,
                            block: block.clone(),
                            owner: Some((ty.clone(), owner.to_string())),
                            hidden: true,
                        };
                        found.insert(format!("{owner}.{}", item_name(&f.name.name)), callable);
                    }
                }
                // A derive block's items: a block for every struct, tuple
                // or enum takes the type as `Self`, its one argument.
                Item::Derive(d) if let Some(owner) = checked.derives.owner_at(d.span) => {
                    let mut block = checked.derives.params_of(owner).unwrap_or_default();
                    let params: Vec<Type> = block.iter().map(|p| Type::Param(p.clone())).collect();
                    let ty = match checked.derives.self_type(owner, &params) {
                        Some(ty) => ty,
                        None => {
                            block = vec![crate::check::SELF.to_string()];
                            Type::Param(crate::check::SELF.to_string())
                        }
                    };
                    for f in &d.methods {
                        let callable = Callable {
                            decl: f,
                            block: block.clone(),
                            owner: Some((ty.clone(), owner.to_string())),
                            hidden: true,
                        };
                        found.insert(format!("{owner}.{}", item_name(&f.name.name)), callable);
                    }
                }
                // The prelude's functions too, lowered where reached:
                // `$same`, which a derived `eq` calls on each field. A
                // test is a function only in a test executable, its root.
                Item::Fun(f) if f.test.is_none() || checked.tests.is_some() => {
                    let callable = Callable {
                        decl: f,
                        block: Vec::new(),
                        owner: None,
                        hidden: false,
                    };
                    found.insert(qualify(unit.path, &f.name.name), callable);
                }
                // An interface's defaults: `Shape.describe`, whose
                // instances take the type as `Self`, then the interface's
                // arguments.
                Item::Interface(i) => {
                    let key = qualify(unit.path, &i.name.name);
                    let block: Vec<String> = std::iter::once(crate::check::SELF.to_string())
                        .chain(i.type_params.iter().map(|p| p.name.name.clone()))
                        .collect();
                    let this = Type::Param(crate::check::SELF.to_string());
                    for f in i.items.iter().filter_map(|item| item.default.as_ref()) {
                        let callable = Callable {
                            decl: f,
                            block: block.clone(),
                            owner: Some((this.clone(), key.clone())),
                            hidden: true,
                        };
                        found.insert(format!("{key}.{}", f.name.name), callable);
                    }
                }
                // An actor's methods are its state's. A block for another
                // module's type (`impl shapes.Shape for geo.Square`) is
                // keyed by that type, as the checker found it.
                Item::Impl(i) => {
                    let owned = checked.impl_owners.get(&i.span);
                    let key = match owned {
                        Some(Type::Struct(k, _) | Type::Enum(k, _)) => k.clone(),
                        Some(number) => number.to_string(),
                        None => qualify(unit.path, &i.ty.name),
                    };
                    let block: Vec<String> = i.params.iter().map(|p| p.name.name.clone()).collect();
                    let args = block.iter().map(|p| Type::Param(p.clone())).collect();
                    let ty = if let Some(Type::Struct(k, _)) = owned {
                        Type::Struct(k.clone(), args)
                    } else if let Some(Type::Enum(k, _)) = owned {
                        Type::Enum(k.clone(), args)
                    } else if let Some(number) = owned {
                        number.clone()
                    } else if enums.contains(&key) {
                        Type::Enum(key.clone(), args)
                    } else if handles.contains(&key) {
                        Type::Handle(key.clone())
                    } else {
                        Type::Struct(key.clone(), args)
                    };
                    for f in &i.methods {
                        let callable = Callable {
                            decl: f,
                            block: block.clone(),
                            owner: Some((ty.clone(), key.clone())),
                            hidden: false,
                        };
                        found.insert(format!("{key}.{}", f.name.name), callable);
                    }
                }
                _ => {}
            }
        }
    }
    found
}

/// The body name of `key`'s instance at `args`, as its symbol is spelled.
pub(super) fn body_name(key: &str, callable: &Callable, args: &[Type]) -> String {
    let spell = |args: &[Type]| {
        let args: Vec<String> = args.iter().map(Type::to_string).collect();
        if args.is_empty() {
            String::new()
        } else {
            format!("<{}>", args.join(", "))
        }
    };
    match &callable.owner {
        Some((_, owner)) if !callable.hidden => {
            let (block, own) = args.split_at(callable.block.len().min(args.len()));
            let method = &key[owner.len() + 1..];
            format!("{owner}{}.{method}{}", spell(block), spell(own))
        }
        _ => format!("{key}{}", spell(args)),
    }
}

impl Lowerer<'_> {
    /// `base.name(args)` when it calls one of the program's methods or
    /// associated functions; `None` for anything else.
    pub fn method_call(
        &mut self,
        call: &Expr,
        base: &Expr,
        name: &Ident,
        args: &[Expr],
    ) -> Option<Value> {
        // `Shape.area(c, …)` is `c.area(…)`.
        let (receiver, rest) = match args {
            [first, rest @ ..] if self.checked.qualified.contains(&call.id) => (first, rest),
            _ => (base, args),
        };
        let receiver_ty = self.checked_ty(receiver);
        // Through a derivable bound, or on a built-in type: the item of the
        // block covering the type, unless the type has its own.
        if let Some(interface) = self.checked.derived.get(&call.id)
            && let Some(target) = self.block_item(call, interface, &receiver_ty, &name.name)
        {
            // `T.zero()` names a type, not a receiver.
            let takes = self.funs[&target.key].decl.receiver.is_some();
            let receiver = takes.then_some(receiver);
            return Some(self.call_instance(call, target.key, target.args, receiver, rest));
        }
        let (key, receiver, targs) = match &receiver_ty {
            Type::Struct(owner, targs) | Type::Enum(owner, targs) => {
                let chosen = self.impl_method(call, &receiver_ty, &name.name);
                (format!("{owner}.{chosen}"), Some(receiver), targs.clone())
            }
            // A method of a C type's own block.
            Type::Handle(owner) => {
                let chosen = self.impl_method(call, &receiver_ty, &name.name);
                (format!("{owner}.{chosen}"), Some(receiver), Vec::new())
            }
            // `T.f(…)`: the checker names the associated function.
            Type::Unit => (
                self.checked.callees.get(&call.id)?.clone(),
                None,
                Vec::new(),
            ),
            // `o.unwrap()`: a method of a block with a hidden owner.
            _ => match self.checked.callees.get(&call.id) {
                Some(key) if self.funs.get(key).is_some_and(|c| c.hidden) => {
                    (key.clone(), Some(receiver), Vec::new())
                }
                _ => return None,
            },
        };
        let callable = self.funs.get(&key)?;
        // A function of the same name isn't a method.
        callable.owner.as_ref()?;
        let (block, own) = (callable.block.len(), callable.decl.type_params.len());
        let given: Vec<Type> = self
            .checked
            .instances
            .get(&call.id)
            .map(|a| a.iter().map(|t| self.concrete(t)).collect())
            .unwrap_or_default();
        // Through a bound the checker may record no instance: the
        // receiver's own type arguments name it.
        let instance = if given.len() == block + own {
            given
        } else if targs.len() == block && given.len() == own {
            targs.into_iter().chain(given).collect()
        } else if matches!(&callable.owner, Some((Type::Param(p), _)) if p == crate::check::SELF) {
            // An interface's default, at the receiver's type.
            return None;
        } else {
            return Some(Err(unsupported("a call of a generic method", call.span)));
        };
        let receiver = receiver.filter(|_| callable.decl.receiver.is_some());
        // A method reports its name's place to a `@caller_location` one.
        self.call_place = Some(name.span.start);
        Some(self.call_instance(call, key, instance, receiver, rest))
    }

    /// The item of interface `interface`'s block covering `ty` that a call
    /// of `name` reaches, when the program or prelude has one written.
    pub(super) fn block_item(
        &self,
        call: &Expr,
        interface: &str,
        ty: &Type,
        name: &str,
    ) -> Option<crate::check::Instance> {
        let at: Option<Vec<Type>> = (self.checked.nominal_calls.get(&call.id))
            .map(|(_, a)| a.iter().map(|t| self.concrete(t)).collect());
        let derives = &self.checked.derives;
        let target = derives.target_at(interface, at.as_deref(), name, ty, |_| false)?;
        self.funs.contains_key(&target.key).then_some(target)
    }

    /// The name of the method of `ty`'s blocks that a call of `name`
    /// reaches: an `impl I for T` block's when the checker found the call
    /// to be an interface's item, else the type's own.
    pub(super) fn impl_method(&self, call: &Expr, ty: &Type, name: &str) -> String {
        let (Some((key, args)), Type::Struct(owner, targs) | Type::Enum(owner, targs)) =
            (self.checked.nominal_calls.get(&call.id), ty)
        else {
            return name.to_string();
        };
        let args: Vec<Type> = args.iter().map(|a| self.concrete(a)).collect();
        match crate::check::find_impl(&self.checked.impls, owner, targs, key, &args) {
            Some(entry) => entry.method(name),
            None => name.to_string(),
        }
    }

    /// A call of `key`'s instance at `targs`, the receiver (if any) first.
    pub fn call_instance(
        &mut self,
        call: &Expr,
        key: String,
        targs: Vec<Type>,
        receiver: Option<&Expr>,
        args: &[Expr],
    ) -> Value {
        let callable = &self.funs[&key];
        // An iterator helper takes its receiver as its first parameter.
        let first_param = receiver.is_some() && callable.decl.receiver.is_none();
        if callable.decl.params.len() != args.len() + usize::from(first_param) {
            return Err(unsupported(
                "a call leaving out default arguments",
                call.span,
            ));
        }
        let name = body_name(&key, callable, &targs);
        // Which operands are lent, a `mut self` receiver first.
        let decl = callable.decl;
        let lent_self = decl.receiver.as_ref().is_some_and(|r| r.mutable);
        let lent: Vec<bool> = (receiver
            .filter(|_| !first_param)
            .map(|_| lent_self)
            .into_iter())
        .chain(
            decl.params
                .iter()
                .map(|p| matches!(p.mode, Some((PassMode::Mut, _)))),
        )
        .collect();
        let all: Vec<&Expr> = receiver.into_iter().chain(args).collect();
        let mut operands = Vec::new();
        let mut mutable = Vec::new();
        // Which operands hold counts, the lent ones left out.
        let mut counts = Vec::new();
        for (i, arg) in all.iter().enumerate() {
            if lent.get(i).copied().unwrap_or(false) {
                // `mut c` and a `mut self` receiver lend their place.
                let at = match &arg.kind {
                    ExprKind::Pass(PassMode::Mut, place) => place,
                    _ => *arg,
                };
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
            counts.push((i, super::count::holds_counts(&ty, self.checked)));
            operands.push(self.settle(value, &all[i + 1..], ty));
        }
        // A `@caller_location` callee gets this call's place, or the
        // place this function was given when it is one too.
        let at = self.call_place.take().unwrap_or(call.span.start);
        if self.checked.located.contains(&key) {
            operands.push(match self.located {
                Some(place) => Operand::local(place),
                None => Operand::Const(super::Const::Str(self.place_text(at))),
            });
        }
        let instance = (key, targs);
        let callee = self.direct(name, instance, &counts);
        self.finish_call(call, callee, operands, mutable)
    }
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mut_tests.rs"]
mod mut_tests;
