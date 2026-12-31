//! Actors from the MIR, through codegen's own: the state's block, the
//! actor's start as a task of its scope, the argument blocks and the
//! handlers the runtime's loop calls all have codegen's layouts, so the
//! runtime meets one shape of actor. The MIR's operations borrow what
//! they are given, so what an actor keeps (its state or the closure that
//! builds it, a message's arguments) is held first.

use inkwell::values::BasicValueEnum;

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::actor_start::ActorState;
use crate::codegen::rc::RcOp;
use crate::codegen::value::Value;
use crate::mir::{Op, Operand};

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
