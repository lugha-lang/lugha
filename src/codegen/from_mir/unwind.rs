//! A MIR body's cleanup blocks as landing pads: in a block naming an
//! unwind block, the calls where the MIR says a panic may start get a pad
//! that keeps the exception in the function's one slot and goes to that
//! block, whose `resume` takes it back out.

use std::collections::HashMap;

use inkwell::basic_block::BasicBlock;
use inkwell::values::{InstructionOpcode, InstructionValue, PointerValue};

use crate::codegen::lower::{Lowerer, POSITIONED};
use crate::codegen::unwind::{PAD_KIND, unwinds};
use crate::mir::BlockId;

/// One function's pads: the exception's slot, and a pad per cleanup
/// block, made the first time a block names it.
pub(super) struct Pads<'ctx> {
    slot: PointerValue<'ctx>,
    by_cleanup: HashMap<BlockId, usize>,
}

impl<'ctx> Pads<'ctx> {
    /// The exception's slot, made where the builder is (the entry block).
    pub(super) fn new(l: &Lowerer<'ctx>) -> Self {
        let slot = (l.builder)
            .build_alloca(l.caught(), "unwinding")
            .expect(POSITIONED);
        Pads {
            slot,
            by_cleanup: HashMap::new(),
        }
    }

    /// Gives `calls` the pad going to `cleanup`.
    pub(super) fn cover(
        &mut self,
        l: &mut Lowerer<'ctx>,
        calls: Vec<InstructionValue<'ctx>>,
        cleanup: (BlockId, BasicBlock<'ctx>),
    ) {
        if calls.is_empty() {
            return;
        }
        let pad = match self.by_cleanup.get(&cleanup.0) {
            Some(pad) => *pad,
            None => {
                let pad = self.pad(l, cleanup.1);
                self.by_cleanup.insert(cleanup.0, pad);
                pad
            }
        };
        for call in calls {
            l.give_pad(call, pad);
        }
    }

    /// A new pad: `landingpad cleanup`, the exception into the slot, then
    /// on to `cleanup`. Where the builder was is kept.
    fn pad(&self, l: &mut Lowerer<'ctx>, cleanup: BasicBlock<'ctx>) -> usize {
        let back = l.builder.get_insert_block().expect(POSITIONED);
        let function = l.function.expect("a body is being compiled");
        let entry = l.context.append_basic_block(function, "unwind");
        l.builder.position_at_end(entry);
        let personality = l.personality();
        let caught = (l.builder)
            .build_landing_pad(l.caught(), personality, &[], true, "caught")
            .expect(POSITIONED);
        l.builder.build_store(self.slot, caught).expect(POSITIONED);
        (l.builder)
            .build_unconditional_branch(cleanup)
            .expect(POSITIONED);
        function.set_personality_function(personality);
        l.builder.position_at_end(back);
        l.pads.blocks.push(entry);
        l.pads.blocks.len() - 1
    }

    /// `resume` with the exception the pad kept.
    pub(super) fn resume(&self, l: &Lowerer<'ctx>) {
        let caught = (l.builder)
            .build_load(l.caught(), self.slot, "caught")
            .expect(POSITIONED);
        l.builder.build_resume(caught).expect(POSITIONED);
    }
}

/// Where the builder is: what was emitted before a statement.
pub(super) struct Mark<'ctx> {
    block: BasicBlock<'ctx>,
    after: Option<InstructionValue<'ctx>>,
    last: Option<BasicBlock<'ctx>>,
}

/// The builder's place now.
pub(super) fn mark<'ctx>(l: &Lowerer<'ctx>) -> Mark<'ctx> {
    let block = l.builder.get_insert_block().expect(POSITIONED);
    let function = l.function.expect("a body is being compiled");
    Mark {
        block,
        after: block.get_last_instruction(),
        last: function.get_last_basic_block(),
    }
}

/// The calls emitted since `mark` that a panic may unwind out of and that
/// have no pad yet: those after it in its block, and in every block made
/// since, which come after every block made before.
pub(super) fn calls_since<'ctx>(
    l: &Lowerer<'ctx>,
    mark: &Mark<'ctx>,
) -> Vec<InstructionValue<'ctx>> {
    let kind = l.context.get_kind_id(PAD_KIND);
    let first = match mark.after {
        Some(i) => i.get_next_instruction(),
        None => mark.block.get_first_instruction(),
    };
    let mut found: Vec<_> = std::iter::successors(first, |i| i.get_next_instruction()).collect();
    let mut next = mark.last.and_then(|b| b.get_next_basic_block());
    while let Some(b) = next {
        found.extend(b.get_instructions());
        next = b.get_next_basic_block();
    }
    found
        .into_iter()
        .filter(|i| i.get_opcode() == InstructionOpcode::Call)
        .filter(|i| i.get_metadata(kind).is_none() && unwinds(*i))
        .collect()
}
