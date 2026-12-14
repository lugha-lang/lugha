//! The MIR's own rules, checked after lowering: every block a jump names
//! exists and is reachable from `bb0`, and every local is assigned on
//! every path before it is read. A block always ends in exactly one
//! terminator by its type.

use std::collections::HashSet;

use super::{BlockId, Body, Local, Operand, Place, Projection, Rvalue, Statement, Terminator};

/// A broken rule, with the block it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// A jump to a block that doesn't exist.
    NoSuchBlock { from: BlockId, to: BlockId },
    /// A block nothing reaches from `bb0`.
    Unreachable(BlockId),
    /// A local read on some path before anything assigned it.
    ReadBeforeAssigned { block: BlockId, local: Local },
    /// A local that isn't declared.
    NoSuchLocal { block: BlockId, local: Local },
}

/// Checks `body` against the MIR's rules.
///
/// # Errors
///
/// The first rule `body` breaks.
pub fn verify(body: &Body) -> Result<(), Invalid> {
    let count = body.blocks.len();
    for (i, block) in body.blocks.iter().enumerate() {
        for to in block.terminator.successors() {
            if to.0 as usize >= count {
                return Err(Invalid::NoSuchBlock {
                    from: BlockId(i as u32),
                    to,
                });
            }
        }
    }
    let reached = reachable(body);
    if let Some(i) = (0..count).find(|i| !reached[*i]) {
        return Err(Invalid::Unreachable(BlockId(i as u32)));
    }
    assigned_before_read(body)
}

/// Which blocks control reaches from `bb0`.
fn reachable(body: &Body) -> Vec<bool> {
    let mut reached = vec![false; body.blocks.len()];
    let mut work = vec![0usize];
    while let Some(b) = work.pop() {
        if b >= reached.len() || reached[b] {
            continue;
        }
        reached[b] = true;
        work.extend(
            body.blocks[b]
                .terminator
                .successors()
                .iter()
                .map(|s| s.0 as usize),
        );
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
            for Statement::Assign(place, _) in &block.statements {
                have.insert(place.local);
            }
            if let Terminator::Call { dest, .. } = &block.terminator {
                have.insert(*dest);
            }
            for next in block.terminator.successors() {
                let next = next.0 as usize;
                if next == 0 {
                    continue;
                }
                let meet: HashSet<Local> = entry[next].intersection(&have).copied().collect();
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
        for Statement::Assign(place, rvalue) in &block.statements {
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
            Terminator::Call { args, .. } => args
                .iter()
                .flat_map(locals)
                .try_for_each(|l| check(&have, l))?,
            Terminator::SwitchVariant { place, .. } => {
                place_reads(place).try_for_each(|l| check(&have, l))?
            }
            Terminator::Return => check(&have, Local(0))?,
            Terminator::Goto(_) | Terminator::Unreachable => {}
        }
    }
    Ok(())
}

/// The locals an rvalue reads.
fn reads(rvalue: &Rvalue) -> Vec<Local> {
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, _, a) | Rvalue::Cast(a, _) | Rvalue::Text(a, _) => {
            locals(a).collect()
        }
        Rvalue::Binary(_, _, a, b) | Rvalue::Repeat(a, b) | Rvalue::Concat(a, b) => {
            locals(a).chain(locals(b)).collect()
        }
        Rvalue::Aggregate(_, ops) => ops.iter().flat_map(locals).collect(),
        Rvalue::Len(place) => place_reads(place).collect(),
    }
}

/// The locals an operand reads.
fn locals(operand: &Operand) -> Box<dyn Iterator<Item = Local> + '_> {
    match operand {
        Operand::Place(place) => Box::new(place_reads(place)),
        Operand::Const(_) => Box::new(std::iter::empty()),
    }
}

/// The locals reading a place reads: its own, and each index's.
fn place_reads(place: &Place) -> impl Iterator<Item = Local> + '_ {
    std::iter::once(place.local).chain(place.projection.iter().filter_map(|p| match p {
        Projection::Index(l) => Some(*l),
        Projection::Field { .. } | Projection::Payload { .. } => None,
    }))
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
                    name: None
                };
                locals
            ],
            blocks,
            frame_bytes: 0,
        }
    }

    fn block(statements: Vec<Statement>, terminator: Terminator) -> Block {
        Block {
            statements,
            terminator,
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
                crate::mir::print(std::slice::from_ref(&b))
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
}
