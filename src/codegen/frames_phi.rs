//! Slots joined by a `phi`. After `-O2`, LLVM merges the arms' tails into
//! one block that picks among the arms' slots through a `phi` of their
//! addresses (or one `phi` per field, once SROA has split it), so each
//! slot's address escapes and none could be shared. Here such slots are
//! merged with each other first, when that is safe: the `phi`s then pick
//! one slot whatever the path, and are replaced by it.

use inkwell::basic_block::BasicBlock;
use inkwell::values::{
    BasicValue, FunctionValue, InstructionOpcode, InstructionValue, PhiValue, PointerValue,
};

use super::{Graph, Taken, uses_of};

/// Rewrites, in `function`, each `phi` picking one element address from
/// each of several slots (`-O2` splitting a `phi` of slots by field) as
/// that element of a `phi` of the slots, which [`merge_phi_groups`] can
/// then merge. One `phi` of slots serves every field picked along the
/// same edges.
pub(super) fn lift_offsets(function: FunctionValue<'_>) {
    let Some(entry) = function.get_first_basic_block() else {
        return;
    };
    let builder = function.get_type().get_context().create_builder();
    let mut lifted: Vec<(Vec<(BasicBlock, InstructionValue)>, PhiValue)> = Vec::new();
    let phis: Vec<InstructionValue> = function
        .get_basic_blocks()
        .into_iter()
        .flat_map(|b| b.get_instructions().collect::<Vec<_>>())
        .filter(|i| i.get_opcode() == InstructionOpcode::Phi)
        .collect();
    for phi in phis {
        let Some((picks, first)) = element_picks(phi, entry) else {
            continue;
        };
        let Some(block) = phi.get_parent() else {
            continue;
        };
        // Each pick as a pointer, before anything is built: a half-built
        // `phi` would leave the function invalid.
        let Some(pointers) = picks
            .iter()
            .map(|(from, slot)| {
                let slot: Option<PointerValue> = (*slot).try_into().ok();
                slot.map(|s| (s, *from))
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let slots = match lifted
            .iter()
            .find(|(p, s)| *p == picks && s.as_instruction().get_parent() == Some(block))
        {
            Some((_, slots)) => *slots,
            None => {
                let Some(head) = block.get_first_instruction() else {
                    continue;
                };
                builder.position_before(&head);
                let ty = first.get_type().into_pointer_type();
                let Ok(slots) = builder.build_phi(ty, "slots") else {
                    continue;
                };
                for (slot, from) in &pointers {
                    slots.add_incoming(&[(slot, *from)]);
                }
                lifted.push((picks, slots));
                slots
            }
        };
        // After the block's `phi`s and landing pad, as LLVM requires.
        let mut at = block.get_first_instruction();
        while let Some(i) = at.filter(|i| {
            matches!(
                i.get_opcode(),
                InstructionOpcode::Phi | InstructionOpcode::LandingPad
            )
        }) {
            at = i.get_next_instruction();
        }
        let Some(at) = at else { continue };
        let element = first.explicit_clone();
        element.set_operand(0, slots.as_basic_value());
        builder.position_before(&at);
        builder.insert_instruction(&element, None);
        phi.replace_all_uses_with(&element);
        phi.erase_from_basic_block();
    }
}

/// For a `phi` whose every incoming value is the same constant element of
/// an entry-block slot: each edge with its slot, and one such element.
fn element_picks<'ctx>(
    phi: InstructionValue<'ctx>,
    entry: BasicBlock<'ctx>,
) -> Option<(
    Vec<(BasicBlock<'ctx>, InstructionValue<'ctx>)>,
    InstructionValue<'ctx>,
)> {
    let picks = PhiValue::try_from(phi).ok()?;
    let mut out = Vec::new();
    let mut first: Option<InstructionValue> = None;
    for i in 0..picks.count_incoming() {
        let (value, from) = picks.get_incoming(i)?;
        let gep = value
            .as_instruction_value()
            .filter(|g| g.get_opcode() == InstructionOpcode::GetElementPtr)
            .filter(|g| g.get_num_operands() == 2)?;
        let slot = gep
            .get_operand(0)?
            .value()?
            .as_instruction_value()
            .filter(|s| s.get_opcode() == InstructionOpcode::Alloca)
            .filter(|s| s.get_parent() == Some(entry))?;
        let offset = gep.get_operand(1)?.value()?;
        if !offset.is_const() {
            return None;
        }
        if let Some(f) = first {
            let same_offset = f.get_operand(1)?.value()? == offset;
            let same_type =
                f.get_gep_source_element_type().ok()? == gep.get_gep_source_element_type().ok()?;
            if !same_offset || !same_type {
                return None;
            }
        }
        first.get_or_insert(gep);
        out.push((from, slot));
    }
    Some((out, first?))
}

/// Merges, in `function`, the slots each `phi` of slot addresses picks
/// from, and replaces the `phi` by the merged slot.
pub(super) fn merge_phi_groups(function: FunctionValue<'_>, graph: &Graph<'_>) {
    let phis: Vec<InstructionValue> = function
        .get_basic_blocks()
        .into_iter()
        .flat_map(|b| b.get_instructions().collect::<Vec<_>>())
        .filter(|i| i.get_opcode() == InstructionOpcode::Phi)
        .collect();
    let mut gone: Vec<InstructionValue> = Vec::new();
    for phi in phis.iter().copied() {
        if gone.contains(&phi) {
            continue;
        }
        // A group that can't be merged keeps each of its slots apart, as
        // escaped; nothing has been changed when `merge` gives up.
        merge(phi, graph, &phis, &mut gone);
    }
}

/// Merges the slots `phi` picks from when nothing can tell them apart: each
/// slot's own live blocks — from its uses, and the block the `phi` takes it
/// from — meet no other's, nor the blocks from the `phi` to its last use.
/// Then a value one slot held when the `phi` picked it is still there, the
/// others never written on that path. `None` when anything doesn't qualify.
fn merge<'ctx>(
    phi: InstructionValue<'ctx>,
    graph: &Graph<'ctx>,
    phis: &[InstructionValue<'ctx>],
    gone: &mut Vec<InstructionValue<'ctx>>,
) -> Option<()> {
    let entry = phi.get_parent()?.get_parent()?.get_first_basic_block()?;
    let incoming = |p: InstructionValue<'ctx>| -> Option<Vec<(InstructionValue<'ctx>, usize)>> {
        let picks = PhiValue::try_from(p).ok()?;
        (0..picks.count_incoming())
            .map(|i| {
                let (value, from) = picks.get_incoming(i)?;
                Some((value.as_instruction_value()?, graph.index[&from]))
            })
            .collect()
    };
    let is_slot = |v: InstructionValue<'ctx>| {
        v.get_opcode() == InstructionOpcode::Alloca && v.get_parent() == Some(entry)
    };
    // The group: `phi`, and every other `phi` picking only among the same
    // slots and the group's `phi`s, which all become one slot together.
    let mut group = vec![phi];
    let mut slots: Vec<InstructionValue> = Vec::new();
    for (v, _) in incoming(phi)? {
        if v == phi {
            continue;
        }
        if !is_slot(v) {
            return None;
        }
        if !slots.contains(&v) {
            slots.push(v);
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for q in phis.iter().copied() {
            if group.contains(&q) || gone.contains(&q) {
                continue;
            }
            let Some(ins) = incoming(q) else { continue };
            let touches = ins
                .iter()
                .any(|(v, _)| slots.contains(v) || group.contains(v));
            let within = ins
                .iter()
                .all(|(v, _)| *v == q || slots.contains(v) || group.contains(v));
            if touches && within {
                group.push(q);
                changed = true;
            }
        }
    }
    let ty = slots.first()?.get_allocated_type().ok()?;
    if slots
        .iter()
        .any(|s| s.get_allocated_type().ok() != Some(ty))
    {
        return None;
    }
    // Each slot's places, other than through the group, and the end of
    // each block a group `phi` takes it from.
    let mut members: Vec<(InstructionValue, Vec<(usize, u32)>)> = Vec::new();
    for slot in &slots {
        members.push((*slot, uses_of(*slot, graph, &group)?));
    }
    let mut read: Vec<(usize, u32)> = Vec::new();
    for q in &group {
        for (v, from) in incoming(*q)? {
            if let Some((_, uses)) = members.iter_mut().find(|(s, _)| *s == v) {
                uses.push((from, graph.len[from]));
            }
        }
        read.extend(uses_of(*q, graph, &group)?);
        read.push((graph.index[&q.get_parent()?], 0));
    }
    let mut taken = Taken::default();
    taken.add(graph.ranges(&read));
    for (_, uses) in &members {
        let ranges = graph.ranges(uses);
        if taken.meets(&ranges) {
            return None;
        }
        taken.add(ranges);
    }
    let (into, _) = *members.first()?;
    for (slot, _) in &members[1..] {
        let align = slot.get_alignment().unwrap_or(0);
        if align > into.get_alignment().unwrap_or(0) {
            into.set_alignment(align)
                .expect("an alloca has an alignment");
        }
        slot.replace_all_uses_with(&into);
        slot.erase_from_basic_block();
    }
    for q in group {
        q.replace_all_uses_with(&into);
        q.erase_from_basic_block();
        gone.push(q);
    }
    Some(())
}

#[cfg(test)]
#[path = "frames_phi_tests.rs"]
mod tests;
