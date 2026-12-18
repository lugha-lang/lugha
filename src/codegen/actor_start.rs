//! An actor's start in codegen. A literal, `s.spawn(Counter { … })`, is
//! built by the spawning thread and moved to the actor in a counted block.
//! A call, `s.spawn(Counter.new(…))`, runs in the actor's own task: the
//! spawner evaluates its arguments into a closure (as for a spawned task),
//! hands it to the actor (`lugha_rt_actor_build`), and the actor's task
//! runs `lugha_actor_<state>.$start`, which calls it, keeps the state it
//! gives (`lugha_rt_actor_built`) and then runs the actor's loop. So a
//! state built that way is made, used and let go of on one task only.

use inkwell::module::Linkage;
use inkwell::values::{BasicValueEnum, FunctionValue, IntValue, PointerValue, StructValue};

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use super::value::Value;
use crate::check::Type;

/// How a new actor's state is made.
pub(super) enum ActorState<'ctx> {
    /// Built already, by the spawning thread; the caller keeps its holder.
    Value(BasicValueEnum<'ctx>),
    /// Built by this closure, run first by the actor's own task, which
    /// takes it.
    Build(StructValue<'ctx>),
}

impl<'ctx> Lowerer<'ctx> {
    /// [`Self::spawn_actor`] once its state is `made`: a value the caller
    /// keeps, which the actor's block holds anew, or a closure building it,
    /// which the actor takes. `name` is the actor's name as a C string;
    /// `mailbox` messages may wait for it.
    pub(super) fn spawn_actor_with(
        &mut self,
        state_type: &Type,
        (made, name, mailbox): (ActorState<'ctx>, PointerValue<'ctx>, IntValue<'ctx>),
        scope: BasicValueEnum<'ctx>,
        (scope_error, at): (&Type, usize),
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        let Type::Struct(key, targs) = state_type else {
            unreachable!("checked: an actor's state is a struct")
        };
        let (key, state_type) = (key.as_str(), state_type.clone());
        let ptr = self.context.ptr_type(Default::default());
        let (actor, run) = match made {
            ActorState::Build(build) => {
                let values = [ptr.const_null().into(), name.into(), mailbox.into()];
                let actor = self.call_rt("lugha_rt_actor_new", &values, true);
                self.actor_build(actor, build, &state_type);
                (actor, self.actor_start(&state_type))
            }
            ActorState::Value(state) => {
                let block = self.state_block(state, &state_type, true);
                let values = [block.into(), name.into(), mailbox.into()];
                let actor = self.call_rt("lugha_rt_actor_new", &values, true);
                (actor, self.actor_run())
            }
        };
        // The task's closure is the runtime's loop (after the constructor,
        // if any), its environment the actor: one holder more than the handle.
        let handle = Type::Actor(key.to_string(), targs.clone());
        self.rc_retain(actor, &handle);
        let pair = self.context.struct_type(&[ptr.into(), ptr.into()], false);
        let pair = self
            .builder
            .build_insert_value(
                pair.get_undef(),
                run.as_global_value().as_pointer_value(),
                0,
                "run",
            )
            .expect("a pair has 2 fields");
        let pair = self
            .builder
            .build_insert_value(pair, actor, 1, "run")
            .expect("a pair has 2 fields")
            .into_struct_value();
        let simple = key.rsplit('.').next().unwrap_or(key).to_string();
        let task = self.start_task_held(scope, scope_error, pair, &Type::Unit, (&simple, at))?;
        self.call_rt("lugha_rt_actor_started", &[task, actor], false);
        self.task_go(task);
        // The scope holds the task; the actor's handle is what `spawn` gives.
        self.rc_release(task, &Type::Task(Box::new(Type::Unit)));
        Ok(actor)
    }

    /// `state` (of type `state_type`) moved to a new counted block, which
    /// the actor holds; `borrowed` when the block must take a holder of
    /// its own (a value read from a place, not a call's fresh result).
    pub(super) fn state_block(
        &mut self,
        state: BasicValueEnum<'ctx>,
        state_type: &Type,
        borrowed: bool,
    ) -> PointerValue<'ctx> {
        if borrowed {
            self.rc_retain(state, state_type);
        }
        let drop = self.rc_box_drop(state_type);
        let size = self.element_size(state_type).max(1);
        let size = self.context.i64_type().const_int(size, false);
        let block = self.new_object(size, drop, "state");
        self.store_element(block, state_type, state);
        block
    }

    /// The runtime's loop, `lugha_rt_actor_run(actor)`.
    pub(super) fn actor_run(&self) -> FunctionValue<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        self.module
            .get_function("lugha_rt_actor_run")
            .unwrap_or_else(|| {
                let fn_type = self.context.void_type().fn_type(&[ptr.into()], false);
                self.module
                    .add_function("lugha_rt_actor_run", fn_type, None)
            })
    }

    /// Hands `actor` the closure `build` that makes its state: it, and
    /// what its arguments reach, cross to the actor's task, so they are
    /// marked shared here, as a spawned task's closure is.
    pub(super) fn actor_build(
        &mut self,
        actor: BasicValueEnum<'ctx>,
        build: StructValue<'ctx>,
        state_type: &Type,
    ) {
        let fun = Type::Fun(Vec::new(), Box::new(state_type.clone()));
        self.rc_mark(build.into(), &fun);
        let part = |this: &Self, i: u32, name: &str| {
            this.builder
                .build_extract_value(build, i, name)
                .expect("a pair has 2 fields")
        };
        let (code, env) = (part(self, 0, "code"), part(self, 1, "env"));
        self.call_rt("lugha_rt_actor_build", &[actor, code, env], false);
    }

    /// `lugha_actor_<state>.$start(actor)`, the task of an actor whose
    /// state a call builds: the call, then the loop. A panic or
    /// cancellation in the call unwinds to the task's entry, which ends
    /// the actor as one in a handler does.
    pub(super) fn actor_start(&mut self, state_type: &Type) -> FunctionValue<'ctx> {
        let symbol = format!(
            "lugha_actor_{}.$start",
            crate::check::symbol(&state_type.to_string())
        );
        if let Some(f) = self.module.get_function(&symbol) {
            return f;
        }
        let ptr = self.context.ptr_type(Default::default());
        let fn_type = self.context.void_type().fn_type(&[ptr.into()], false);
        let start = self
            .module
            .add_function(&symbol, fn_type, Some(Linkage::Internal));
        let saved_block = self.builder.get_insert_block();
        // Its own locals (a call's result slot) go in its own entry.
        let saved_function = self.function.replace(start);
        self.builder
            .position_at_end(self.context.append_basic_block(start, "entry"));
        let actor = start.get_nth_param(0).expect("declared with one parameter");
        let code = self.call_rt("lugha_rt_actor_build_code", &[actor], true);
        let env = self.call_rt("lugha_rt_actor_build_env", &[actor], true);
        let pair = self.context.struct_type(&[ptr.into(), ptr.into()], false);
        let pair = self
            .builder
            .build_insert_value(pair.get_undef(), code, 0, "code")
            .expect(POSITIONED);
        let pair = self
            .builder
            .build_insert_value(pair, env, 1, "env")
            .expect(POSITIONED)
            .into_struct_value();
        let Value::Val(state) = self.call_pair(pair, (&[], state_type), Vec::new()) else {
            unreachable!("an actor's state is a struct value")
        };
        let block = self.state_block(state, state_type, false);
        self.call_rt("lugha_rt_actor_built", &[actor, block.into()], false);
        let run = self.actor_run();
        self.builder
            .build_call(run, &[actor.into()], "")
            .expect(POSITIONED);
        self.builder.build_return(None).expect(POSITIONED);
        self.function = saved_function;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        start
    }
}
