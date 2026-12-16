//! One MIR body as an LLVM function: a stack slot per local, a block per
//! MIR block, then each block's statements and terminator.

use std::collections::HashMap;

use inkwell::basic_block::BasicBlock;
use inkwell::values::{BasicMetadataValueEnum, FunctionValue, PointerValue, ValueKind};

use super::types::Types;
use crate::check::Type;
use crate::codegen::lower::{Lowerer, POSITIONED};
use crate::codegen::value::llvm_type;
use crate::mir::{Body, Callee, Const, Operand, Place, Statement, Terminator};

/// The state of one body being compiled.
pub(super) struct Emitter<'a, 'ctx> {
    pub(super) l: &'a mut Lowerer<'ctx>,
    functions: &'a HashMap<String, FunctionValue<'ctx>>,
    /// Each local's slot and the checker's type of what it holds.
    pub(super) slots: Vec<PointerValue<'ctx>>,
    pub(super) tys: Vec<Type>,
    blocks: Vec<BasicBlock<'ctx>>,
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
    let slots: Vec<PointerValue> = (tys.iter().enumerate())
        .map(|(i, ty)| {
            (l.builder)
                .build_alloca(llvm_type(l.context, ty), &format!("_{i}"))
                .expect(POSITIONED)
        })
        .collect();
    for (param, slot) in function.get_param_iter().zip(&slots[1..]) {
        l.builder.build_store(*slot, param).expect(POSITIONED);
    }
    let blocks: Vec<BasicBlock> = (0..body.blocks.len())
        .map(|i| l.context.append_basic_block(function, &format!("bb{i}")))
        .collect();
    l.builder
        .build_unconditional_branch(blocks[0])
        .expect(POSITIONED);
    let mut emitter = Emitter {
        l,
        functions,
        slots,
        tys,
        blocks,
    };
    for (i, block) in body.blocks.iter().enumerate() {
        emitter.l.builder.position_at_end(emitter.blocks[i]);
        for statement in &block.statements {
            emitter.statement(statement);
        }
        emitter.terminator(&block.terminator);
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
            _ => unreachable!("the gap check leaves only assignments"),
        }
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
                ..
            } => {
                self.call(callee, args, *dest);
                let next = self.blocks[next.0 as usize];
                (self.l.builder)
                    .build_unconditional_branch(next)
                    .expect(POSITIONED);
            }
            // Reached only through unwind edges and tasks, which the gap
            // check leaves out: such a block is never entered.
            Terminator::Unreachable
            | Terminator::Resume
            | Terminator::Tick { .. }
            | Terminator::Catch { .. } => {
                builder.build_unreachable().expect(POSITIONED);
            }
        }
    }

    /// A call of a body, or printing.
    fn call(&mut self, callee: &Callee, args: &[Operand], dest: crate::mir::Local) {
        let name = match callee {
            Callee::Fn(name) | Callee::Own { name, .. } => name,
            Callee::Print { newline, stderr } => {
                let value = args.last().expect("a print call has its value");
                return self.print(value, *newline, *stderr);
            }
            _ => unreachable!("the gap check leaves only direct calls and printing"),
        };
        let function = self.functions[name];
        let values: Vec<BasicMetadataValueEnum> =
            args.iter().map(|a| self.operand(a).into()).collect();
        let site = (self.l.builder)
            .build_call(function, &values, "call")
            .expect(POSITIONED);
        if let ValueKind::Basic(value) = site.try_as_basic_value() {
            self.store(&Place::local(dest), value);
        }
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
    /// ` at file:line:col`, which the runtime takes apart from it.
    fn panic(&mut self, message: &Operand) {
        let (text, file, line, col) = match message {
            Operand::Const(Const::Str(text)) => match placed(text) {
                Some((text, file, line, col)) => (text.to_string(), file.to_string(), line, col),
                None => (text.clone(), self.file(), 1, 1),
            },
            _ => unreachable!("the gap check leaves only constant messages"),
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
