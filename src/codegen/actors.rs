//! Actors in codegen. An actor's state is its struct and
//! its methods ordinary methods (`lugha_fn_Counter.add`). Each method a
//! handle calls gets a handler `lugha_actor_Counter.add(state, args,
//! result)`, which the actor's green thread runs: it reads the arguments
//! from a counted block (element layout, one field each), calls the method on the
//! state and stores the result. A call on a handle copies its arguments into
//! such a block and goes through `lugha_rt_actor_call` (waits) or
//! `lugha_rt_actor_cast` (doesn't).

use inkwell::module::Linkage;
use inkwell::types::{BasicType, BasicTypeEnum, StructType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValueEnum, FunctionValue, PointerValue, ValueKind,
};

use super::actor_start::ActorState;
use super::body::Emitter;
use super::lower::{Lowerer, POSITIONED};
use super::rc::RcOp;
use super::value::{Value, is_aggregate};
use crate::check::Type;
use crate::mir::{Op, Operand};

impl<'ctx> Lowerer<'ctx> {
    /// Sends the message `handler` with the arguments `values` (each a
    /// holder of its own, of `params`' types) to the actor `handle`: a call
    /// waiting for its `ret`, or a cast.
    pub(super) fn send(
        &mut self,
        handle: BasicValueEnum<'ctx>,
        handler: FunctionValue<'ctx>,
        (params, ret): (&[Type], Option<&Type>),
        values: Vec<BasicValueEnum<'ctx>>,
        at: [BasicValueEnum<'ctx>; 3],
    ) -> Value<'ctx> {
        let block = match self.args_layout(params) {
            Some(layout) => {
                let size = layout.size_of().expect("argument blocks are sized");
                // The block holds the arguments.
                let drop = self.rc_env_drop(layout, params, true);
                let block = self.new_object(size, drop, "args");
                for (i, (value, ty)) in (0u32..).zip(values.into_iter().zip(params)) {
                    let at = self
                        .builder
                        .build_struct_gep(layout, block, i, "arg")
                        .expect("a field per argument");
                    self.store_element(at, ty, value);
                }
                // It crosses to the actor: marked shared.
                self.rc_pointer_op(block, super::rc::RcOp::Mark);
                block
            }
            None => self.context.ptr_type(Default::default()).const_null(),
        };
        let handler = handler.as_global_value().as_pointer_value();
        match ret {
            Some(ret) => {
                let size = self
                    .context
                    .i64_type()
                    .const_int(self.element_size(ret).max(1), false);
                let values = [
                    handle,
                    handler.into(),
                    block.into(),
                    size.into(),
                    at[0],
                    at[1],
                    at[2],
                ];
                let result = self.call_rt("lugha_rt_actor_call", &values, true);
                let value = self.load_element(result.into_pointer_value(), ret);
                // The result is the caller's now, marked by the actor; its
                // block is freed.
                self.call_rt("lugha_rt_rc_block_done", &[result], false);
                Value::Val(value)
            }
            None => {
                let values = [handle, handler.into(), block.into(), at[0], at[1], at[2]];
                self.call_rt("lugha_rt_actor_cast", &values, false);
                Value::Void
            }
        }
    }

    /// `lugha_actor_<Actor>.<name>$send(box, params…)`: the slot of an
    /// interface table built for actor handles of type `handle`: it sends
    /// the message running `method` (the state's own, or the interface's
    /// default for it) and gives its result, so a call through the
    /// interface is a message.
    pub(super) fn send_slot(
        &mut self,
        handle: &Type,
        name: &str,
        method: FunctionValue<'ctx>,
        (params, ret): (&[Type], &Type),
    ) -> FunctionValue<'ctx> {
        let symbol = format!(
            "lugha_actor_{}.{name}$send",
            crate::check::symbol(&handle.to_string())
        );
        if let Some(existing) = self.module.get_function(&symbol) {
            return existing;
        }
        let ptr = self.context.ptr_type(Default::default());
        let mut types: Vec<inkwell::types::BasicMetadataTypeEnum> = vec![ptr.into()];
        types.extend(params.iter().map(|p| self.param_type(p)));
        let fn_type = match ret {
            Type::Unit => self.context.void_type().fn_type(&types, false),
            ret => super::value::llvm_type(self.context, ret).fn_type(&types, false),
        };
        let slot = self
            .module
            .add_function(&symbol, fn_type, Some(Linkage::Internal));
        let (saved_block, saved_function) = (self.builder.get_insert_block(), self.function);
        self.function = Some(slot);
        self.builder
            .position_at_end(self.context.append_basic_block(slot, "entry"));
        let param = |i: u32| slot.get_nth_param(i).expect("declared with its parameters");
        let boxed = param(0).into_pointer_value();
        let handle_value = self.load_element(boxed, handle);
        let mut values = Vec::new();
        for (i, ty) in (1u32..).zip(params) {
            let value = match is_aggregate(ty) {
                true => self
                    .builder
                    .build_load(
                        super::value::llvm_type(self.context, ty),
                        param(i).into_pointer_value(),
                        "arg",
                    )
                    .expect(POSITIONED),
                false => param(i),
            };
            // The caller keeps its arguments; the message holds its own.
            self.rc_retain(value, ty);
            values.push(value);
        }
        let ret = (*ret != Type::Unit).then(|| ret.clone());
        let handler = self.handler((&handle.to_string(), name), &method, params, ret.as_ref());
        let file = self
            .builder
            .build_global_string_ptr("", "nowhere")
            .expect(POSITIONED);
        let zero = self.context.i64_type().const_zero();
        let at = [file.as_pointer_value().into(), zero.into(), zero.into()];
        match self.send(handle_value, handler, (params, ret.as_ref()), values, at) {
            Value::Val(v) => self.builder.build_return(Some(&v)),
            _ => self.builder.build_return(None),
        }
        .expect(POSITIONED);
        self.function = saved_function;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        slot
    }

    /// `lugha_actor_<Actor>.<method>(state, args, result)`, made once per
    /// method of each actor (each instance of a generic one).
    pub(super) fn handler(
        &mut self,
        (owner, name): (&str, &str),
        method: &FunctionValue<'ctx>,
        params: &[Type],
        ret: Option<&Type>,
    ) -> FunctionValue<'ctx> {
        // Named like the method's own symbol: the handle's type, then `.name`.
        let symbol = format!("lugha_actor_{}.{name}", crate::check::symbol(owner));
        if let Some(existing) = self.module.get_function(&symbol) {
            return existing;
        }
        let ptr = self.context.ptr_type(Default::default());
        let fn_type = self
            .context
            .void_type()
            .fn_type(&[ptr.into(), ptr.into(), ptr.into()], false);
        let handler = self
            .module
            .add_function(&symbol, fn_type, Some(Linkage::Internal));
        let (saved_block, saved_function) = (self.builder.get_insert_block(), self.function);
        self.function = Some(handler);
        self.builder
            .position_at_end(self.context.append_basic_block(handler, "entry"));
        let param = |i: u32| {
            handler
                .get_nth_param(i)
                .expect("declared with three parameters")
                .into_pointer_value()
        };
        let mut values: Vec<BasicMetadataValueEnum<'ctx>> = vec![param(0).into()];
        if let Some(layout) = self.args_layout(params) {
            for (i, ty) in (0u32..).zip(params) {
                let at = self
                    .builder
                    .build_struct_gep(layout, param(1), i, "arg")
                    .expect("a field per argument");
                let value = self.load_element(at, ty);
                values.push(if is_aggregate(ty) {
                    let slot = self.entry_alloca(ty, "arg");
                    self.builder.build_store(slot, value).expect(POSITIONED);
                    slot.into()
                } else {
                    value.into()
                });
            }
        }
        let site = self
            .builder
            .build_call(*method, &values, "result")
            .expect(POSITIONED);
        if let (Some(ret), ValueKind::Basic(result)) = (ret, site.try_as_basic_value()) {
            // The answer crosses to the caller: marked here, on the actor's
            // task, before the caller can see it.
            self.rc_mark(result, ret);
            self.store_element(param(2), ret, result);
        }
        self.builder.build_return(None).expect(POSITIONED);
        self.function = saved_function;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        handler
    }

    /// The argument block's layout: each parameter in element layout.
    fn args_layout(&self, params: &[Type]) -> Option<StructType<'ctx>> {
        if params.is_empty() {
            return None;
        }
        let fields: Vec<BasicTypeEnum> = params.iter().map(|p| self.storage_type(p)).collect();
        Some(self.context.struct_type(&fields, false))
    }

    /// The actor's name as a C string, for its panics and printing.
    pub(super) fn actor_name(&mut self, key: &str) -> PointerValue<'ctx> {
        let name = key.rsplit('.').next().unwrap_or(key);
        self.builder
            .build_global_string_ptr(name, "actor.name")
            .expect(POSITIONED)
            .as_pointer_value()
    }

    /// Calls runtime function `name` with `values`, declared from them; its
    /// pointer result when `returns`.
    pub(super) fn call_rt(
        &mut self,
        name: &str,
        values: &[BasicValueEnum<'ctx>],
        returns: bool,
    ) -> BasicValueEnum<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        let function = self.module.get_function(name).unwrap_or_else(|| {
            let params: Vec<_> = values.iter().map(|v| v.get_type().into()).collect();
            let fn_type = if returns {
                ptr.fn_type(&params, false)
            } else {
                self.context.void_type().fn_type(&params, false)
            };
            self.module.add_function(name, fn_type, None)
        });
        let args: Vec<_> = values.iter().map(|v| (*v).into()).collect();
        let site = self
            .builder
            .build_call(function, &args, "rt")
            .expect(POSITIONED);
        match site.try_as_basic_value() {
            ValueKind::Basic(value) => value,
            // A void call's value is never used.
            ValueKind::Instruction(_) => ptr.const_null().into(),
        }
    }
}

// Actors from the MIR, through codegen's own: the state's block, the
// actor's start as a task of its scope, the argument blocks and the
// handlers the runtime's loop calls all have codegen's layouts, so the
// runtime meets one shape of actor. The MIR's operations borrow what
// they are given, so what an actor keeps (its state or the closure that
// builds it, a message's arguments) is held first.

/// The prelude's `Error`, which an actor's scope fails with: as a task's
/// failure is, in a program built from the MIR.
const ERROR: &str = "$prelude.Error";

impl<'ctx> Emitter<'_, 'ctx> {
    /// The actor operation `op` on `args`, written at source offset `at`,
    /// giving a `dest`: its value, if any.
    pub(super) fn actor_op(
        &mut self,
        op: &Op,
        args: &[Operand],
        dest: &Type,
        at: usize,
    ) -> Option<BasicValueEnum<'ctx>> {
        match op {
            Op::ActorSpawn { build, mailbox, .. } => {
                Some(self.spawn_actor(args, (*build, *mailbox), dest, at))
            }
            Op::Message { body, waits, .. } => self.message(body, *waits, args, dest, at),
            Op::ActorStop { .. } => {
                let mut values = vec![self.operand(&args[0])];
                values.extend(self.l.location(at));
                self.l.call_rt("lugha_rt_actor_stop", &values, false);
                None
            }
            _ => unreachable!("only actors' operations come here"),
        }
    }

    /// `s.spawn(state)`, `(scope, state)`, or with `build`, `(scope,
    /// closure)`: the handle `dest`, whose actor `mailbox` messages may
    /// wait for.
    fn spawn_actor(
        &mut self,
        args: &[Operand],
        (build, mailbox): (bool, u64),
        dest: &Type,
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let Type::Actor(key, targs) = dest else {
            unreachable!("an actor's spawn gives its handle")
        };
        let state = Type::Struct(key.clone(), targs.clone());
        let name = self.l.actor_name(key);
        let rec = self.record(&args[0]);
        let value = self.operand(&args[1]);
        let made = match build {
            // The actor takes a holder of the closure.
            true => {
                let fun = Type::Fun(Vec::new(), Box::new(state.clone()));
                self.l.rc_value(value, &fun, RcOp::Retain);
                ActorState::Build(value.into_struct_value())
            }
            false => ActorState::Value(value),
        };
        let error = Type::Interface(ERROR.to_string(), Vec::new());
        let mailbox = self.l.context.i64_type().const_int(mailbox, false);
        (self.l)
            .spawn_actor_with(&state, (made, name, mailbox), rec.into(), (&error, at))
            .expect("starting an actor builds nothing that can fail")
    }

    /// The message running `body` on the actor `args[0]` with the rest of
    /// `args`, each held anew for it: its result `dest` when it `waits`.
    fn message(
        &mut self,
        body: &str,
        waits: bool,
        args: &[Operand],
        dest: &Type,
        at: usize,
    ) -> Option<BasicValueEnum<'ctx>> {
        let handle_type = self.operand_type(&args[0]);
        let handle = self.operand(&args[0]);
        let mut params = Vec::new();
        let mut values = Vec::new();
        for arg in &args[1..] {
            let ty = self.operand_type(arg);
            let value = self.operand(arg);
            self.l.rc_value(value, &ty, RcOp::Retain);
            params.push(ty);
            values.push(value);
        }
        let ret = waits.then(|| dest.clone());
        let method = self.functions[body];
        // One handler per method the actor runs, named by it, as the
        // method's own symbol names it after its type.
        let name = method_name(body);
        let owner = handle_type.to_string();
        let handler = (self.l).handler((&owner, name), &method, &params, ret.as_ref());
        let at = self.l.location(at);
        match (self.l).send(handle, handler, (&params, ret.as_ref()), values, at) {
            Value::Val(value) => Some(value),
            _ => None,
        }
    }
}

/// The method a body named `Type.method`, `Box<a.b.T>.put` or
/// `Box<i64>.put<u8>` runs: after its last `.` outside `<…>`, without its
/// own type arguments.
fn method_name(body: &str) -> &str {
    let mut depth = 0;
    let mut last = 0;
    for (i, c) in body.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            '.' if depth == 0 => last = i + 1,
            _ => {}
        }
    }
    let method = &body[last..];
    method.split('<').next().unwrap_or(method)
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    const COUNTER: &str = "actor Counter {
        count: i64,
        fun add(mut self, n: i64) { self.count += n; }
        fun get(self): i64 = self.count;
    }\n";

    #[test]
    fn calls_wait_and_casts_do_not() {
        let ir = ir(&format!(
            "{COUNTER}fun main(root: Scope) {{ let c = root.spawn(Counter {{ count: 0 }}); c.add(1); let n = c.get(); }}"
        ));
        assert!(ir.contains("call ptr @lugha_rt_actor_new("), "{ir}");
        assert!(ir.contains("@lugha_rt_actor_run"), "{ir}");
        assert!(ir.contains("call void @lugha_rt_actor_cast(ptr %"), "{ir}");
        assert!(ir.contains("@lugha_actor_Counter.add"), "{ir}");
        assert!(ir.contains("call ptr @lugha_rt_actor_call(ptr %"), "{ir}");
        assert!(
            ir.contains("define internal void @lugha_actor_Counter.get(ptr"),
            "{ir}"
        );
    }

    #[test]
    fn a_handler_calls_the_method_on_the_state() {
        let ir = ir(&format!(
            "{COUNTER}fun main(root: Scope) {{ let c = root.spawn(Counter {{ count: 0 }}); c.add(1); }}"
        ));
        let handler = &ir[ir
            .find("define internal void @lugha_actor_Counter.add")
            .unwrap()..];
        let handler = &handler[..handler.find("\n}\n").unwrap()];
        assert!(
            handler.contains("call void @lugha_fn_Counter.add(ptr %0, i64"),
            "{handler}"
        );
    }
}
