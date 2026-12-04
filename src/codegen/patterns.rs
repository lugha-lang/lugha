//! `match` with nested patterns or guards: lowered arm by arm.
//! Each arm tests its whole pattern outside in, binds, runs its guard, and
//! on any failure falls through to the next arm. Flat, unguarded matches
//! keep the single `switch` in `codegen::matching`.

use inkwell::basic_block::BasicBlock;
use inkwell::values::{BasicValueEnum, IntValue, PointerValue};

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use super::scope::Local;
use super::value::Value;
use crate::ast::{Arm, BinOp, Expr, Ident, Pattern, PatternKind};
use crate::check::Type;

/// Where a value being matched is: loaded already, or at an address in
/// storage form (payloads; `bool` as `i8`).
#[derive(Clone, Copy)]
pub(super) enum Subject<'ctx> {
    Value(BasicValueEnum<'ctx>),
    At(PointerValue<'ctx>),
}

impl<'ctx> Lowerer<'ctx> {
    /// True if no arm has a guard and every payload slot is `_` or a binding:
    /// one `switch` on the scrutinee then decides.
    pub(super) fn is_flat(arms: &[Arm]) -> bool {
        arms.iter().all(|arm| {
            let PatternKind::Variant(_, Some(slots)) = &arm.pattern.kind else {
                // A type pattern tests a table, not a tag; or-patterns
                // and `mut` bindings go arm by arm too.
                let typed = matches!(
                    arm.pattern.kind,
                    PatternKind::Type(..)
                        | PatternKind::Binding(_)
                        | PatternKind::Or(_)
                        | PatternKind::Mut(_)
                        | PatternKind::Tuple(_)
                        | PatternKind::Struct(_)
                        | PatternKind::Range { .. }
                        | PatternKind::Const(_)
                );
                return arm.guard.is_none() && !typed;
            };
            arm.guard.is_none()
                && slots.iter().all(|slot| {
                    matches!(slot.kind, PatternKind::Wildcard | PatternKind::Binding(_))
                })
        })
    }

    /// `match` arm by arm: test, bind, guard; any failure tries the next arm.
    pub(super) fn match_chain(
        &mut self,
        expr: &Expr,
        scrutinee: &Expr,
        arms: &[Arm],
    ) -> Result<Value<'ctx>, CodegenError> {
        let sty = self.ty(scrutinee);
        let value = self.get(scrutinee, &sty)?;
        let subject = match &sty {
            Type::Enum(_, _) | Type::Option(_) => {
                let slot = self.entry_alloca(&sty, "scrutinee");
                self.builder.build_store(slot, value).expect(POSITIONED);
                Subject::At(slot)
            }
            _ => Subject::Value(value),
        };
        let rty = self.ty(expr);
        let result = (!matches!(rty, Type::Unit | Type::Never))
            .then(|| self.entry_alloca(&rty, "match.value"));
        // The result slot owns the arm's value, so
        // each arm's own temporaries and bindings end with it.
        let counted = self.counted(&rty);
        if let (Some(result), true) = (result, counted) {
            self.rc_result_slot(result, &rty);
        }
        let end = self.append("match.end");
        let mut diverges = true;
        for arm in arms {
            let next = self.append("arm.next");
            self.rc_statement_start();
            self.scopes.push();
            self.borrowing = self.borrowing_arms.contains(&arm.body.span);
            self.test(&arm.pattern, subject, &sty, next, true);
            self.borrowing = false;
            if let Some(guard) = &arm.guard {
                let pass = self.get(guard, &Type::Bool)?.into_int_value();
                self.or_next(pass, next, "arm.body");
            }
            self.rc_forget_last();
            let value = self.expr(&arm.body)?;
            self.scopes.pop();
            if let (Some(result), Value::Val(v)) = (result, value) {
                if counted {
                    self.rc_branch_value(&arm.body, v, (result, &rty));
                } else {
                    self.builder.build_store(result, v).expect(POSITIONED);
                }
            }
            self.rc_statement_end_also(Some(next));
            diverges &= matches!(value, Value::Never);
            self.finish_branch(value, end);
            self.builder.position_at_end(next);
        }
        // Exhaustive (checked): no value gets past the last arm.
        self.builder.build_unreachable().expect(POSITIONED);
        self.builder.position_at_end(end);
        if let (Some(result), true) = (result, counted) {
            self.rc_result_ready(expr.id, result);
        }
        Ok(match result {
            _ if diverges && !arms.is_empty() => Value::Never,
            Some(result) => Value::Val(
                self.builder
                    .build_load(super::value::llvm_type(self.context, &rty), result, "match")
                    .expect(POSITIONED),
            ),
            None if rty == Type::Never => Value::Never,
            None => Value::Void,
        })
    }

    /// Continues in a new block if `pass`, else jumps to `next`.
    pub(super) fn or_next(&self, pass: IntValue<'ctx>, next: BasicBlock<'ctx>, name: &str) {
        let ok = self.append(name);
        self.builder
            .build_conditional_branch(pass, ok, next)
            .expect(POSITIONED);
        self.builder.position_at_end(ok);
    }

    pub(super) fn load_subject(&self, subject: Subject<'ctx>, ty: &Type) -> BasicValueEnum<'ctx> {
        match subject {
            Subject::Value(value) => value,
            Subject::At(address) => self.load_element(address, ty),
        }
    }

    /// Tests `pattern` against `subject`, binding as it goes; on a mismatch
    /// jumps to `next`.
    pub(super) fn test(
        &mut self,
        pattern: &Pattern,
        subject: Subject<'ctx>,
        ty: &Type,
        next: BasicBlock<'ctx>,
        top: bool,
    ) {
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Or(alternatives) => self.test_or(alternatives, subject, ty, next, top),
            PatternKind::Mut(inner) => self.test_mut(inner, subject, ty, next, top),
            PatternKind::Tuple(given) => self.test_tuple(given, subject, ty, next),
            PatternKind::Struct(sp) => self.test_struct(&sp.fields, subject, ty, next),
            PatternKind::Binding(name) => {
                let value = self.load_subject(subject, ty);
                self.bind(name, value, ty);
            }
            PatternKind::Variant(name, slots) => {
                let slot = match subject {
                    // Inside a payload or field, `Option` of a handle is held
                    // as C's nullable pointer: test it as a value.
                    Subject::At(address) if !top && super::externs::is_option_handle(ty) => {
                        let value = self.load_element(address, ty);
                        let slot = self.entry_alloca(ty, "subject");
                        self.builder.build_store(slot, value).expect(POSITIONED);
                        slot
                    }
                    Subject::At(slot) => slot,
                    Subject::Value(value) => {
                        let slot = self.entry_alloca(ty, "subject");
                        self.builder.build_store(slot, value).expect(POSITIONED);
                        slot
                    }
                };
                let (tag, payloads) = self.variant(ty, &name.name);
                let wanted = self.context.i32_type().const_int(u64::from(tag), false);
                let actual = self.tag(ty, slot);
                let same = self
                    .builder
                    .build_int_compare(inkwell::IntPredicate::EQ, actual, wanted, "is")
                    .expect(POSITIONED);
                self.or_next(same, next, "variant.ok");
                for (i, (sub, payload)) in slots.iter().flatten().zip(&payloads).enumerate() {
                    let index = u32::try_from(i).expect("payload count fits in u32");
                    let mut address = self.payload_address(ty, slot, &payloads, index);
                    if self.indirect(ty, payload) {
                        let ptr = self.context.ptr_type(Default::default());
                        address = self
                            .builder
                            .build_load(ptr, address, "boxed")
                            .expect(POSITIONED)
                            .into_pointer_value();
                    }
                    self.test(sub, Subject::At(address), payload, next, false);
                }
            }
            PatternKind::Type(name, written) => {
                let pair = self.load_subject(subject, ty).into_struct_value();
                let (value, ty) = self.type_test(pair, written, next);
                if let Some(name) = name {
                    self.bind(name, value, &ty);
                }
            }
            PatternKind::Str(text) => {
                let value = self.load_subject(subject, ty);
                let literal = self.string_literal(text).into();
                let same = self
                    .string_binary(BinOp::Eq, value, literal)
                    .into_int_value();
                self.or_next(same, next, "literal.ok");
            }
            PatternKind::Range { lo, hi, inclusive } => {
                let value = self.load_subject(subject, ty).into_int_value();
                self.test_range(value, ty, (lo, hi, *inclusive), next);
            }
            PatternKind::Const(name) => {
                let value = self.load_subject(subject, ty);
                let constant = self.const_value(name);
                let same = self.equal(value, constant, ty);
                self.or_next(same, next, "constant.ok");
            }
            kind => {
                let value = self.load_subject(subject, ty).into_int_value();
                let wanted = self
                    .case_value(ty, kind)
                    .expect("integer, character and bool patterns");
                let same = self
                    .builder
                    .build_int_compare(inkwell::IntPredicate::EQ, value, wanted, "is")
                    .expect(POSITIONED);
                self.or_next(same, next, "literal.ok");
            }
        }
    }

    /// `lo <= value` and `value <= hi` (`< hi` when not `inclusive`),
    /// compared as the type's integers are: signed or not. Characters are
    /// below 2^21, so a signed comparison orders them too.
    fn test_range(
        &mut self,
        value: IntValue<'ctx>,
        ty: &Type,
        (lo, hi, inclusive): (&Pattern, &Pattern, bool),
        next: BasicBlock<'ctx>,
    ) {
        use inkwell::IntPredicate::{SGE, SLE, SLT, UGE, ULE, ULT};
        let signed = !ty.is_unsigned();
        let (above, below) = match (signed, inclusive) {
            (true, true) => (SGE, SLE),
            (true, false) => (SGE, SLT),
            (false, true) => (UGE, ULE),
            (false, false) => (UGE, ULT),
        };
        for (end, predicate, name) in [(lo, above, "range.lo"), (hi, below, "range.hi")] {
            let bound = self
                .case_value(ty, &end.kind)
                .expect("a range's ends are literals");
            let within = self
                .builder
                .build_int_compare(predicate, value, bound, name)
                .expect(POSITIONED);
            self.or_next(within, next, name);
        }
    }

    /// A borrowed local for a payload binding.
    fn bind(&mut self, name: &Ident, value: BasicValueEnum<'ctx>, ty: &Type) {
        self.bind_as(name, value, ty, true);
    }

    /// A local for a binding: borrowed, or the arm's own (`mut`). Every
    /// alternative of an or-pattern stores into the one local its name got.
    pub(super) fn bind_as(
        &mut self,
        name: &Ident,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
        borrowed: bool,
    ) {
        // A binding is a holder of its own, unless its arm borrows from a
        // matched value that outlives it.
        if self.counted(ty) && !(borrowed && self.borrowing) {
            let ptr = match self.scopes.in_innermost(&name.name) {
                Some(local) => {
                    self.rc_rebind(local.ptr, value, ty);
                    return;
                }
                None => self.rc_binding(value, ty, &name.name),
            };
            let local = Local {
                ptr,
                ty: ty.clone(),
                borrowed,
            };
            self.scopes.declare(&name.name, local);
            return;
        }
        if let Some(local) = self.scopes.in_innermost(&name.name) {
            self.builder
                .build_store(local.ptr, value)
                .expect(POSITIONED);
            return;
        }
        let local = self.entry_alloca(ty, &name.name);
        self.builder.build_store(local, value).expect(POSITIONED);
        self.scopes.declare(
            &name.name,
            Local {
                ptr: local,
                ty: ty.clone(),
                borrowed,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    /// The definition of `lugha_fn_<name>`, up to its closing brace.
    fn body<'a>(ir: &'a str, name: &str) -> &'a str {
        let start = &ir[ir
            .find(&format!("define i64 @lugha_fn_{name}("))
            .expect("defined")..];
        &start[..start.find("\n}").expect("function ends")]
    }

    const SHAPE: &str = "enum Shape { Circle(f64), Rect(f64, f64), Empty }\n";

    #[test]
    fn nested_patterns_test_outside_in_and_guards_fall_through() {
        let ir = ir(&format!(
            "{SHAPE}fun f(s: Option<Shape>): i64 = match s {{ .Some(.Circle(r)) if r > 1.0 => 1, .Some(_) => 2, .None => 3 }};\nfun main() {{}}"
        ));
        let f = body(&ir, "f");
        assert!(!f.contains("switch"), "{ir}");
        // `Some`, then `Circle`, in the first arm; `Some` again; `None`.
        assert!(f.matches("icmp eq i32").count() >= 4, "{ir}");
        let guard = f.find("fcmp ogt").expect("guard");
        assert!(
            f[guard..].contains("label %arm.next"),
            "a false guard tries the next arm: {ir}"
        );
        assert!(f.contains("unreachable"), "{ir}");
    }

    #[test]
    fn indirect_payloads_are_loaded_before_the_inner_test() {
        let ir = ir(
            "enum L { N, C(i64, L) }\nfun f(l: L): i64 = match l { .C(_, .C(x, _)) => x, _ => 0 };\nfun main() {}",
        );
        let f = body(&ir, "f");
        let boxed = f.find("load ptr").expect("indirect slot loaded");
        let tags: Vec<usize> = f.match_indices("icmp eq i32").map(|(i, _)| i).collect();
        assert!(
            tags.len() >= 2 && tags[0] < boxed && boxed < tags[1],
            "{ir}"
        );
    }

    #[test]
    fn flat_matches_keep_their_switch() {
        let ir = ir(&format!(
            "{SHAPE}fun f(s: Shape): i64 = match s {{ .Circle(_) => 1, .Rect(w, _) => w.saturate<i64>(), .Empty => 3 }};\nfun main() {{}}"
        ));
        assert!(body(&ir, "f").contains("switch i32"), "{ir}");
    }
}
