//! Loops over values and iterators. `for x of xs` over an array (or a
//! string's bytes) keeps it in a local and steps an index; over anything with a `next`
//! method it copies the iterator into a local of its own and calls `next`
//! on that, lent `mut`, until it gives `None`. And an iterator helper
//! called as a method, `it.map(f)`, a prelude function taking its
//! receiver first.

use super::lower::{Lowerer, unsupported};
use super::lower_calls::body_name;
use super::lower_expr::Value;
use super::{
    BinOp, Callee, Const, IntTy, Operand, Place, Projection, Rvalue, Terminator, Ty, Unsupported,
};
use crate::ast::{Block, Expr, Ident};
use crate::check::{ITER, Type};

impl Lowerer<'_> {
    /// `for var of array { body }`: the array evaluated once and kept in a
    /// local of its own, then each element by index, `continue` to the step.
    pub(super) fn for_of(
        &mut self,
        label: Option<&Ident>,
        var: &Ident,
        array: &Expr,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let element = match &self.checked_ty(array) {
            crate::check::Type::Chan(crate::check::End::Recv, element) => {
                let element = self.convert_value(element, array.span)?;
                return self.for_of_receiver(label, var, array, element, body);
            }
            crate::check::Type::Array(element) | crate::check::Type::View(_, element)
                if !self.checked.iterations.contains_key(&array.id) =>
            {
                self.convert_value(element, array.span)?
            }
            // A string's bytes, by index as an array's elements.
            crate::check::Type::String => Ty::Int(IntTy {
                bits: 8,
                signed: false,
            }),
            _ => {
                return match self.checked.iterations.get(&array.id) {
                    Some(iteration) if iteration.default.is_none() => {
                        let element = iteration.element.clone();
                        self.for_of_iterator(label, var, (array, false), &element, body)
                    }
                    _ => Err(unsupported("`for … of` over an iterator", array.span)),
                };
            }
        };
        let Some(op) = self.expr(array)? else {
            return Ok(());
        };
        let array_ty = self.value_ty(array)?;
        let items = self.local(array_ty, None);
        self.assign_local(items, Rvalue::Use(op));
        let int = IntTy {
            bits: 64,
            signed: true,
        };
        let i64_ty = Ty::Int(int);
        let len = self.temp(i64_ty.clone(), Rvalue::Len(Place::local(items)));
        let counter = self.local(i64_ty.clone(), None);
        self.assign_local(counter, Rvalue::Use(Operand::Const(Const::Int(0, int))));

        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let more = self.temp(
            Ty::Bool,
            Rvalue::Binary(BinOp::Lt, i64_ty.clone(), Operand::local(counter), len, 0),
        );
        let (inside, step, exit) = (self.block(), self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond: more,
            then: inside,
            else_: exit,
        });

        self.enter(inside);
        self.scopes.push(Vec::new());
        let each = self.local(element, Some(var.name.clone()));
        let at = Place::local(items).project(Projection::Index(counter, 0, 0));
        self.assign_local(each, Rvalue::Use(Operand::Place(at)));
        self.bind(&var.name, each);
        let looped = self.in_loop(label, step, exit, None, body);
        self.scopes.pop();
        looped?;

        self.enter(step);
        let one = Operand::Const(Const::Int(1, int));
        self.assign_local(
            counter,
            Rvalue::Binary(BinOp::Add, i64_ty, Operand::local(counter), one, 0),
        );
        self.goto(head);
        self.enter(exit);
        Ok(())
    }

    /// `base.name(args)` when the checker found a function whose first
    /// parameter takes the receiver: an iterator helper.
    pub(super) fn helper_call(&mut self, call: &Expr, base: &Expr, args: &[Expr]) -> Option<Value> {
        if self.checked.qualified.contains(&call.id) {
            return None;
        }
        let key = self.checked.callees.get(&call.id)?.clone();
        let decl = self.funs.get(&key)?.decl;
        let callable = &self.funs[&key];
        if callable.owner.is_some()
            || decl.receiver.is_some()
            || decl.params.len() != args.len() + 1
        {
            return None;
        }
        let targs: Vec<Type> = (self.checked.instances.get(&call.id))
            .map(|a| a.iter().map(|t| self.concrete(t)).collect())
            .unwrap_or_default();
        Some(self.call_instance(call, key, targs, Some(base), args))
    }

    /// `for var of iterated { body }` over an iterator yielding `element`;
    /// `for var of mut iterated` (`in_place`) steps it where it is.
    pub(super) fn for_of_iterator(
        &mut self,
        label: Option<&Ident>,
        var: &Ident,
        (iterated, in_place): (&Expr, bool),
        element: &Type,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let element = self.concrete(element);
        let ty = self.checked_ty(iterated);
        let callee = match &ty {
            Type::Interface(..) => Callee::Dynamic("next".to_string(), iterated.span.start),
            Type::Struct(owner, targs) | Type::Enum(owner, targs) => {
                let own = format!("{owner}.next");
                let (key, args) =
                    match self.item_of(&ty, ITER, std::slice::from_ref(&element), "next") {
                        Some(found) => found,
                        None if self.funs.contains_key(&own) => (own, targs.clone()),
                        None => {
                            return Err(unsupported("`for … of` over an iterator", iterated.span));
                        }
                    };
                let name = body_name(&key, &self.funs[&key], &args);
                let instance = (key, args);
                if !self.called.contains(&instance) {
                    self.called.push(instance);
                }
                Callee::Fn(name)
            }
            _ => return Err(unsupported("`for … of` over an iterator", iterated.span)),
        };
        let element = self.convert_value(&element, iterated.span)?;
        let it = if in_place {
            // The body can't change what holds the iterator (the checker
            // rejects that), so its place stays valid for the whole loop.
            let Some(place) = self.place_of(iterated)? else {
                return Ok(());
            };
            place
        } else {
            let Some(op) = self.expr(iterated)? else {
                return Ok(());
            };
            // The loop steps a copy: the iterator it was given doesn't change.
            let it_ty = self.value_ty(iterated)?;
            let it = self.local(it_ty, None);
            self.assign_local(it, Rvalue::Use(op));
            Place::local(it)
        };
        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let got = self.local(Ty::Option(Box::new(element.clone())), None);
        self.fixed.insert(got);
        let next = self.block();
        self.terminate(Terminator::Call {
            callee,
            args: vec![Operand::Place(it)],
            dest: got,
            next,
            mutable: vec![0],
        });
        self.enter(next);
        let (inside, exit) = (self.block(), self.block());
        let got = Place::local(got);
        self.terminate(Terminator::SwitchVariant {
            place: got.clone(),
            targets: vec![(1, "Some".into(), inside)],
            otherwise: exit,
        });
        self.enter(inside);
        self.scopes.push(Vec::new());
        let each = self.local(element, Some(var.name.clone()));
        let payload = got.project(Projection::Payload {
            variant: "Some".into(),
            index: 0,
            boxed: false,
        });
        self.assign_local(each, Rvalue::Use(Operand::Place(payload)));
        self.bind(&var.name, each);
        let looped = self.in_loop(label, head, exit, None, body);
        self.scopes.pop();
        looped?;
        self.enter(exit);
        Ok(())
    }
}

#[cfg(test)]
#[path = "iterators_tests.rs"]
mod tests;
