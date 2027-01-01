//! Green threads in codegen. `spawn call` lowers the
//! closure the parser wrapped the call in, and starts it through
//! `lugha_rt_task_spawn` with an entry `lugha_task_<enclosing>.<n>` that
//! calls it and stores the result. The call's arguments are evaluated
//! first, by the spawning thread: each becomes a hidden
//! capture, and the closure body reads it instead of evaluating the
//! argument again. `join` copies the stored result out. In a program with
//! `spawn`, every function entry and loop iteration counts down the running
//! task's budget, the top word of its stack, and calls
//! `lugha_rt_task_preempt` at zero.

use inkwell::IntPredicate;
use inkwell::module::Linkage;
use inkwell::values::{BasicValueEnum, FunctionValue, ValueKind};

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use super::value::Value;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// Starts a task in the scope `scope` (its record) running the closure
    /// `pair`, which returns `result`; `named` is its name for failures,
    /// and `at` the source offset of its `spawn`.
    pub(super) fn start_task(
        &mut self,
        scope: BasicValueEnum<'ctx>,
        scope_error: &Type,
        pair: inkwell::values::StructValue<'ctx>,
        result: &Type,
        named: (&str, usize),
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        let task = self.start_task_held(scope, scope_error, pair, result, named)?;
        self.task_go(task);
        Ok(task)
    }

    /// Queues a task `start_task_held` made: until now no worker could run
    /// it, so it ran with its name and result's visit already set.
    pub(super) fn task_go(&mut self, task: BasicValueEnum<'ctx>) {
        self.rt("lugha_rt_task_go", &[Type::String], None, &[task]);
    }

    /// `start_task` without queuing the task: the caller finishes setting it
    /// up (an actor's record), then calls `task_go`.
    pub(super) fn start_task_held(
        &mut self,
        scope: BasicValueEnum<'ctx>,
        scope_error: &Type,
        pair: inkwell::values::StructValue<'ctx>,
        result: &Type,
        (named, at): (&str, usize),
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        // The closure, and what its arguments
        // reach, cross to the new task: marked shared, its holder the task's.
        let fun = Type::Fun(Vec::new(), Box::new(result.clone()));
        self.rc_mark(pair.into(), &fun);

        let entry = self.task_entry(result, scope_error);
        let code = self
            .builder
            .build_extract_value(pair, 0, "code")
            .expect("a pair has 2 fields");
        let env = self
            .builder
            .build_extract_value(pair, 1, "env")
            .expect("a pair has 2 fields");
        let size = match result {
            Type::Unit | Type::Never => 1,
            ty => self.element_size(ty).max(1),
        };
        let ptr = self.context.ptr_type(Default::default());
        let spawn = self.runtime(
            "lugha_rt_task_spawn_in",
            &[
                Type::String,
                Type::String,
                Type::String,
                Type::String,
                Type::I64,
                Type::String,
                Type::I64,
                Type::I64,
            ],
            Some(Type::String),
        );
        let [file, line, col] = self.location(at);
        let args = [
            scope.into(),
            entry.as_global_value().as_pointer_value().into(),
            code.into(),
            env.into(),
            self.context.i64_type().const_int(size, false).into(),
            file.into(),
            line.into(),
            col.into(),
        ];
        let site = self
            .builder
            .build_call(spawn, &args, "task")
            .expect(POSITIONED);
        let ValueKind::Basic(task) = site.try_as_basic_value() else {
            unreachable!("lugha_rt_task_spawn_in returns the task")
        };
        debug_assert!(task.get_type() == ptr.into());
        let visit = match result {
            Type::Unit | Type::Never => None,
            ty => self.rc_box_drop(ty),
        };
        let visit = match visit {
            Some(f) => f.as_global_value().as_pointer_value(),
            None => ptr.const_null(),
        };
        let setup = self.runtime(
            "lugha_rt_rc_task_setup",
            &[Type::String, Type::String],
            None,
        );
        self.builder
            .build_call(setup, &[task.into(), visit.into()], "")
            .expect(POSITIONED);

        let named = self.string_literal(named);
        self.rt(
            "lugha_rt_task_name",
            &[Type::String, Type::String],
            None,
            &[task, named.into()],
        );
        Ok(task)
    }

    /// `lugha_task_<enclosing>.<n>(code, env, result)`: calls the closure
    /// `{ code, env }` and stores what it returns at `result`.
    fn task_entry(&mut self, result: &Type, scope_error: &Type) -> FunctionValue<'ctx> {
        let enclosing = self.function.expect("`spawn` is inside a function");
        let name = enclosing.get_name().to_string_lossy().into_owned();
        let base = name
            .strip_prefix("lugha_fn_")
            .or_else(|| name.strip_prefix("lugha_closure_"))
            .unwrap_or(&name)
            .to_string();
        let count = self
            .closure_counts
            .entry(format!("task {base}"))
            .or_insert(0);
        let symbol = format!("lugha_task_{base}.{count}");
        *count += 1;
        let ptr = self.context.ptr_type(Default::default());
        let fn_type = self
            .context
            .void_type()
            .fn_type(&[ptr.into(), ptr.into(), ptr.into()], false);
        let entry = self
            .module
            .add_function(&symbol, fn_type, Some(Linkage::Internal));
        let saved_block = self.builder.get_insert_block();
        self.builder
            .position_at_end(self.context.append_basic_block(entry, "entry"));
        let param = |i: u32| {
            entry
                .get_nth_param(i)
                .expect("declared with three parameters")
        };
        let pair_type = self.context.struct_type(&[ptr.into(), ptr.into()], false);
        let pair = pair_type.get_undef();
        let pair = self
            .builder
            .build_insert_value(pair, param(0), 0, "code")
            .expect(POSITIONED);
        let pair = self
            .builder
            .build_insert_value(pair, param(1), 1, "env")
            .expect(POSITIONED)
            .into_struct_value();
        let ret = match result {
            Type::Never => Type::Unit,
            ty => ty.clone(),
        };
        let called = self.call_pair(pair, (&[], &ret), Vec::new());
        let call = self
            .builder
            .get_insert_block()
            .and_then(|b| b.get_last_instruction())
            .expect("the call was just built");
        if let Value::Val(value) = called {
            // The result crosses to its joiners: marked here, on its own
            // task, before any of them can see it.
            self.rc_mark(value, &ret);
            self.store_element(param(2).into_pointer_value(), &ret, value);
            self.report_failure(entry, &ret, value, scope_error);
        }
        self.builder.build_return(None).expect(POSITIONED);
        // A panic or cancellation stops here: the task's own failure.
        self.catch_task(entry, call, scope_error);
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        entry
    }

    /// One step of the countdown, at a function's entry or a loop's head,
    /// in a program that spawns.
    pub(super) fn preempt_point(&mut self) {
        // A WebAssembly module runs one call at a time, with no other task
        // to give way to, and no budget word at its stack's top.
        if self.target.is_wasm() || (!self.uses_tasks && !self.call_costs()) {
            return;
        }
        let i64_type = self.context.i64_type();
        let at = self.budget_word();
        let left = self
            .builder
            .build_load(i64_type, at, "budget")
            .expect(POSITIONED)
            .into_int_value();
        let left = self
            .builder
            .build_int_sub(left, i64_type.const_int(1, false), "budget")
            .expect(POSITIONED);
        self.builder.build_store(at, left).expect(POSITIONED);
        let spent = self
            .builder
            .build_int_compare(IntPredicate::SLE, left, i64_type.const_zero(), "spent")
            .expect(POSITIONED);
        let (preempt, go_on) = (self.append("preempt"), self.append("preempt.done"));
        self.builder
            .build_conditional_branch(spent, preempt, go_on)
            .expect(POSITIONED);
        self.builder.position_at_end(preempt);
        let function = self.runtime("lugha_rt_task_preempt", &[], None);
        self.builder
            .build_call(function, &[], "")
            .expect(POSITIONED);
        self.branch(go_on);
        self.builder.position_at_end(go_on);
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn only_programs_that_spawn_count_down() {
        let plain = ir("fun main() { let mut i = 0; while i < 3 { i += 1; } }");
        assert!(!plain.contains("budget.at"), "{plain}");
        let spawning = ir(
            "fun f() {}\nfun main() { let _ = scope s { s.spawn(f()); }; let mut i = 0; while i < 3 { i += 1; } }",
        );
        assert!(
            spawning.contains("call void @lugha_rt_task_preempt()"),
            "{spawning}"
        );
        // The countdown is the stack's top word, found from the stack
        // pointer: no thread's storage, nothing a moved task could miss.
        assert!(spawning.contains("@llvm.read_register.i64"), "{spawning}");
        assert!(
            spawning.contains("%budget.at = sub i64 %stack.top, 15"),
            "{spawning}"
        );
        assert!(!spawning.contains("lugha_rt_task_budget"), "{spawning}");
    }
}
