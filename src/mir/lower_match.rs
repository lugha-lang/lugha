//! Lowering patterns: `match`, `if let`, `while let` and `let … else`.
//! Each arm is a chain of tests in the order written, going to the next
//! arm on the first that fails; its bindings are copies, made once every
//! test passed.

use super::lower::{Lowerer, unit, unsupported};
use super::lower_control::Loop;
use super::lower_expr::Value;
use super::{
    Aggregate, BinOp, BlockId, Const, Local, Operand, Place, Projection, Rvalue, Terminator, Ty,
    Unsupported,
};
use crate::ast::{Arm, Block, Expr, Ident, IfLet, Pattern, PatternKind};
use crate::check::Type;

/// What a pattern binds: each name, where its value is, and its type.
type Bindings = Vec<(String, Place, Ty)>;

impl Lowerer<'_> {
    /// `match scrutinee { arms }`.
    pub fn match_(&mut self, expr: &Expr, scrutinee: &Expr, arms: &[Arm]) -> Value {
        let Some((place, ty)) = self.scrutinee(scrutinee)? else {
            return Ok(None);
        };
        let result_ty = self.ty_of(expr)?;
        let result = match &result_ty {
            Some(Ty::Unit) | None => None,
            Some(t) => Some(self.local(t.clone(), None)),
        };
        let join = self.block();
        for arm in arms {
            let fail = self.block();
            let bindings = self.test(&place, &ty, &arm.pattern, fail)?;
            self.scopes.push(Vec::new());
            let lent = self.lent_by(&place, arm);
            self.bind_all(bindings, lent);
            let guarded = match &arm.guard {
                Some(guard) => self.guard(guard, fail),
                None => Ok(true),
            };
            let value = match guarded {
                Ok(true) => self.expr(&arm.body),
                Ok(false) => Ok(None),
                Err(e) => Err(e),
            };
            self.scopes.pop();
            if let (Some(value), Some(result)) = (value?, result) {
                self.assign_local(result, Rvalue::Use(value));
            }
            self.goto(join);
            self.enter(fail);
        }
        // The checker proved the arms cover every value.
        self.terminate(Terminator::Unreachable);
        if result_ty.is_none() {
            return Ok(None);
        }
        self.enter(join);
        Ok(Some(result.map_or_else(unit, Operand::local)))
    }

    /// `if let pattern = scrutinee { then } else { … }`.
    pub fn if_let(&mut self, expr: &Expr, if_let: &IfLet) -> Value {
        let Some((place, ty)) = self.scrutinee(&if_let.scrutinee)? else {
            return Ok(None);
        };
        let result_ty = self.ty_of(expr)?;
        let result = match &result_ty {
            Some(Ty::Unit) | None => None,
            Some(t) => Some(self.local(t.clone(), None)),
        };
        let (fail, join) = (self.block(), self.block());
        let bindings = self.test(&place, &ty, &if_let.pattern, fail)?;
        self.scopes.push(Vec::new());
        self.bind_all(bindings, None);
        let value = self.block_value(&if_let.then);
        self.scopes.pop();
        self.arm_value(value?, result, join);
        self.enter(fail);
        let value = match &if_let.else_ {
            Some(else_) => self.expr(else_)?,
            None => Some(unit()),
        };
        self.arm_value(value, result, join);
        if result_ty.is_none() {
            return Ok(None);
        }
        self.enter(join);
        Ok(Some(result.map_or_else(unit, Operand::local)))
    }

    /// `[label:] while let pattern = scrutinee { body }`: the scrutinee is
    /// evaluated before each round.
    pub fn while_let(
        &mut self,
        label: Option<&Ident>,
        pattern: &Pattern,
        scrutinee: &Expr,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let Some((place, ty)) = self.scrutinee(scrutinee)? else {
            return Ok(());
        };
        let exit = self.block();
        let bindings = self.test(&place, &ty, pattern, exit)?;
        self.loops.push(Loop {
            label: label.map(|l| l.name.clone()),
            exit,
            head,
            result: None,
            defers: self.defers.len(),
        });
        self.scopes.push(Vec::new());
        self.bind_all(bindings, None);
        let value = self.scoped(body);
        self.scopes.pop();
        self.loops.pop();
        value?;
        self.goto(head);
        self.enter(exit);
        Ok(())
    }

    /// `let pattern = init else { … };` (or a plain destructuring `let`,
    /// with no `else`): the bindings stay in scope after it.
    pub fn let_else(
        &mut self,
        pattern: &Pattern,
        init: &Expr,
        else_: Option<&Block>,
    ) -> Result<(), Unsupported> {
        let Some((place, ty)) = self.scrutinee(init)? else {
            return Ok(());
        };
        let fail = self.block();
        let bindings = self.test(&place, &ty, pattern, fail)?;
        self.bind_all(bindings, None);
        let after = self.current;
        self.current = Some(fail);
        match else_ {
            Some(block) => {
                self.scoped(block)?;
                // The `else` must leave; the checker made sure it does.
                if self.current.is_some() {
                    self.terminate(Terminator::Unreachable);
                }
            }
            // No `else`: the checker proved the pattern always matches.
            None => self.terminate(Terminator::Unreachable),
        }
        self.current = after;
        Ok(())
    }

    /// The scrutinee, evaluated once, as a place, with its checked type.
    fn scrutinee(&mut self, expr: &Expr) -> Result<Option<(Place, Type)>, Unsupported> {
        let Some(op) = self.expr(expr)? else {
            return Ok(None);
        };
        let place = self.held_place(op, expr)?;
        Ok(Some((place, self.checked_ty(expr))))
    }

    /// `inner?`: the `Some` or `Ok` payload, or an early return of the
    /// function's own `None`, or `Err` with the error.
    pub fn try_(&mut self, inner: &Expr) -> Value {
        let Some((place, ty)) = self.scrutinee(inner)? else {
            return Ok(None);
        };
        let (pass, fail) = match ty {
            Type::Option(_) => ("Some", "None"),
            _ => ("Ok", "Err"),
        };
        let variants = self.variants(&ty, inner.span)?;
        let at = |all: &[(String, Vec<Type>)], name: &str| all.iter().position(|(v, _)| v == name);
        let (Some(pass_at), Some(fail_at)) = (at(&variants, pass), at(&variants, fail)) else {
            return Err(unsupported("`?` on this type", inner.span));
        };
        let ret = self.ret.clone();
        let returned = self.variants(&ret, inner.span)?;
        let Some(ret_at) = at(&returned, fail) else {
            return Err(unsupported("`?` returning this type", inner.span));
        };
        let (passed, failed) = (self.block(), self.block());
        self.terminate(Terminator::SwitchVariant {
            place: place.clone(),
            targets: vec![(pass_at as u32, pass.to_string(), passed)],
            otherwise: failed,
        });
        self.enter(failed);
        let payload = |s: &Self, variant: &str, index: usize, slot: &Type| {
            place.project(Projection::Payload {
                variant: variant.to_string(),
                index: index as u32,
                boxed: s.boxed(&ty, slot),
            })
        };
        let mut errors: Vec<Operand> = variants[fail_at]
            .1
            .iter()
            .enumerate()
            .map(|(i, slot)| Operand::Place(payload(self, fail, i, slot)))
            .collect();
        // A concrete error returned as the interface error the function
        // gives: boxed, or upcast from another interface.
        if let Some(to) = self.checked.try_conversions.get(&inner.id).cloned()
            && let [error] = &mut errors[..]
        {
            let to = self.concrete(&to);
            let from = variants[fail_at].1[0].clone();
            let rvalue = match &from {
                Type::Interface(..) => Rvalue::Upcast(error.clone(), to.to_string()),
                _ => Rvalue::Box(error.clone(), self.table(&from, &to, inner.span)?),
            };
            let ty = self.convert_value(&to, inner.span)?;
            *error = self.temp(ty, rvalue);
        }
        let boxed = returned[ret_at]
            .1
            .iter()
            .map(|slot| self.boxed(&ret, slot))
            .collect();
        let error = Aggregate::Variant {
            name: ret.to_string(),
            variant: fail.to_string(),
            index: ret_at as u32,
            boxed,
        };
        self.assign_local(Local(0), Rvalue::Aggregate(error, errors));
        self.run_defers(0)?;
        if self.current.is_some() {
            self.terminate(Terminator::Return);
        }
        self.enter(passed);
        let value = payload(self, pass, 0, &variants[pass_at].1[0]);
        Ok(Some(Operand::Place(value)))
    }

    /// An arm's guard: on to the body when it holds, else to `fail`.
    fn guard(&mut self, guard: &Expr, fail: BlockId) -> Result<bool, Unsupported> {
        let Some(cond) = self.expr(guard)? else {
            return Ok(false);
        };
        let body = self.block();
        self.terminate(Terminator::Branch {
            cond,
            then: body,
            else_: fail,
        });
        self.enter(body);
        Ok(true)
    }

    /// An arm's value into `result`, then on to `join`.
    fn arm_value(&mut self, value: Option<Operand>, result: Option<super::Local>, join: BlockId) {
        if let (Some(value), Some(result)) = (value, result) {
            self.assign_local(result, Rvalue::Use(value));
        }
        self.goto(join);
    }

    /// Copies each binding into a new local, in the current scope.
    fn bind_all(&mut self, bindings: Bindings, lent: Option<(Local, Vec<String>)>) {
        for (name, place, ty) in bindings {
            let local = self.local(ty, Some(name.clone()));
            // Borrowed from the matched local, unless the arm's own (`mut`).
            if let Some((from, own)) = &lent
                && place.local == *from
                && !own.contains(&name)
                && self.locals[local.0 as usize].counted
            {
                self.locals[local.0 as usize].borrows = Some(*from);
            }
            self.assign_local(local, Rvalue::Use(Operand::Place(place)));
            self.bind(&name, local);
        }
    }

    /// Tests `place`, of type `ty`, against `pattern`: control goes on in
    /// the current block when it matches, to `fail` when it doesn't.
    fn test(
        &mut self,
        place: &Place,
        ty: &Type,
        pattern: &Pattern,
        fail: BlockId,
    ) -> Result<Bindings, Unsupported> {
        let span = pattern.span;
        let mut bindings = Vec::new();
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Binding(name) => {
                bindings.push((
                    name.name.clone(),
                    place.clone(),
                    self.convert_value(ty, span)?,
                ));
            }
            PatternKind::Mut(inner) => return self.test(place, ty, inner, fail),
            PatternKind::Int { .. } | PatternKind::Char(_) => {
                let value = pattern
                    .literal_value()
                    .expect("an integer or char pattern has a value");
                let (value, ty) = scalar(ty, value, span)?;
                self.compare(BinOp::Eq, place, value, ty, fail);
            }
            PatternKind::Bool(b) => self.compare(BinOp::Eq, place, Const::Bool(*b), Ty::Bool, fail),
            PatternKind::Range { lo, hi, inclusive } => {
                let (Some(lo), Some(hi)) = (lo.literal_value(), hi.literal_value()) else {
                    return Err(unsupported("a range pattern of this kind", span));
                };
                let (lo, at) = scalar(ty, lo, span)?;
                let (hi, _) = scalar(ty, hi, span)?;
                self.compare(BinOp::Ge, place, lo, at.clone(), fail);
                let op = if *inclusive { BinOp::Le } else { BinOp::Lt };
                self.compare(op, place, hi, at, fail);
            }
            PatternKind::Variant(name, payloads) => {
                let variants = self.variants(ty, span)?;
                let Some(index) = variants.iter().position(|(v, _)| *v == name.name) else {
                    return Err(unsupported("a variant pattern of this kind", span));
                };
                let matched = self.block();
                self.terminate(Terminator::SwitchVariant {
                    place: place.clone(),
                    targets: vec![(index as u32, name.name.clone(), matched)],
                    otherwise: fail,
                });
                self.enter(matched);
                let types = &variants[index].1;
                for (i, sub) in payloads.iter().flatten().enumerate() {
                    let at = place.project(Projection::Payload {
                        variant: name.name.clone(),
                        index: i as u32,
                        boxed: self.boxed(ty, &types[i]),
                    });
                    bindings.extend(self.test(&at, &types[i], sub, fail)?);
                }
            }
            // `()` has one value, which it always matches.
            PatternKind::Tuple(items) if items.is_empty() => {}
            PatternKind::Tuple(items) => {
                let fields = self.fields(ty, span)?;
                for (i, sub) in items.iter().enumerate() {
                    let at = place.project(Projection::Field {
                        index: i as u32,
                        name: fields[i].0.clone(),
                    });
                    bindings.extend(self.test(&at, &fields[i].1, sub, fail)?);
                }
            }
            PatternKind::Struct(sp) => {
                let fields = self.fields(ty, span)?;
                for (field, sub) in &sp.fields {
                    let Some(i) = fields.iter().position(|(n, _)| *n == field.name) else {
                        return Err(unsupported(&format!("the field `{}`", field.name), span));
                    };
                    let at = place.project(Projection::Field {
                        index: i as u32,
                        name: field.name.clone(),
                    });
                    bindings.extend(self.test(&at, &fields[i].1, sub, fail)?);
                }
            }
            PatternKind::Or(alternatives) => {
                let matched = self.block();
                // Each alternative binds the same names at the same types
                // (the checker's rule), each from its own place: copied
                // into one local per name, which the arm reads.
                let mut shared: Vec<(String, Local, Ty)> = Vec::new();
                for (i, alt) in alternatives.iter().enumerate() {
                    let last = i + 1 == alternatives.len();
                    let next = if last { fail } else { self.block() };
                    for (name, at, bound) in self.test(place, ty, alt, next)? {
                        let local = match shared.iter().find(|(n, ..)| *n == name) {
                            Some((_, local, _)) => *local,
                            None => {
                                let local = self.local(bound.clone(), None);
                                shared.push((name, local, bound));
                                local
                            }
                        };
                        self.assign_local(local, Rvalue::Use(Operand::Place(at)));
                    }
                    self.goto(matched);
                    if !last {
                        self.enter(next);
                    }
                }
                self.enter(matched);
                bindings.extend((shared.into_iter()).map(|(n, l, t)| (n, Place::local(l), t)));
            }
            PatternKind::Str(text) => {
                let text = Const::Str(text.clone());
                self.compare(BinOp::Eq, place, text, Ty::Str, fail);
            }
            PatternKind::Type(name, written) => {
                let inside = self.written(written)?;
                let read = Operand::Place(place.clone());
                let holds = self.temp(Ty::Bool, Rvalue::Holds(read, inside.clone()));
                let on = self.block();
                self.terminate(Terminator::Branch {
                    cond: holds,
                    then: on,
                    else_: fail,
                });
                self.enter(on);
                if let Some(name) = name {
                    let at = place.project(Projection::Inside(inside.clone()));
                    bindings.push((name.name.clone(), at, inside));
                }
            }
            // `== e`: the value equals `e`'s, a constant's or a literal's.
            PatternKind::Const(e) => {
                let at = super::lower_types::value(ty, span)?;
                let built_in = matches!(
                    at,
                    Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Float(_) | Ty::Str
                );
                // Any other type compares through its `eq`, as `==` does.
                let eq = match built_in {
                    true => None,
                    false => Some(self.derived_item(ty, crate::check::EQ, "eq", e)?),
                };
                let Some(value) = self.expr(e)? else {
                    return Ok(bindings);
                };
                let read = Operand::Place(place.clone());
                let holds = match eq {
                    None => self.temp(Ty::Bool, Rvalue::Binary(BinOp::Eq, at, read, value, 0)),
                    Some((key, targs)) => self.call_body(key, targs, vec![read, value], Ty::Bool),
                };
                let on = self.block();
                self.terminate(Terminator::Branch {
                    cond: holds,
                    then: on,
                    else_: fail,
                });
                self.enter(on);
            }
        }
        Ok(bindings)
    }

    /// `place op value`: on when it holds, to `fail` when it doesn't.
    fn compare(&mut self, op: BinOp, place: &Place, value: Const, ty: Ty, fail: BlockId) {
        let read = Operand::Place(place.clone());
        let holds = self.temp(
            Ty::Bool,
            Rvalue::Binary(op, ty, read, Operand::Const(value), 0),
        );
        let on = self.block();
        self.terminate(Terminator::Branch {
            cond: holds,
            then: on,
            else_: fail,
        });
        self.enter(on);
    }
}

/// The integer type of a literal or range pattern's scrutinee.
/// A literal pattern's `value` as a constant of the matched type `ty`, an
/// integer or a `char`, and that type.
fn scalar(ty: &Type, value: i128, span: crate::span::Span) -> Result<(Const, Ty), Unsupported> {
    match super::lower_types::convert(ty, span)? {
        Some(Ty::Int(int)) => Ok((Const::Int(value, int), Ty::Int(int))),
        Some(Ty::Char) => {
            let c = u32::try_from(value).ok().and_then(char::from_u32);
            let c = c.expect("the lexer took only scalar values");
            Ok((Const::Char(c), Ty::Char))
        }
        _ => Err(unsupported("a pattern of this type", span)),
    }
}
