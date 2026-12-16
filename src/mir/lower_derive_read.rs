//! Lowering the derive intrinsics that read a value, unrolled for the
//! instance's `Self` as codegen does:
//!
//! - `derive.fields(x, ctx, f)`: `f(ctx, name, field)` per field of a
//!   struct or tuple, in order, the results an array;
//! - `derive.variant(x, ctx, f)`: an enum value's variant name, and
//!   `f(ctx, name, payload)` per payload, the variant's name for each;
//! - `derive.fold(x, init, f)`: `init` threaded through
//!   `f(acc, name, part)` per field, or per payload of the variant at
//!   hand, named by the variant;
//! - `derive.index(x)`: the variant's position;
//! - `derive.name(x)`: a struct's name as written, `Point`;
//! - `derive.options()`: the type's `@json` options, as
//!   `(name, option, value)` rows.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::lower_operators::I64;
use super::rvalue::Aggregate;
use super::{BlockId, Const, Operand, Place, Projection, Rvalue, Terminator, Ty};
use crate::ast::Expr;
use crate::check::{SELF, Type};

/// One part of a value: its name, its type and the step to it.
type Part = (String, Type, Projection);

impl Lowerer<'_> {
    /// `derive.<op>(args)` for the intrinsics that read a value.
    pub(super) fn derive_read(&mut self, call: &Expr, op: &str, args: &[Expr]) -> Value {
        let me = self.concrete(&Type::Param(SELF.to_string()));
        if op == "name" {
            let name = match &me {
                Type::Struct(key, _) => key.rsplit('.').next().unwrap_or(key).to_string(),
                other => other.to_string(),
            };
            return Ok(Some(Operand::Const(Const::Str(name))));
        }
        if op == "options" {
            return self.options_rows(&me, call);
        }
        let me_ty = self.convert_value(&me, call.span)?;
        let Some(x) = self.expr(&args[0])? else {
            return Ok(None);
        };
        let x = match x {
            Operand::Place(place) => place,
            other => match self.temp(me_ty, Rvalue::Use(other)) {
                Operand::Place(place) => place,
                _ => unreachable!("a temporary is a place"),
            },
        };
        let out = self.value_ty(call)?;
        if op == "index" {
            return self.variant_index(&me, &x, call);
        }
        let Some(ctx) = self.expr(&args[1])? else {
            return Ok(None);
        };
        let f = self.checked.callees[&call.id].clone();
        match (op, &me) {
            ("fields", Type::Struct(..)) => {
                let parts = self.struct_parts(&me, call)?;
                let Ty::Array(item) = &out else {
                    unreachable!("checked: `fields` gives an array")
                };
                let results = self.each_part(&f, &ctx, &x, parts, (**item).clone());
                Ok(Some(
                    self.temp(out, Rvalue::Aggregate(Aggregate::Array, results)),
                ))
            }
            ("fold", Type::Struct(..)) => {
                let parts = self.struct_parts(&me, call)?;
                Ok(Some(self.fold_parts(&f, ctx, &x, parts, out)))
            }
            ("fold" | "variant", Type::Enum(..) | Type::Option(_)) => {
                self.per_variant(op, &f, ctx, (&me, &x), out, call)
            }
            _ => Err(unsupported(&format!("`derive.{op}` on `{me}`"), call.span)),
        }
    }

    /// The fields of struct or tuple `me`, with the steps to them.
    fn struct_parts(&self, me: &Type, call: &Expr) -> Result<Vec<Part>, super::Unsupported> {
        let fields = self.fields(me, call.span)?;
        Ok((fields.into_iter().enumerate())
            .map(|(i, (name, ty))| {
                let step = Projection::Field {
                    index: i as u32,
                    name: name.clone(),
                };
                (name, ty, step)
            })
            .collect())
    }

    /// `f(ctx, name, part)` per part, named `name` (the part's own, or
    /// the variant's when given): their results, of type `item`.
    fn each_part(
        &mut self,
        f: &str,
        ctx: &Operand,
        x: &Place,
        parts: Vec<Part>,
        item: Ty,
    ) -> Vec<Operand> {
        let mut results = Vec::with_capacity(parts.len());
        for (name, ty, step) in parts {
            let args = vec![
                ctx.clone(),
                Operand::Const(Const::Str(name)),
                Operand::Place(x.project(step)),
            ];
            results.push(self.call_body(f.to_string(), vec![ty], args, item.clone()));
        }
        results
    }

    /// `acc` threaded through `f(acc, name, part)` per part.
    fn fold_parts(
        &mut self,
        f: &str,
        init: Operand,
        x: &Place,
        parts: Vec<Part>,
        acc: Ty,
    ) -> Operand {
        let mut now = init;
        for (name, ty, step) in parts {
            let args = vec![
                now,
                Operand::Const(Const::Str(name)),
                Operand::Place(x.project(step)),
            ];
            now = self.call_body(f.to_string(), vec![ty], args, acc.clone());
        }
        now
    }

    /// `fold` or `variant` on an enum: a switch on `x`'s variant, each
    /// arm going through its payloads, named by the variant.
    fn per_variant(
        &mut self,
        op: &str,
        f: &str,
        ctx: Operand,
        (me, x): (&Type, &Place),
        out: Ty,
        call: &Expr,
    ) -> Value {
        let variants = self.variants(me, call.span)?;
        // `variant`'s array of results, and what each is.
        let array = match op {
            "variant" => match self.fields(&self.checked_ty(call), call.span)?.get(1) {
                Some((_, array @ Type::Array(item))) => Some((
                    self.convert_value(item, call.span)?,
                    self.convert_value(array, call.span)?,
                )),
                _ => unreachable!("checked: `variant` gives a name and an array"),
            },
            _ => None,
        };
        let result = self.local(out.clone(), None);
        let firsts: Vec<BlockId> = variants.iter().map(|_| self.block()).collect();
        let (unreachable, join) = (self.block(), self.block());
        self.terminate(Terminator::SwitchVariant {
            place: x.clone(),
            targets: (variants.iter().enumerate())
                .map(|(i, (name, _))| (i as u32, name.clone(), firsts[i]))
                .collect(),
            otherwise: unreachable,
        });
        self.enter(unreachable);
        self.terminate(Terminator::Unreachable);
        for (i, (variant, payloads)) in variants.iter().enumerate() {
            self.enter(firsts[i]);
            let parts: Vec<Part> = (payloads.iter().enumerate())
                .map(|(j, ty)| {
                    let step = Projection::Payload {
                        variant: variant.clone(),
                        index: j as u32,
                        boxed: self.boxed(me, ty),
                    };
                    (variant.clone(), ty.clone(), step)
                })
                .collect();
            let value = match &array {
                None => self.fold_parts(f, ctx.clone(), x, parts, out.clone()),
                Some((item, array_ty)) => {
                    let pair = self.checked_ty(call).to_string();
                    let results = self.each_part(f, &ctx, x, parts, item.clone());
                    let array = self.temp(
                        array_ty.clone(),
                        Rvalue::Aggregate(Aggregate::Array, results),
                    );
                    let pair = Aggregate::Struct {
                        name: pair,
                        fields: vec!["0".into(), "1".into()],
                    };
                    let name = Operand::Const(Const::Str(variant.clone()));
                    self.temp(out.clone(), Rvalue::Aggregate(pair, vec![name, array]))
                }
            };
            self.assign_local(result, Rvalue::Use(value));
            self.goto(join);
        }
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }

    /// `derive.options()`: `me`'s `@json` options, a row per option.
    fn options_rows(&mut self, me: &Type, call: &Expr) -> Value {
        let out = self.value_ty(call)?;
        let row = match self.checked_ty(call) {
            Type::Array(row) => *row,
            _ => unreachable!("checked: `(string, string, string)[]`"),
        };
        let row_ty = self.convert_value(&row, call.span)?;
        let key = match me {
            Type::Struct(k, _) | Type::Enum(k, _) => k.clone(),
            _ => String::new(),
        };
        let rows = self
            .checked
            .json_options
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let mut values = Vec::with_capacity(rows.len());
        for (name, option, value) in rows {
            let parts = [name, option, value].map(|t| Operand::Const(Const::Str(t)));
            let aggregate = Aggregate::Struct {
                name: row.to_string(),
                fields: vec!["0".into(), "1".into(), "2".into()],
            };
            values.push(self.temp(row_ty.clone(), Rvalue::Aggregate(aggregate, parts.to_vec())));
        }
        Ok(Some(
            self.temp(out, Rvalue::Aggregate(Aggregate::Array, values)),
        ))
    }

    /// `derive.index(x)`: the position of `x`'s variant, an `i64`.
    fn variant_index(&mut self, me: &Type, x: &Place, call: &Expr) -> Value {
        let variants = self.variants(me, call.span)?;
        let result = self.local(I64, None);
        let firsts: Vec<BlockId> = variants.iter().map(|_| self.block()).collect();
        let (unreachable, join) = (self.block(), self.block());
        self.terminate(Terminator::SwitchVariant {
            place: x.clone(),
            targets: (variants.iter().enumerate())
                .map(|(i, (name, _))| (i as u32, name.clone(), firsts[i]))
                .collect(),
            otherwise: unreachable,
        });
        self.enter(unreachable);
        self.terminate(Terminator::Unreachable);
        let int = match I64 {
            Ty::Int(int) => int,
            _ => unreachable!("`I64` is an integer type"),
        };
        for (i, first) in firsts.into_iter().enumerate() {
            self.enter(first);
            let position = Operand::Const(Const::Int(i as i128, int));
            self.assign_local(result, Rvalue::Use(position));
            self.goto(join);
        }
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }
}
