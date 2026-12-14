//! The ownership rule: every owned local (a counted local other than a
//! parameter) is let go of, by a `release` or a `move`, exactly once on
//! every path, and never read after; at `return` only `_0` still holds a
//! value. Every path into a block agrees on what is held.

use super::count::place_reads;
use super::verify::Invalid;
use super::{BlockId, Body, Local, Operand, Rvalue, Statement, Terminator};

/// Checks the ownership rule on `body`.
///
/// # Errors
///
/// The first place it is broken.
pub(super) fn owned_once(body: &Body) -> Result<(), Invalid> {
    let mut entry: Vec<Option<Vec<bool>>> = vec![None; body.blocks.len()];
    entry[0] = Some(vec![false; body.locals.len()]);
    // Breadth first, so the paths into a block are usually all seen before
    // anything past it: a mismatch is reported where the paths meet.
    let mut work = std::collections::VecDeque::from([0usize]);
    while let Some(b) = work.pop_front() {
        let mut held = entry[b].clone().expect("a block is worked on once reached");
        let mut rule = Rule {
            body,
            block: BlockId(b as u32),
            held: &mut held,
        };
        rule.block(b)?;
        for next in body.blocks[b].terminator.successors() {
            let n = next.0 as usize;
            match &entry[n] {
                None => {
                    entry[n] = Some(held.clone());
                    work.push_back(n);
                }
                Some(before) if *before != held => {
                    let i = (0..held.len())
                        .find(|&i| before[i] != held[i])
                        .expect("two states that differ differ somewhere");
                    return Err(Invalid::Ownership {
                        block: next,
                        local: Local(i as u32),
                        problem: "held on one path into the block but not another",
                    });
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// Walking one block: which owned locals hold a value.
struct Rule<'a, 'h> {
    body: &'a Body,
    block: BlockId,
    held: &'h mut Vec<bool>,
}

impl Rule<'_, '_> {
    fn block(&mut self, b: usize) -> Result<(), Invalid> {
        let block = &self.body.blocks[b];
        for statement in &block.statements {
            match statement {
                Statement::Assign(place, rvalue) => {
                    self.rvalue(rvalue)?;
                    if place.projection.is_empty() {
                        self.fill(place.local)?;
                    } else {
                        self.read_all(place_reads(place))?;
                    }
                }
                Statement::Retain(place) => self.read_all(place_reads(place))?,
                Statement::Release(place) if place.projection.is_empty() => {
                    self.let_go(place.local, "released")?;
                }
                Statement::Release(place) => self.read_all(place_reads(place))?,
            }
        }
        match &block.terminator {
            Terminator::Branch { cond, .. } => self.operand(cond)?,
            Terminator::Call { args, dest, .. } => {
                for arg in args {
                    self.operand(arg)?;
                }
                self.fill(*dest)?;
            }
            Terminator::SwitchVariant { place, .. } => self.read_all(place_reads(place))?,
            Terminator::Return => {
                for i in 1..self.held.len() {
                    if self.held[i] {
                        return Err(self.broken(Local(i as u32), "still held at `return`"));
                    }
                }
                if self.owned(Local(0)) && !self.held[0] {
                    return Err(self.broken(Local(0), "returned without a value"));
                }
            }
            Terminator::Goto(_) | Terminator::Unreachable => {}
        }
        Ok(())
    }

    /// Whether `local` owns what it holds.
    fn owned(&self, local: Local) -> bool {
        self.body.locals[local.0 as usize].counted && (local.0 == 0 || local.0 > self.body.params)
    }

    /// Whether `local` is a counted parameter, which borrows.
    fn borrowed(&self, local: Local) -> bool {
        self.body.locals[local.0 as usize].counted && local.0 >= 1 && local.0 <= self.body.params
    }

    fn broken(&self, local: Local, problem: &'static str) -> Invalid {
        Invalid::Ownership {
            block: self.block,
            local,
            problem,
        }
    }

    /// Every operand of `rvalue`, a move letting its local go.
    fn rvalue(&mut self, rvalue: &Rvalue) -> Result<(), Invalid> {
        match rvalue {
            Rvalue::Use(a) | Rvalue::Unary(_, _, a) | Rvalue::Cast(a, _) | Rvalue::Text(a, _) => {
                self.operand(a)
            }
            Rvalue::Binary(_, _, a, b) | Rvalue::Repeat(a, b) | Rvalue::Concat(a, b) => {
                self.operand(a)?;
                self.operand(b)
            }
            Rvalue::Aggregate(_, operands) => operands.iter().try_for_each(|o| self.operand(o)),
            Rvalue::Len(place) => self.read_all(place_reads(place)),
        }
    }

    fn operand(&mut self, operand: &Operand) -> Result<(), Invalid> {
        match operand {
            Operand::Place(place) => self.read_all(place_reads(place)),
            Operand::Move(local) => self.let_go(*local, "moved"),
            Operand::Const(_) => Ok(()),
        }
    }

    /// Reading each local: an owned one must still hold its value.
    fn read_all(&self, locals: impl Iterator<Item = Local>) -> Result<(), Invalid> {
        for local in locals {
            if self.owned(local) && !self.held[local.0 as usize] {
                return Err(self.broken(local, "read when it holds nothing"));
            }
        }
        Ok(())
    }

    /// `local` gets a value: an owned one must hold nothing before.
    fn fill(&mut self, local: Local) -> Result<(), Invalid> {
        if self.owned(local) {
            if self.held[local.0 as usize] {
                return Err(self.broken(local, "assigned while it still holds a value"));
            }
            self.held[local.0 as usize] = true;
        }
        Ok(())
    }

    /// `local` lets its value go, by a release or a move.
    fn let_go(&mut self, local: Local, how: &'static str) -> Result<(), Invalid> {
        if self.borrowed(local) {
            return Err(self.broken(local, "a borrowed parameter let go of"));
        }
        if self.owned(local) {
            if !self.held[local.0 as usize] {
                let problem = match how {
                    "moved" => "moved when it holds nothing",
                    _ => "released when it holds nothing",
                };
                return Err(self.broken(local, problem));
            }
            self.held[local.0 as usize] = false;
        }
        Ok(())
    }
}
