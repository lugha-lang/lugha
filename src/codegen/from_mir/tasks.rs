//! Scopes and tasks from the MIR, through codegen's own machinery: a
//! scope's record lives in its function's frame, as codegen's does; a
//! spawned call is the MIR's closure, started by codegen's `start_task`;
//! a scope's end gives its `Result` through codegen's `scope_ended`. The
//! MIR's operations borrow what they are given, so what they keep (a
//! scope's value, a task's closure) they hold first.

use inkwell::values::{BasicValueEnum, PointerValue};

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
use crate::codegen::rc::RcOp;
use crate::codegen::scope_failures::POLICY_PRINT;
use crate::codegen::task_scopes::SCOPE_RECORD_WORDS;
use crate::codegen::value::llvm_type;
use crate::mir::{Deadline, Local, Op, Operand, Place};

/// The prelude's `Error`, which a scope's tasks fail with unless it is
/// typed.
const ERROR: &str = "$prelude.Error";

impl<'ctx> Emitter<'_, 'ctx> {
    /// The runtime's `op` on `args`, written at source offset `at`, its
    /// value (if any) stored in `dest`.
    pub(super) fn runtime_op(&mut self, op: &Op, args: &[Operand], dest: Local, at: usize) {
        let value = match op {
            op if super::channels::is_chan_op(op) => {
                let ty = self.tys[dest.0 as usize].clone();
                self.chan_op(op, args, &ty, at)
            }
            Op::ActorSpawn { .. } | Op::Message { .. } | Op::ActorStop { .. } => {
                let ty = self.tys[dest.0 as usize].clone();
                self.actor_op(op, args, &ty, at)
            }
            Op::Os(_) | Op::ReadLine | Op::ReadBytes => {
                let ty = self.tys[dest.0 as usize].clone();
                self.system_op(op, args, &ty)
            }
            Op::ScopeEnter {
                name,
                independent,
                limit,
                deadline,
                ..
            } => Some(self.scope_enter(name, *independent, (*limit, *deadline), args)),
            Op::ScopeEnd => {
                let rec = self.record(&args[0]);
                let mut values = vec![rec.into()];
                // Where a deadlock report says the scope waits.
                values.extend(self.l.location(at));
                self.l.call_runtime("lugha_rt_scope_end", &values, false);
                None
            }
            Op::ScopeLeave => {
                let rec = self.record(&args[0]);
                self.l
                    .rt("lugha_rt_scope_leave", &[Type::String], None, &[rec.into()]);
                None
            }
            Op::ScopeExit => Some(self.scope_exit(&args[0], args.get(1), dest)),
            Op::Spawn {
                name, fails, typed, ..
            } => Some(self.spawn(&args[0], &args[1], (name, at), (*fails, *typed), dest)),
            Op::Join => {
                let task_ty = self.operand_type(&args[0]);
                let task = self.operand(&args[0]);
                let joined = self.tys[dest.0 as usize].clone();
                Some(self.l.join(&joined, &task_ty, task, at))
            }
            Op::Cancel | Op::Name => {
                let (task, text) = (self.operand(&args[0]), self.operand(&args[1]));
                let runtime = match op {
                    Op::Cancel => "lugha_rt_task_cancel",
                    _ => "lugha_rt_task_name",
                };
                (self.l).rt(runtime, &[Type::String, Type::String], None, &[task, text]);
                None
            }
            Op::Sleep => {
                let ms = self.operand(&args[0]);
                self.l.rt("lugha_rt_task_sleep", &[Type::I64], None, &[ms]);
                None
            }
            Op::Yield => {
                self.l.rt("lugha_rt_task_yield", &[], None, &[]);
                None
            }
            Op::Remaining => Some(self.remaining(&args[0], dest)),
            _ => unreachable!(
                "the gap check leaves scopes', tasks', channels', actors' and the system's operations"
            ),
        };
        if let Some(value) = value {
            self.store(&Place::local(dest), value);
        }
    }

    /// The record of the scope whose handle `scope` is.
    pub(super) fn record(&mut self, scope: &Operand) -> PointerValue<'ctx> {
        let handle = self.operand(scope).into_struct_value();
        (self.l.builder)
            .build_extract_value(handle, 0, "scope")
            .expect("a scope's handle has its record")
            .into_pointer_value()
    }

    /// A scope starts: its record in the frame, filled by the runtime with
    /// its name and settings (`limit`'s count, then a deadline's
    /// milliseconds, each when it has one, in `args`). Its handle.
    fn scope_enter(
        &mut self,
        name: &str,
        independent: bool,
        (limit, deadline): (bool, Option<Deadline>),
        args: &[Operand],
    ) -> BasicValueEnum<'ctx> {
        let words = (self.l.context.i64_type()).array_type(SCOPE_RECORD_WORDS);
        let rec = self.l.entry_slot(words.into(), "scope.record");
        let i64_type = self.l.context.i64_type();
        let none = i64_type.const_all_ones();
        let mut given = args.iter();
        let mut next = |this: &mut Self| {
            let arg = given.next().expect("lowered with each setting's value");
            this.operand(arg).into_int_value()
        };
        let limit = if limit { next(self) } else { none };
        let (within, until) = match deadline {
            Some(Deadline::Within) => (next(self), none),
            Some(Deadline::Until) => (none, next(self)),
            None => (none, none),
        };
        let ptr = self.l.context.ptr_type(Default::default());
        let i32_type = self.l.context.i32_type();
        let policy = if independent { POLICY_PRINT } else { 0 };
        let values = [
            rec.into(),
            self.l.string_literal(name).into(),
            i32_type.const_int(policy, false).into(),
            ptr.const_null().into(),
            ptr.const_null().into(),
            limit.into(),
            within.into(),
            until.into(),
            i32_type.const_zero().into(),
            ptr.const_null().into(),
        ];
        let s = Type::String;
        let params = [
            s.clone(),
            s.clone(),
            Type::I32,
            s.clone(),
            s.clone(),
            Type::I64,
            Type::I64,
            Type::I64,
            Type::I32,
            s,
        ];
        self.l.rt("lugha_rt_scope_enter", &params, None, &values);
        let handle = self.l.context.struct_type(&[ptr.into()], false);
        (self.l.builder)
            .build_insert_value(handle.get_undef(), rec, 0, "scope")
            .expect(POSITIONED)
            .into_struct_value()
            .into()
    }

    /// The scope ends: `Ok` with the body's `value`, held anew, or `Err`
    /// with its failure; after a catch, with no value, its failure.
    fn scope_exit(
        &mut self,
        scope: &Operand,
        value: Option<&Operand>,
        dest: Local,
    ) -> BasicValueEnum<'ctx> {
        let rec = self.record(scope);
        let result = self.tys[dest.0 as usize].clone();
        let Type::Enum(_, args) = &result else {
            unreachable!("a scope gives a `Result`")
        };
        let (body_type, failure) = (args[0].clone(), args[1].clone());
        let slot = self.l.entry_alloca(&result, "scope.value");
        let empty = llvm_type(self.l.context, &result).const_zero();
        self.l.builder.build_store(slot, empty).expect(POSITIONED);
        if let Some(value) = value {
            let values = match body_type {
                Type::Unit => Vec::new(),
                _ => {
                    let value = self.operand(value);
                    self.l.rc_value(value, &body_type, RcOp::Retain);
                    vec![value]
                }
            };
            let ok = self.l.construct_values(&result, "Ok", values);
            self.l.builder.build_store(slot, ok).expect(POSITIONED);
        }
        self.l.scope_ended(rec, slot, (&result, &failure));
        (self.l.builder)
            .build_load(llvm_type(self.l.context, &result), slot, "scope")
            .expect(POSITIONED)
    }

    /// `s.spawn(call)`: a task in `scope` running `closure`, which it
    /// holds; `fails` when the call returns a `Result` whose `Err` fails
    /// the task, `typed` when the scope keeps that error as it is.
    fn spawn(
        &mut self,
        scope: &Operand,
        closure: &Operand,
        (name, at): (&str, usize),
        (fails, typed): (bool, bool),
        dest: Local,
    ) -> BasicValueEnum<'ctx> {
        let rec = self.record(scope);
        let Type::Task(result) = self.tys[dest.0 as usize].clone() else {
            unreachable!("`spawn` gives a `Task`")
        };
        // What the scope's failure holds: the task's own error in a typed
        // scope, else an `Error`.
        let error = Type::Interface(ERROR.to_string(), Vec::new());
        let scope_error = match &*result {
            Type::Enum(_, args) if fails && typed && args.len() == 2 => args[1].clone(),
            _ => error,
        };
        let fun_type = Type::Fun(Vec::new(), result.clone());
        let pair = self.operand(closure);
        self.l.rc_value(pair, &fun_type, RcOp::Retain);
        (self.l)
            .start_task(
                rec.into(),
                &scope_error,
                pair.into_struct_value(),
                &result,
                (name, at),
            )
            .expect("starting a task builds nothing that can fail")
    }

    /// `s.remaining()`: the milliseconds left before the scope's
    /// deadline, `None` without one.
    fn remaining(&mut self, scope: &Operand, dest: Local) -> BasicValueEnum<'ctx> {
        let rec = self.record(scope);
        let left = self
            .l
            .rt(
                "lugha_rt_scope_remaining",
                &[Type::String],
                Some(Type::I64),
                &[rec.into()],
            )
            .expect("returns the milliseconds")
            .into_int_value();
        let option = self.tys[dest.0 as usize].clone();
        let some = self.l.construct_values(&option, "Some", vec![left.into()]);
        let none = self.l.construct_values(&option, "None", Vec::new());
        let i64_type = self.l.context.i64_type();
        let negative = (self.l.builder)
            .build_int_compare(
                inkwell::IntPredicate::SLT,
                left,
                i64_type.const_zero(),
                "none",
            )
            .expect(POSITIONED);
        (self.l.builder)
            .build_select(negative, none, some, "remaining")
            .expect(POSITIONED)
    }

    /// The end of a scope's unwinding: the runtime takes the unwind over
    /// (a panic fails the scope; its tasks are cancelled and waited for),
    /// and control goes on past the body instead of resuming.
    pub(super) fn catch(&mut self, scope: Local) {
        let rec = self.record(&Operand::local(scope));
        (self.l).rt(
            "lugha_rt_scope_caught",
            &[Type::String],
            None,
            &[rec.into()],
        );
    }
}
