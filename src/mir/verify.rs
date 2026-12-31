//! The MIR's own rules, checked after lowering: every block a jump names
//! exists and is reachable from `bb0`, a `catch` only by unwinding, and
//! every local is assigned on
//! every path before it is read, and every owned local is let go of
//! exactly once on every path (`verify_own`). A block always ends in
//! exactly one terminator by its type.

use std::collections::HashSet;

use super::reads::{operand_reads as locals, place_reads, rvalue_reads as reads, terminator_reads};
use super::unwind::may_panic;
use super::{Block, BlockId, Body, Local, Statement, Terminator};

/// A broken rule, with the block it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// A jump to a block that doesn't exist.
    NoSuchBlock { from: BlockId, to: BlockId },
    /// A block nothing reaches from `bb0`.
    Unreachable(BlockId),
    /// A `catch` that control reaches other than by unwinding.
    CatchNotUnwinding(BlockId),
    /// A local read on some path before anything assigned it.
    ReadBeforeAssigned { block: BlockId, local: Local },
    /// A local that isn't declared.
    NoSuchLocal { block: BlockId, local: Local },
    /// An owned local let go of other than exactly once on a path: read,
    /// released or moved after it was, released twice, never released,
    /// or released on one path into a block but not another.
    Ownership {
        block: BlockId,
        local: Local,
        problem: &'static str,
    },
    /// A system call the checker doesn't know, or given another number of
    /// operands than it takes.
    System { block: BlockId, name: String },
}

/// Checks `body` against the MIR's rules.
///
/// # Errors
///
/// The first rule `body` breaks.
pub fn verify(body: &Body) -> Result<(), Invalid> {
    let count = body.blocks.len();
    for (i, block) in body.blocks.iter().enumerate() {
        for to in block.successors() {
            if to.0 as usize >= count {
                return Err(Invalid::NoSuchBlock {
                    from: BlockId(i as u32),
                    to,
                });
            }
        }
    }
    let reached = reachable(body, Block::successors);
    if let Some(i) = (0..count).find(|i| !reached[*i]) {
        return Err(Invalid::Unreachable(BlockId(i as u32)));
    }
    let plainly = reachable(body, |b: &Block| b.terminator.successors());
    let catch = |i: &usize| matches!(body.blocks[*i].terminator, Terminator::Catch { .. });
    if let Some(i) = (0..count).find(|i| plainly[*i] && catch(i)) {
        return Err(Invalid::CatchNotUnwinding(BlockId(i as u32)));
    }
    assigned_before_read(body)?;
    super::verify_own::owned_once(body)
}

/// Which blocks control reaches from `bb0`, going on to `next`'s blocks.
fn reachable(body: &Body, next: impl Fn(&Block) -> Vec<BlockId>) -> Vec<bool> {
    let mut reached = vec![false; body.blocks.len()];
    let mut work = vec![0usize];
    while let Some(b) = work.pop() {
        if b >= reached.len() || reached[b] {
            continue;
        }
        reached[b] = true;
        work.extend(next(&body.blocks[b]).iter().map(|s| s.0 as usize));
    }
    reached
}

/// Definite assignment: what is assigned on entry to a block is what
/// every path to it assigned; parameters are assigned at the start.
fn assigned_before_read(body: &Body) -> Result<(), Invalid> {
    let all: HashSet<Local> = (0..body.locals.len() as u32).map(Local).collect();
    let start: HashSet<Local> = (1..=body.params).map(Local).collect();
    // On entry to each block; everything until a path shows otherwise.
    let mut entry: Vec<HashSet<Local>> = vec![all.clone(); body.blocks.len()];
    entry[0] = start;
    let mut changed = true;
    while changed {
        changed = false;
        for (i, block) in body.blocks.iter().enumerate() {
            let mut have = entry[i].clone();
            // A panic leaves with what was assigned at the first place in
            // the block that can panic: every later one has more.
            let mut at_panic = None;
            for statement in &block.statements {
                if at_panic.is_none() && may_panic(statement) {
                    at_panic = Some(have.clone());
                }
                if let Statement::Assign(place, _) = statement {
                    have.insert(place.local);
                }
            }
            let at_panic = at_panic.unwrap_or_else(|| have.clone());
            if let Terminator::Call { dest, .. } = &block.terminator {
                have.insert(*dest);
            }
            let edges = block
                .terminator
                .successors()
                .into_iter()
                .map(|n| (n, &have))
                .chain(block.unwind.map(|u| (u, &at_panic)));
            for (next, have) in edges {
                let next = next.0 as usize;
                if next == 0 {
                    continue;
                }
                let meet: HashSet<Local> = entry[next].intersection(have).copied().collect();
                if meet.len() != entry[next].len() {
                    entry[next] = meet;
                    changed = true;
                }
            }
        }
    }
    for (i, block) in body.blocks.iter().enumerate() {
        let id = BlockId(i as u32);
        let mut have = entry[i].clone();
        let check = |have: &HashSet<Local>, local: Local| {
            if !all.contains(&local) {
                Err(Invalid::NoSuchLocal { block: id, local })
            } else if !have.contains(&local) {
                Err(Invalid::ReadBeforeAssigned { block: id, local })
            } else {
                Ok(())
            }
        };
        for statement in &block.statements {
            let (place, rvalue) = match statement {
                Statement::Assign(place, rvalue) => (place, rvalue),
                Statement::Retain(place)
                | Statement::Release(place)
                | Statement::ReleaseExcept(_, place)
                | Statement::Clear(place, _) => {
                    place_reads(place).try_for_each(|l| check(&have, l))?;
                    continue;
                }
                Statement::Push(place, value, _) | Statement::Set(place, value) => {
                    locals(value)
                        .chain(place_reads(place))
                        .try_for_each(|l| check(&have, l))?;
                    continue;
                }
                Statement::Swap(a, b) => {
                    place_reads(a)
                        .chain(place_reads(b))
                        .try_for_each(|l| check(&have, l))?;
                    continue;
                }
            };
            for read in reads(rvalue) {
                check(&have, read)?;
            }
            // Writing into part of a local reads the rest of it, and the
            // indexes on the way.
            if place.projection.is_empty() {
                if !all.contains(&place.local) {
                    return Err(Invalid::NoSuchLocal {
                        block: id,
                        local: place.local,
                    });
                }
            } else {
                place_reads(place).try_for_each(|l| check(&have, l))?;
            }
            have.insert(place.local);
        }
        match &block.terminator {
            Terminator::Branch { cond, .. } => locals(cond).try_for_each(|l| check(&have, l))?,
            Terminator::Call { callee, args, .. } => {
                if let super::Callee::Runtime(super::Op::Os(name), _) = callee
                    && crate::check::os_signature(name).is_none_or(|(ps, _)| ps.len() != args.len())
                {
                    return Err(Invalid::System {
                        block: id,
                        name: name.clone(),
                    });
                }
                terminator_reads(&block.terminator).try_for_each(|l| check(&have, l))?
            }
            Terminator::SwitchVariant { place, .. } => {
                place_reads(place).try_for_each(|l| check(&have, l))?
            }
            Terminator::Return => check(&have, Local(0))?,
            Terminator::Panic(message) => locals(message).try_for_each(|l| check(&have, l))?,
            Terminator::Catch { scope, .. } => check(&have, *scope)?,
            Terminator::Goto(_)
            | Terminator::Unreachable
            | Terminator::Resume
            | Terminator::Tick { .. } => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Invalid, verify};
    use crate::mir::test_util::bodies;
    use crate::mir::{
        Block, BlockId, Body, Const, IntTy, Local, LocalDecl, Operand, Place, Rvalue, Statement,
        Terminator, Ty,
    };

    const I64: Ty = Ty::Int(IntTy {
        bits: 64,
        signed: true,
    });

    fn body(locals: usize, blocks: Vec<Block>) -> Body {
        Body {
            name: "f".into(),
            params: 1,
            locals: vec![
                LocalDecl {
                    ty: I64,
                    name: None,
                    counted: false,
                    borrows: None,
                };
                locals
            ],
            blocks,
            frame_bytes: 0,
            mutable: Vec::new(),
            owned: Vec::new(),
            env: Vec::new(),
            origin: crate::mir::Origin::Made,
        }
    }

    fn block(statements: Vec<Statement>, terminator: Terminator) -> Block {
        Block {
            statements,
            terminator,
            unwind: None,
        }
    }

    fn set(local: u32, value: i128) -> Statement {
        let ty = IntTy {
            bits: 64,
            signed: true,
        };
        Statement::Assign(
            Place::local(Local(local)),
            Rvalue::Use(Operand::Const(Const::Int(value, ty))),
        )
    }

    #[test]
    fn lowered_programs_pass() {
        let src = "fun f(n: i64): i64 { let mut s = 0; let mut i = 0; \
                   while i < n { if i % 2 == 0 && i > 2 { s += i; } i += 1; } \
                   loop { if s > 3 { break; } s += 1; } s }\n\
                   fun main(console: Console) { console.println(f(10)); }";
        for b in bodies(src) {
            assert_eq!(
                verify(&b),
                Ok(()),
                "{}",
                crate::mir::print(&crate::mir::Program {
                    bodies: vec![b.clone()],
                    tables: Vec::new(),
                })
            );
        }
    }

    #[test]
    fn a_jump_to_a_missing_block_is_rejected() {
        let b = body(
            2,
            vec![block(vec![set(0, 1)], Terminator::Goto(BlockId(7)))],
        );
        assert_eq!(
            verify(&b),
            Err(Invalid::NoSuchBlock {
                from: BlockId(0),
                to: BlockId(7)
            })
        );
    }

    #[test]
    fn an_unreachable_block_is_rejected() {
        let b = body(
            2,
            vec![
                block(vec![set(0, 1)], Terminator::Return),
                block(vec![], Terminator::Return),
            ],
        );
        assert_eq!(verify(&b), Err(Invalid::Unreachable(BlockId(1))));
    }

    #[test]
    fn a_local_assigned_on_one_path_only_is_rejected() {
        // bb0 branches on _1; only bb1 assigns _2, which bb3 reads.
        let read = Statement::Assign(
            Place::local(Local(0)),
            Rvalue::Use(Operand::local(Local(2))),
        );
        let b = body(
            3,
            vec![
                block(
                    vec![],
                    Terminator::Branch {
                        cond: Operand::local(Local(1)),
                        then: BlockId(1),
                        else_: BlockId(2),
                    },
                ),
                block(vec![set(2, 5)], Terminator::Goto(BlockId(3))),
                block(vec![], Terminator::Goto(BlockId(3))),
                block(vec![read], Terminator::Return),
            ],
        );
        assert_eq!(
            verify(&b),
            Err(Invalid::ReadBeforeAssigned {
                block: BlockId(3),
                local: Local(2)
            })
        );
    }

    #[test]
    fn returning_before_the_result_is_set_is_rejected() {
        let b = body(2, vec![block(vec![], Terminator::Return)]);
        assert_eq!(
            verify(&b),
            Err(Invalid::ReadBeforeAssigned {
                block: BlockId(0),
                local: Local(0)
            })
        );
    }

    #[test]
    fn an_unreachable_end_is_accepted() {
        // bb0 branches on _1: bb1 returns, bb2 is the end no value reaches.
        let b = body(
            2,
            vec![
                block(
                    vec![],
                    Terminator::Branch {
                        cond: Operand::local(Local(1)),
                        then: BlockId(1),
                        else_: BlockId(2),
                    },
                ),
                block(vec![set(0, 1)], Terminator::Return),
                block(vec![], Terminator::Unreachable),
            ],
        );
        assert_eq!(verify(&b), Ok(()));
    }

    #[test]
    fn a_catch_reached_without_unwinding_is_rejected() {
        let catch = Terminator::Catch {
            scope: Local(1),
            next: BlockId(1),
        };
        let b = body(
            2,
            vec![
                block(vec![], catch),
                block(vec![set(0, 1)], Terminator::Return),
            ],
        );
        assert_eq!(verify(&b), Err(Invalid::CatchNotUnwinding(BlockId(0))));
    }

    #[test]
    fn a_runtime_call_reading_an_unassigned_local_is_rejected() {
        let call = Terminator::Call {
            callee: crate::mir::Callee::Runtime(crate::mir::Op::Sleep, 0),
            args: vec![Operand::local(Local(2))],
            dest: Local(0),
            next: BlockId(1),
            mutable: Vec::new(),
        };
        let b = body(
            3,
            vec![block(vec![], call), block(vec![], Terminator::Return)],
        );
        assert_eq!(
            verify(&b),
            Err(Invalid::ReadBeforeAssigned {
                block: BlockId(0),
                local: Local(2)
            })
        );
    }

    #[test]
    fn a_dynamic_call_reading_an_unassigned_local_is_rejected() {
        let call = Terminator::Call {
            callee: crate::mir::Callee::Dynamic("area".into(), 0),
            args: vec![Operand::local(Local(2))],
            dest: Local(0),
            next: BlockId(1),
            mutable: Vec::new(),
        };
        let b = body(
            3,
            vec![block(vec![], call), block(vec![], Terminator::Return)],
        );
        assert_eq!(
            verify(&b),
            Err(Invalid::ReadBeforeAssigned {
                block: BlockId(0),
                local: Local(2)
            })
        );
    }

    #[test]
    fn a_slice_reading_an_unassigned_local_is_rejected() {
        let int = IntTy {
            bits: 64,
            signed: true,
        };
        let zero = Operand::Const(Const::Int(0, int));
        let slice = Rvalue::Slice(Operand::local(Local(2)), zero.clone(), zero, 0);
        let b = body(
            3,
            vec![block(
                vec![Statement::Assign(Place::local(Local(0)), slice)],
                Terminator::Return,
            )],
        );
        assert_eq!(
            verify(&b),
            Err(Invalid::ReadBeforeAssigned {
                block: BlockId(0),
                local: Local(2)
            })
        );
    }
}
