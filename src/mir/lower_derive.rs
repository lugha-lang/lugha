//! Lowering the pair intrinsics of derive blocks, unrolled for the
//! instance's `Self` as codegen does: `derive.all(a, b, f)` calls
//! `f(name, x, y)` on each pair of corresponding fields or payloads until
//! one is false, and `derive.order(a, b, f)` until one isn't 0, an enum's
//! variants compared by position first.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::lower_operators::I64;
use super::{BinOp, BlockId, Const, Local, Operand, Place, Projection, Rvalue, Terminator, Ty};
use crate::ast::Expr;
use crate::check::{SELF, Type};

/// What a pair intrinsic gives: `all` a `bool`, `order` -1, 0 or 1.
#[derive(Clone, Copy, PartialEq)]
enum Pairs {
    All,
    Order,
}

impl Pairs {
    fn ty(self) -> Ty {
        match self {
            Pairs::All => Ty::Bool,
            Pairs::Order => I64,
        }
    }

    /// The value meaning "every pair agreed".
    fn agreed(self) -> Const {
        match self {
            Pairs::All => Const::Bool(true),
            Pairs::Order => Const::Int(0, int()),
        }
    }
}

fn int() -> super::IntTy {
    match I64 {
        Ty::Int(int) => int,
        _ => unreachable!("`I64` is an integer type"),
    }
}

impl Lowerer<'_> {
    /// `derive.<op>(args)` in a derive block's item.
    pub fn derive_call(&mut self, call: &Expr, op: &str, args: &[Expr]) -> Value {
        let pairs = match op {
            "all" => Pairs::All,
            "order" => Pairs::Order,
            "build" | "build_variant" | "variants" => {
                return self.derive_build(call, op, args);
            }
            "fields" | "fold" | "variant" | "index" | "name" | "options" => {
                return self.derive_read(call, op, args);
            }
            "address" => return self.derive_address(call, &args[0]),
            _ => return Err(unsupported(&format!("`derive.{op}`"), call.span)),
        };
        let me = self.concrete(&Type::Param(SELF.to_string()));
        let me_ty = self.convert_value(&me, call.span)?;
        let mut sides = Vec::new();
        for arg in &args[..2] {
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            sides.push(match value {
                Operand::Place(place) => place,
                other => match self.temp(me_ty.clone(), Rvalue::Use(other)) {
                    Operand::Place(place) => place,
                    _ => unreachable!("a temporary is a place"),
                },
            });
        }
        let f = self.checked.callees[&call.id].clone();
        let result = self.local(pairs.ty(), None);
        let (done, join) = (self.block(), self.block());
        let (a, b) = (&sides[0], &sides[1]);
        match &me {
            Type::Struct(..) => {
                let fields = self.fields(&me, call.span)?;
                let parts = (fields.iter().enumerate())
                    .map(|(i, (name, ty))| {
                        let step = Projection::Field {
                            index: i as u32,
                            name: name.clone(),
                        };
                        (name.clone(), ty.clone(), step)
                    })
                    .collect();
                self.pairs(pairs, &f, (a, b), parts, (result, done, join));
            }
            Type::Enum(..) | Type::Option(_) => {
                self.variant_pairs(pairs, &f, &me, (a, b), (result, done, join))?
            }
            other => {
                return Err(unsupported(
                    &format!("`derive.{op}` on `{other}`"),
                    call.span,
                ));
            }
        }
        // Every pair agreed.
        self.enter(done);
        self.assign_local(result, Rvalue::Use(Operand::Const(pairs.agreed())));
        self.goto(join);
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }

    /// Both sides switched to the same variant, its payloads paired; a
    /// different variant decides at once.
    fn variant_pairs(
        &mut self,
        pairs: Pairs,
        f: &str,
        me: &Type,
        (a, b): (&Place, &Place),
        (result, done, join): (Local, BlockId, BlockId),
    ) -> Result<(), super::Unsupported> {
        let variants = self.variants(me, crate::span::Span { start: 0, end: 0 })?;
        let firsts: Vec<BlockId> = variants.iter().map(|_| self.block()).collect();
        let unreachable = self.block();
        self.terminate(Terminator::SwitchVariant {
            place: a.clone(),
            targets: (variants.iter().enumerate())
                .map(|(i, (name, _))| (i as u32, name.clone(), firsts[i]))
                .collect(),
            otherwise: unreachable,
        });
        self.enter(unreachable);
        self.terminate(Terminator::Unreachable);
        for (i, (variant, payloads)) in variants.iter().enumerate() {
            self.enter(firsts[i]);
            let (same, before, after) = (self.block(), self.block(), self.block());
            // `all`: another variant is unequal; `order`: by position.
            let targets = (variants.iter().enumerate())
                .map(|(k, (name, _))| {
                    let to = match k.cmp(&i) {
                        std::cmp::Ordering::Equal => same,
                        std::cmp::Ordering::Less => before,
                        std::cmp::Ordering::Greater => after,
                    };
                    (k as u32, name.clone(), to)
                })
                .collect();
            self.terminate(Terminator::SwitchVariant {
                place: b.clone(),
                targets,
                otherwise: unreachable,
            });
            // `b`'s variant comes before `a`'s: `a` is greater.
            for (block, sign) in [(before, 1), (after, -1)] {
                self.enter(block);
                let decided = match pairs {
                    Pairs::All => Const::Bool(false),
                    Pairs::Order => Const::Int(sign, int()),
                };
                self.assign_local(result, Rvalue::Use(Operand::Const(decided)));
                self.goto(join);
            }
            self.enter(same);
            let parts = (payloads.iter().enumerate())
                .map(|(j, ty)| {
                    let step = Projection::Payload {
                        variant: variant.clone(),
                        index: j as u32,
                        boxed: self.boxed(me, ty),
                    };
                    (j.to_string(), ty.clone(), step)
                })
                .collect();
            self.pairs(pairs, f, (a, b), parts, (result, done, join));
        }
        Ok(())
    }

    /// `f(name, a.part, b.part)` for each part in order, deciding at the
    /// first that disagrees; on to `done` when none does.
    fn pairs(
        &mut self,
        pairs: Pairs,
        f: &str,
        (a, b): (&Place, &Place),
        parts: Vec<(String, Type, Projection)>,
        (result, done, join): (Local, BlockId, BlockId),
    ) {
        for (name, ty, step) in parts {
            let args = vec![
                Operand::Const(Const::Str(name)),
                Operand::Place(a.project(step.clone())),
                Operand::Place(b.project(step)),
            ];
            let answer = self.call_body(f.to_string(), vec![ty], args, pairs.ty());
            let agreed = match pairs {
                Pairs::All => answer.clone(),
                Pairs::Order => {
                    let zero = Operand::Const(Const::Int(0, int()));
                    self.temp(
                        Ty::Bool,
                        Rvalue::Binary(BinOp::Eq, I64, answer.clone(), zero, 0),
                    )
                }
            };
            let (next, decided) = (self.block(), self.block());
            self.terminate(Terminator::Branch {
                cond: agreed,
                then: next,
                else_: decided,
            });
            self.enter(decided);
            self.assign_local(result, Rvalue::Use(answer));
            self.goto(join);
            self.enter(next);
        }
        self.goto(done);
    }
}

#[cfg(test)]
#[path = "derive_tests.rs"]
mod tests;
