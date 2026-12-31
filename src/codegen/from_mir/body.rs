//! One MIR body as an LLVM function: a stack slot per local, a block per
//! MIR block, then each block's statements and terminator.

use std::collections::HashMap;

use inkwell::basic_block::BasicBlock;
use inkwell::types::BasicType;
use inkwell::values::{BasicMetadataValueEnum, FunctionValue, PointerValue, ValueKind};

use super::places::Mode;
use super::types::Types;
use super::unwind::{Pads, calls_since, mark};
use crate::check::Type;
use crate::codegen::lower::{Lowerer, POSITIONED};
use crate::codegen::rc::RcOp;
use crate::codegen::value::{is_aggregate, llvm_type};
use crate::mir::{
    Body, Callee, Const, Operand, Place, Projection, Statement, Terminator, may_panic,
    terminator_may_panic,
};

/// The state of one body being compiled.
pub(super) struct Emitter<'a, 'ctx> {
    pub(super) l: &'a mut Lowerer<'ctx>,
    pub(super) types: &'a Types,
    pub(super) functions: &'a HashMap<String, FunctionValue<'ctx>>,
    /// Each local's slot and the checker's type of what it holds.
    pub(super) slots: Vec<PointerValue<'ctx>>,
    pub(super) tys: Vec<Type>,
    blocks: Vec<BasicBlock<'ctx>>,
    /// The landing pads, when any block names a cleanup block.
    pads: Option<Pads<'ctx>>,
    /// A closure body's captures' types, which its environment holds.
    pub(super) captures: Vec<Type>,
    /// The slot holding the case table of the `select` that ran last.
    pub(super) selection: Option<PointerValue<'ctx>>,
    /// The arrays made unique before the loop the block being emitted is
    /// in: writes through them skip the copy-on-write test.
    pub(super) owned: Vec<crate::mir::Place>,
}

/// Fills `function` with `body`'s code.
pub(super) fn define<'ctx>(
    l: &mut Lowerer<'ctx>,
    types: &Types,
    functions: &HashMap<String, FunctionValue<'ctx>>,
    body: &Body,
) {
    let function = functions[&body.name];
    l.function = Some(function);
    let entry = l.context.append_basic_block(function, "entry");
    l.builder.position_at_end(entry);
    // Its entry checks the stack, as every function's: a task's stack has
    // no guard pages.
    l.mark_stack_check(function);
    let tys: Vec<Type> = (body.locals.iter())
        .map(|d| types.check(&d.ty).expect("the gap check found every type"))
        .collect();
    // A `mut` parameter's slot is the caller's place: the callee reads and
    // writes it there, so on return or unwind it holds the last value, as
    // the MIR's lending gives it back.
    let lent = |i: usize| body.mutable.contains(&crate::mir::Local(i as u32));
    let slots: Vec<PointerValue> = (tys.iter().enumerate())
        .map(|(i, ty)| match i {
            1.. if i <= body.params as usize && lent(i) => function
                .get_nth_param(i as u32 - 1)
                .expect("declared with its parameters")
                .into_pointer_value(),
            _ => (l.builder)
                .build_alloca(llvm_type(l.context, ty), &format!("_{i}"))
                .expect(POSITIONED),
        })
        .collect();
    let pads = (body.blocks.iter())
        .any(|b| b.unwind.is_some())
        .then(|| Pads::new(l));
    // A `@caller_location` body's last parameter is its caller's place.
    let last = body.locals.get(body.params as usize);
    l.copy_place = (body.params > 0
        && last.and_then(|d| d.name.as_deref()) == Some(crate::mir::PLACE))
    .then(|| {
        function
            .get_nth_param(body.params - 1)
            .expect("declared with its parameters")
    });
    let params = function.get_param_iter().zip(&slots[1..]).zip(&tys[1..]);
    for (i, ((param, slot), ty)) in (1..).zip(params) {
        if lent(i) {
            continue;
        }
        if is_aggregate(ty) {
            // A pointer to the caller's storage, as codegen passes them:
            // copied in, never loaded whole.
            let size = (llvm_type(l.context, ty).size_of()).expect("a struct or enum has a size");
            (l.builder)
                .build_memcpy(*slot, 8, param.into_pointer_value(), 8, size)
                .expect(POSITIONED);
        } else {
            l.builder.build_store(*slot, param).expect(POSITIONED);
        }
    }
    let blocks: Vec<BasicBlock> = (0..body.blocks.len())
        .map(|i| l.context.append_basic_block(function, &format!("bb{i}")))
        .collect();
    l.builder
        .build_unconditional_branch(blocks[0])
        .expect(POSITIONED);
    let mut emitter = Emitter {
        l,
        types,
        functions,
        slots,
        tys,
        blocks,
        pads,
        captures: (body.env.iter())
            .map(|(_, ty)| types.check(ty).expect("the gap check found every type"))
            .collect(),
        selection: None,
        owned: Vec::new(),
    };
    let hoists = crate::mir::hoists(body, |p| matches!(emitter.place_type(p), Type::Array(_)));
    for (i, block) in body.blocks.iter().enumerate() {
        emitter.l.builder.position_at_end(emitter.blocks[i]);
        let here = crate::mir::BlockId(i as u32);
        emitter.enter_hoists(&hoists, here);
        // Only where the MIR says a panic may start does it unwind to the
        // cleanup block, which lets go of what is held there and nowhere
        // else: a call to make a string, before the string is held, gets
        // no pad.
        let mut calls = Vec::new();
        let covered = block.unwind.is_some();
        for statement in &block.statements {
            let at = (covered && may_panic(statement)).then(|| mark(emitter.l));
            emitter.statement(statement);
            if let Some(at) = at {
                calls.extend(calls_since(emitter.l, &at));
            }
        }
        emitter.own_before(&hoists, here);
        let at = (covered && terminator_may_panic(&block.terminator)).then(|| mark(emitter.l));
        emitter.terminator(&block.terminator);
        if let Some(at) = at {
            calls.extend(calls_since(emitter.l, &at));
        }
        if let Some(cleanup) = block.unwind {
            let to = (cleanup, emitter.blocks[cleanup.0 as usize]);
            let pads = emitter.pads.as_mut().expect("made for a body with cleanup");
            pads.cover(emitter.l, calls, to);
        }
    }
}

impl<'ctx> Emitter<'_, 'ctx> {
    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Assign(place, rvalue) => {
                let dest = self.place_type(place);
                let value = self.rvalue(rvalue, &dest);
                self.store(place, value);
            }
            Statement::Retain(place) => self.count(place, RcOp::Retain),
            Statement::Release(place) => self.count(place, RcOp::Release),
            Statement::ReleaseExcept(local, place) => self.release_except(*local, place),
            Statement::Push(place, value, at) => self.push(place, value, *at),
            Statement::Clear(place, at) => self.clear(place, *at),
            Statement::Swap(a, b) => self.swap(a, b),
            Statement::Set(place, value) => self.ref_set(place, value),
        }
    }

    /// `op` on every counted object the value at `place` holds.
    pub(super) fn count(&mut self, place: &Place, op: RcOp) {
        // A release takes the value out of its slot, as the MIR's does:
        // an element's array is made the releaser's own first, so a shared
        // array's element is never let go of under its other holders.
        let through_index = (place.projection.iter()).any(|p| matches!(p, Projection::Index(..)));
        let mode = match op {
            RcOp::Release if through_index => Mode::Write,
            _ => Mode::Read,
        };
        let (at, ty, _) = self.address_for(place, mode);
        self.l.rc_value_at(at, &ty, op);
    }

    fn terminator(&mut self, terminator: &Terminator) {
        let builder = &self.l.builder;
        match terminator {
            Terminator::Goto(to) => {
                let to = self.blocks[to.0 as usize];
                builder.build_unconditional_branch(to).expect(POSITIONED);
            }
            Terminator::Branch { cond, then, else_ } => {
                let cond = self.operand(cond).into_int_value();
                let (then, else_) = (self.blocks[then.0 as usize], self.blocks[else_.0 as usize]);
                (self.l.builder)
                    .build_conditional_branch(cond, then, else_)
                    .expect(POSITIONED);
            }
            Terminator::SwitchVariant {
                place,
                targets,
                otherwise,
            } => {
                let (at, ty, _) = self.address(place);
                let tag = self.l.tag(&ty, at);
                let cases: Vec<_> = (targets.iter())
                    .map(|(index, _, to)| {
                        let index = tag.get_type().const_int(u64::from(*index), false);
                        (index, self.blocks[to.0 as usize])
                    })
                    .collect();
                let otherwise = self.blocks[otherwise.0 as usize];
                (self.l.builder)
                    .build_switch(tag, otherwise, &cases)
                    .expect(POSITIONED);
            }
            Terminator::Return => {
                if self.tys[0] == Type::Unit {
                    builder.build_return(None).expect(POSITIONED);
                } else {
                    let value = self.load(&Place::local(crate::mir::Local(0)));
                    (self.l.builder)
                        .build_return(Some(&value))
                        .expect(POSITIONED);
                }
            }
            Terminator::Panic(message) => self.panic(message),
            Terminator::Call {
                callee,
                args,
                dest,
                next,
                mutable,
            } => {
                self.call(callee, args, mutable, *dest);
                let next = self.blocks[next.0 as usize];
                (self.l.builder)
                    .build_unconditional_branch(next)
                    .expect(POSITIONED);
            }
            Terminator::Resume => {
                let pads = self.pads.as_ref().expect("a cleanup block is named");
                pads.resume(self.l);
            }
            Terminator::Unreachable => {
                builder.build_unreachable().expect(POSITIONED);
            }
            Terminator::Tick { next } => {
                self.l.preempt_point();
                let next = self.blocks[next.0 as usize];
                (self.l.builder)
                    .build_unconditional_branch(next)
                    .expect(POSITIONED);
            }
            Terminator::Catch { scope, next } => {
                self.catch(*scope);
                let next = self.blocks[next.0 as usize];
                (self.l.builder)
                    .build_unconditional_branch(next)
                    .expect(POSITIONED);
            }
        }
    }

    /// A call of a body, printing, or one of the runtime's operations.
    fn call(
        &mut self,
        callee: &Callee,
        args: &[Operand],
        mutable: &[u32],
        dest: crate::mir::Local,
    ) {
        let name = match callee {
            Callee::Fn(name) | Callee::Own { name, .. } => name,
            Callee::Print { newline, stderr } => {
                let value = args.last().expect("a print call has its value");
                return self.print(value, *newline, *stderr);
            }
            Callee::Value(place) => return self.call_value(place, args, mutable, dest),
            Callee::Dynamic(method, at) => {
                return self.call_dynamic((method, *at), args, mutable, dest);
            }
            Callee::Runtime(op, at) => return self.runtime_op(op, args, dest, *at),
            Callee::Extern { key, at } => return self.call_extern(key, at, args, dest),
        };
        let function = self.functions[name];
        let values = self.arguments(args, mutable);
        let site = (self.l.builder)
            .build_call(function, &values, "call")
            .expect(POSITIONED);
        if let ValueKind::Basic(value) = site.try_as_basic_value() {
            self.store(&Place::local(dest), value);
        }
    }

    /// A call of the function value at `place`: its code, called
    /// indirectly with its environment first, as every value's code takes.
    fn call_value(
        &mut self,
        place: &Place,
        args: &[Operand],
        mutable: &[u32],
        dest: crate::mir::Local,
    ) {
        let Type::Fun(params, ret) = self.place_type(place) else {
            unreachable!("the MIR calls only function values")
        };
        let pair = self.load(place).into_struct_value();
        let get = |l: &Lowerer<'ctx>, i, name| {
            (l.builder)
                .build_extract_value(pair, i, name)
                .expect("a function value has two fields")
                .into_pointer_value()
        };
        let (code, env) = (get(self.l, 0, "code"), get(self.l, 1, "env"));
        let ptr = self.l.context.ptr_type(Default::default());
        let mut types: Vec<inkwell::types::BasicMetadataTypeEnum> = vec![ptr.into()];
        for (i, param) in (0u32..).zip(&params) {
            types.push(match mutable.contains(&i) {
                true => ptr.into(),
                false => self.l.param_type(param),
            });
        }
        let fn_type = match &*ret {
            Type::Unit => self.l.context.void_type().fn_type(&types, false),
            ret => llvm_type(self.l.context, ret).fn_type(&types, false),
        };
        let mut values = vec![env.into()];
        values.extend(self.arguments(args, mutable));
        let site = (self.l.builder)
            .build_indirect_call(fn_type, code, &values, "call")
            .expect(POSITIONED);
        if let ValueKind::Basic(value) = site.try_as_basic_value() {
            self.store(&Place::local(dest), value);
        }
    }

    /// A call of `method` through the interface value that is the first
    /// argument: its table's slot, called with the box, then the rest. A
    /// `mut self` receiver's box is made the caller's own first, copied
    /// through its table when shared, as the MIR lends it; a copy is
    /// reported at `at`, where the receiver starts.
    fn call_dynamic(
        &mut self,
        (method, at): (&str, usize),
        args: &[Operand],
        mutable: &[u32],
        dest: crate::mir::Local,
    ) {
        let receiver = &args[0];
        let interface = self.operand_type(receiver);
        let pair = match (mutable.contains(&0), receiver) {
            (true, Operand::Place(place)) => {
                let (slot, ty, _) = self.address_for(place, Mode::Write);
                let pair = (self.l.builder)
                    .build_load(llvm_type(self.l.context, &ty), slot, "receiver")
                    .expect(POSITIONED)
                    .into_struct_value();
                self.l.rc_own_box(pair, (slot, &ty, false), at)
            }
            _ => self.operand(receiver).into_struct_value(),
        };
        let (table, boxed) = self.l.parts(pair);
        let (slot, signature) = super::interfaces::slot_index(self.l, &interface, method);
        let code = self.l.slot(table, slot);
        let fn_type = super::interfaces::slot_type(self.l, &signature, mutable);
        let rest: Vec<u32> = (mutable.iter()).filter_map(|i| i.checked_sub(1)).collect();
        let mut values = vec![boxed.into()];
        values.extend(self.arguments(&args[1..], &rest));
        let site = (self.l.builder)
            .build_indirect_call(fn_type, code, &values, "dyn")
            .expect(POSITIONED);
        if let ValueKind::Basic(value) = site.try_as_basic_value() {
            self.store(&Place::local(dest), value);
        }
    }

    /// A call's arguments: each `mut` one its place's address, the rest as
    /// `argument` passes them.
    fn arguments(
        &mut self,
        args: &[Operand],
        mutable: &[u32],
    ) -> Vec<BasicMetadataValueEnum<'ctx>> {
        (0u32..)
            .zip(args)
            .map(|(i, a)| match (mutable.contains(&i), a) {
                // Lent: the caller's place, each array on the way made the
                // caller's own first.
                (true, Operand::Place(place)) => self.address_for(place, Mode::Write).0.into(),
                _ => self.argument(a),
            })
            .collect()
    }

    /// `a` as a call passes it: a struct or enum as a pointer to where it
    /// is, which the callee copies in, so it is never loaded whole.
    fn argument(&mut self, a: &Operand) -> BasicMetadataValueEnum<'ctx> {
        let place = match a {
            Operand::Place(place) => place.clone(),
            Operand::Move(local) => Place::local(*local),
            Operand::Const(_) => return self.operand(a).into(),
        };
        if is_aggregate(&self.place_type(&place)) {
            return self.address(&place).0.into();
        }
        self.load(&place).into()
    }

    /// `print` or `println` to stdout, or to stderr, as codegen's do.
    fn print(&mut self, value: &Operand, newline: bool, stderr: bool) {
        let ty = self.operand_type(value);
        let value = self.operand(value);
        if stderr {
            let text = self.l.text(value, &ty);
            let line = self.l.context.i32_type();
            let line = line.const_int(u64::from(newline), false);
            self.l.rt(
                "lugha_rt_eprint",
                &[Type::String, Type::I32],
                None,
                &[text, line.into()],
            );
            self.l.rc_drop_string(text);
            return;
        }
        if newline {
            self.l.rt("lugha_rt_print_begin", &[], None, &[]);
        }
        let print = self.l.runtime(
            &format!("lugha_rt_print_{}", crate::codegen::runtime::suffix(&ty)),
            std::slice::from_ref(&ty),
            None,
        );
        let printed = self.l.abi_value(&ty, value);
        (self.l.builder)
            .build_call(print, &[printed], "")
            .expect(POSITIONED);
        if newline {
            self.l.rt("lugha_rt_print_newline", &[], None, &[]);
            // The text and its newline as one line.
            self.l.rt("lugha_rt_print_end", &[], None, &[]);
        }
    }

    /// `panic(msg)`: the MIR's message ends with the place it was written,
    /// ` at file:line:col`. A constant one is taken apart here, as the
    /// runtime's panic wants; one built at run time goes as it is.
    fn panic(&mut self, message: &Operand) {
        let (text, file, line, col) = match message {
            Operand::Const(Const::Str(text)) => match placed(text) {
                Some((text, file, line, col)) => (text.to_string(), file.to_string(), line, col),
                None => (text.clone(), self.file(), 1, 1),
            },
            _ => {
                let message = self.operand(message);
                self.l
                    .rt("lugha_rt_panic_text", &[Type::String], None, &[message]);
                self.l.builder.build_unreachable().expect(POSITIONED);
                return;
            }
        };
        let message = self.l.string_literal(&text);
        let file = (self.l.builder)
            .build_global_string_ptr(&file, "file")
            .expect(POSITIONED)
            .as_pointer_value();
        let i64_type = self.l.context.i64_type();
        self.l.rt(
            "lugha_rt_panic",
            &[Type::String, Type::String, Type::I64, Type::I64],
            None,
            &[
                message.into(),
                file.into(),
                i64_type.const_int(line, false).into(),
                i64_type.const_int(col, false).into(),
            ],
        );
        self.l.builder.build_unreachable().expect(POSITIONED);
    }

    /// The name of the file the body's program starts in.
    fn file(&self) -> String {
        self.l.source.file_at(0).0.name.clone()
    }
}

/// `message at file:line:col` taken apart, if it ends with a place.
fn placed(text: &str) -> Option<(&str, &str, u64, u64)> {
    let at = text.rfind(" at ")?;
    let (message, place) = (&text[..at], &text[at + 4..]);
    let mut parts = place.rsplitn(3, ':');
    let col = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let file = parts.next()?;
    Some((message, file, line, col))
}
