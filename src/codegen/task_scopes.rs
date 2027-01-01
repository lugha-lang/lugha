//! Scopes in codegen. `scope s { … }` asks the runtime for a record
//! (`lugha_rt_scope_enter`) that the body's tasks start in, lowers the body
//! as a block, and ends with `lugha_rt_scope_exit`, whose status picks the
//! `Result`.
//!
//! Every way out of the body waits for its tasks before the body's
//! `defer`s run: its end (`lugha_rt_scope_end`), an early exit
//! (`lugha_rt_scope_leave`, cancelling them first). An unwind is caught at
//! the scope: within the body, a landing pad's cleanup runs the body's
//! `defer`s and releases only, after telling the runtime it caught the
//! unwind (`lugha_rt_scope_caught`), and jumps past the body instead of
//! resuming.

use inkwell::IntPredicate;
use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, PointerValue, ValueKind};

use super::lower::{Lowerer, POSITIONED};
use super::rc::RcOp;
use crate::check::Type;

/// How a scope ended, as `lugha_rt_scope_exit` and `lugha_rt_task_join_status` say.
pub(super) const ENDED_OK: u64 = 0;
pub(super) const ENDED_FAILED: u64 = 2;
pub(super) const ENDED_PANICKED: u64 = 3;

/// The 8-byte words a scope's record takes in its frame (the runtime's
/// `LughaScope` checks that it fits).
pub(super) const SCOPE_RECORD_WORDS: u32 = 26;

impl<'ctx> Lowerer<'ctx> {
    /// The scope `rec` ends: `lugha_rt_scope_exit`, and when its status says
    /// it failed, the `Ok` the body left in `slot` (or nothing, zeroed) let
    /// go of and `Err` with its failure stored there instead. `result` is
    /// the scope's `Result` type, `failure` its `Failure<E>`.
    pub(super) fn scope_ended(
        &mut self,
        rec: PointerValue<'ctx>,
        slot: PointerValue<'ctx>,
        (result, failure): (&Type, &Type),
    ) {
        let ptr = Type::String;
        let parts = [
            self.entry_alloca(&ptr, "failed.table"),
            self.entry_alloca(&ptr, "failed.box"),
            self.entry_alloca(&ptr, "failed.panic"),
            self.entry_alloca(&ptr, "failed.task"),
        ];
        let mut args: Vec<BasicValueEnum> = vec![rec.into()];
        args.extend(parts.iter().map(|p| BasicValueEnum::from(*p)));
        let status = self
            .rt(
                "lugha_rt_scope_exit",
                &[
                    ptr.clone(),
                    ptr.clone(),
                    ptr.clone(),
                    ptr.clone(),
                    ptr.clone(),
                ],
                Some(Type::I32),
                &args,
            )
            .expect("returns the status")
            .into_int_value();
        let i32_type = self.context.i32_type();
        let (failed, done) = (self.append("scope.failed"), self.append("scope.done"));
        let ok = self
            .builder
            .build_int_compare(
                IntPredicate::EQ,
                status,
                i32_type.const_int(ENDED_OK, false),
                "ok",
            )
            .expect(POSITIONED);
        self.builder
            .build_conditional_branch(ok, done, failed)
            .expect(POSITIONED);
        self.builder.position_at_end(failed);
        // The body may have finished before a task failed.
        self.rc_value_at(slot, result, RcOp::Release);
        let err = self.scope_failure(failure, status, parts);
        let err = self.construct_values(result, "Err", vec![err]);
        self.builder.build_store(slot, err).expect(POSITIONED);
        self.branch(done);
        self.builder.position_at_end(done);
    }

    /// A slot of LLVM type `ty` at the top of the function's entry block.
    pub(super) fn entry_slot(
        &self,
        ty: inkwell::types::BasicTypeEnum<'ctx>,
        name: &str,
    ) -> PointerValue<'ctx> {
        let entry = self
            .function
            .and_then(|f| f.get_first_basic_block())
            .expect("a scope is inside a function");
        let builder = self.context.create_builder();
        match entry.get_first_instruction() {
            Some(first) => builder.position_before(&first),
            None => builder.position_at_end(entry),
        }
        builder.build_alloca(ty, name).expect(POSITIONED)
    }

    /// An entry's argument `value`, of type `ty`, as passed: a struct (the
    /// root scope's handle) through a slot of the entry's own.
    pub(super) fn entry_passed(
        &mut self,
        ty: &Type,
        value: BasicValueEnum<'ctx>,
    ) -> BasicMetadataValueEnum<'ctx> {
        if !super::value::is_aggregate(ty) {
            return value.into();
        }
        let slot = self
            .builder
            .build_alloca(value.get_type(), "entry.argument")
            .expect(POSITIONED);
        self.builder.build_store(slot, value).expect(POSITIONED);
        slot.into()
    }

    /// `main` unwound: the root scope's tasks stop first if it was
    /// cancelled, then its arguments are let go of.
    pub(super) fn main_unwound(&mut self, params: &[Type], args: &[BasicMetadataValueEnum<'ctx>]) {
        self.rt("lugha_rt_scope_root_unwound", &[], None, &[]);
        self.rc_after_entry(params, args);
    }

    /// Once `main` (or a test) returns: the root scope's tasks finish, then
    /// its arguments are let go of. True (an `i1`) if a root task failed.
    pub(super) fn finish_entry(
        &mut self,
        params: &[Type],
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> inkwell::values::IntValue<'ctx> {
        let failed = self
            .rt("lugha_rt_scope_root_finish", &[], Some(Type::I32), &[])
            .expect("returns whether a task failed")
            .into_int_value();
        self.rc_after_entry(params, args);
        self.builder
            .build_int_compare(
                IntPredicate::NE,
                failed,
                failed.get_type().const_zero(),
                "failed",
            )
            .expect(POSITIONED)
    }

    /// The program's exit code: 101 when a root task failed, else `code`.
    pub(super) fn exit_code(
        &mut self,
        code: inkwell::values::IntValue<'ctx>,
        failed: inkwell::values::IntValue<'ctx>,
    ) -> inkwell::values::IntValue<'ctx> {
        let panicked = code.get_type().const_int(101, false);
        self.builder
            .build_select(failed, panicked, code, "exit")
            .expect(POSITIONED)
            .into_int_value()
    }

    /// Calls runtime function `name`; its value, if it returns one.
    pub(super) fn rt(
        &mut self,
        name: &str,
        params: &[Type],
        returns: Option<Type>,
        args: &[BasicValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let function = self.runtime(name, params, returns);
        let args: Vec<BasicMetadataValueEnum> = args.iter().map(|a| (*a).into()).collect();
        let call = self
            .builder
            .build_call(function, &args, "")
            .expect(POSITIONED);
        match call.try_as_basic_value() {
            ValueKind::Basic(value) => Some(value),
            ValueKind::Instruction(_) => None,
        }
    }
}
