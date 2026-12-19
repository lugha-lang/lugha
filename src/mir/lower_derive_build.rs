//! Lowering the derive intrinsics that build a value, unrolled for the
//! instance's `Self` as codegen does:
//!
//! - `derive.build(ctx, f)`: a struct or tuple, each field made by
//!   `f(ctx, name, at, of): Result<F, E>` in order, the first `Err`
//!   returned;
//! - `derive.build_variant(name, ctx, f)`: `None` for a name no variant
//!   has, else that variant, its payloads made as `build` makes fields,
//!   each named by the variant;
//! - `derive.variants()`: each variant's name and payload count.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::lower_operators::I64;
use super::rvalue::Aggregate;
use super::{BinOp, BlockId, Const, Local, Operand, Projection, Rvalue, Terminator, Ty};
use crate::ast::Expr;
use crate::check::{RESULT, SELF, Type};
use crate::span::Span;

impl Lowerer<'_> {
    /// `derive.<op>(args)` for the intrinsics that build a value.
    pub(super) fn derive_build(&mut self, call: &Expr, op: &str, args: &[Expr]) -> Value {
        let me = self.concrete(&Type::Param(SELF.to_string()));
        let out = self.checked_ty(call);
        if op == "variants" {
            return self.variant_rows(&me, call);
        }
        let name = match op {
            "build_variant" => match self.expr(&args[0])? {
                Some(name) => Some(name),
                None => return Ok(None),
            },
            _ => None,
        };
        let Some(ctx) = self.expr(&args[args.len() - 2])? else {
            return Ok(None);
        };
        let f = self.checked.callees[&call.id].clone();
        let result = self.local(self.convert_value(&out, call.span)?, None);
        let join = self.block();
        match (name, &me) {
            (None, Type::Struct(..)) => {
                let fields = self.fields(&me, call.span)?;
                let made = Made {
                    f: &f,
                    ctx: &ctx,
                    out: &out,
                    result,
                    join,
                };
                let Some(values) = self.made(&made, &fields, &out, call.span)? else {
                    return Ok(None);
                };
                let aggregate = Aggregate::Struct {
                    name: me.to_string(),
                    fields: fields.iter().map(|(n, _)| n.clone()).collect(),
                };
                let me_ty = self.convert_value(&me, call.span)?;
                let built = self.temp(me_ty, Rvalue::Aggregate(aggregate, values));
                let ok = self.make_variant(&out, "Ok", vec![built], call.span)?;
                self.assign_local(result, Rvalue::Use(ok));
                self.goto(join);
            }
            (Some(name), Type::Enum(..) | Type::Option(_)) => {
                let Type::Option(inner) = &out else {
                    unreachable!("checked: `Option<Result<Self, E>>`")
                };
                let inner = (**inner).clone();
                for (variant, payloads) in self.variants(&me, call.span)? {
                    let same = self.temp(
                        Ty::Bool,
                        Rvalue::Binary(
                            BinOp::Eq,
                            Ty::Str,
                            name.clone(),
                            Operand::Const(Const::Str(variant.clone())),
                            0,
                        ),
                    );
                    let (this, next) = (self.block(), self.block());
                    self.terminate(Terminator::Branch {
                        cond: same,
                        then: this,
                        else_: next,
                    });
                    self.enter(this);
                    let fields: Vec<(String, Type)> = payloads
                        .iter()
                        .map(|p| (variant.clone(), p.clone()))
                        .collect();
                    let made = Made {
                        f: &f,
                        ctx: &ctx,
                        out: &out,
                        result,
                        join,
                    };
                    let Some(values) = self.made(&made, &fields, &inner, call.span)? else {
                        return Ok(None);
                    };
                    let built = self.make_variant(&me, &variant, values, call.span)?;
                    let ok = self.make_variant(&inner, "Ok", vec![built], call.span)?;
                    let some = self.make_variant(&out, "Some", vec![ok], call.span)?;
                    self.assign_local(result, Rvalue::Use(some));
                    self.goto(join);
                    self.enter(next);
                }
                let none = self.make_variant(&out, "None", Vec::new(), call.span)?;
                self.assign_local(result, Rvalue::Use(none));
                self.goto(join);
            }
            _ => return Err(unsupported(&format!("`derive.{op}` on `{me}`"), call.span)),
        }
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }

    /// Each of `fields` made by `f(ctx, name, at, of)`, in order: their
    /// values, or `None` past the code. On the first `Err`, its error,
    /// as `Err` of `result_ty` (wrapped in `Some` when the intrinsic's
    /// result is an `Option`), is the result, and control goes to `join`.
    fn made(
        &mut self,
        made: &Made,
        fields: &[(String, Type)],
        result_ty: &Type,
        span: Span,
    ) -> Result<Option<Vec<Operand>>, super::Unsupported> {
        let error = match result_ty {
            Type::Enum(_, a) => a[1].clone(),
            _ => unreachable!("checked: a `Result`"),
        };
        let int = match I64 {
            Ty::Int(int) => int,
            _ => unreachable!("`I64` is an integer type"),
        };
        let of = Operand::Const(Const::Int(fields.len() as i128, int));
        let mut values = Vec::with_capacity(fields.len());
        for (i, (name, fty)) in fields.iter().enumerate() {
            let args = vec![
                made.ctx.clone(),
                Operand::Const(Const::Str(name.clone())),
                Operand::Const(Const::Int(i as i128, int)),
                of.clone(),
            ];
            let ty = Type::Enum(RESULT.to_string(), vec![fty.clone(), error.clone()]);
            let mir_ty = self.convert_value(&ty, span)?;
            let r = self.call_body(made.f.to_string(), vec![fty.clone()], args, mir_ty);
            let Operand::Place(r) = r else {
                unreachable!("a call's result is a place")
            };
            let (passed, failed, fail) = (self.block(), self.block(), self.block());
            self.terminate(Terminator::SwitchVariant {
                place: r.clone(),
                targets: vec![(0, "Ok".into(), passed), (1, "Err".into(), failed)],
                otherwise: fail,
            });
            self.enter(fail);
            self.terminate(Terminator::Unreachable);
            self.enter(failed);
            let step = Projection::Payload {
                variant: "Err".into(),
                index: 0,
                boxed: self.boxed(&ty, &error),
            };
            let e = Operand::Place(r.project(step));
            let mut failure = self.make_variant(result_ty, "Err", vec![e], span)?;
            if let Type::Option(_) = made.out {
                failure = self.make_variant(made.out, "Some", vec![failure], span)?;
            }
            self.assign_local(made.result, Rvalue::Use(failure));
            self.goto(made.join);
            self.enter(passed);
            let step = Projection::Payload {
                variant: "Ok".into(),
                index: 0,
                boxed: self.boxed(&ty, fty),
            };
            values.push(Operand::Place(r.project(step)));
        }
        Ok(Some(values))
    }

    /// Variant `variant` of `ty` holding `payloads`, in a temporary.
    fn make_variant(
        &mut self,
        ty: &Type,
        variant: &str,
        payloads: Vec<Operand>,
        span: Span,
    ) -> Result<Operand, super::Unsupported> {
        let variants = self.variants(ty, span)?;
        let index =
            (variants.iter().position(|(v, _)| v == variant)).expect("checked: the variant exists");
        let boxed = (variants[index].1.iter())
            .map(|slot| self.boxed(ty, slot))
            .collect();
        let aggregate = Aggregate::Variant {
            name: ty.to_string(),
            variant: variant.to_string(),
            index: index as u32,
            boxed,
        };
        let mir_ty = self.convert_value(ty, span)?;
        Ok(self.temp(mir_ty, Rvalue::Aggregate(aggregate, payloads)))
    }

    /// `derive.variants()`: a `(name, payload count)` row per variant.
    fn variant_rows(&mut self, me: &Type, call: &Expr) -> Value {
        let out = self.value_ty(call)?;
        let row = match self.checked_ty(call) {
            Type::Array(row) => *row,
            _ => unreachable!("checked: `(string, i64)[]`"),
        };
        let row_ty = self.convert_value(&row, call.span)?;
        let int = match I64 {
            Ty::Int(int) => int,
            _ => unreachable!("`I64` is an integer type"),
        };
        let mut rows = Vec::new();
        for (name, payloads) in self.variants(me, call.span)? {
            let parts = vec![
                Operand::Const(Const::Str(name)),
                Operand::Const(Const::Int(payloads.len() as i128, int)),
            ];
            let aggregate = Aggregate::Struct {
                name: row.to_string(),
                fields: vec!["0".into(), "1".into()],
            };
            rows.push(self.temp(row_ty.clone(), Rvalue::Aggregate(aggregate, parts)));
        }
        Ok(Some(
            self.temp(out, Rvalue::Aggregate(Aggregate::Array, rows)),
        ))
    }
}

/// What making each field shares: `f`, `ctx`, the intrinsic's result type,
/// the local it goes to, and the block after it.
struct Made<'m> {
    f: &'m str,
    ctx: &'m Operand,
    out: &'m Type,
    result: Local,
    join: BlockId,
}
