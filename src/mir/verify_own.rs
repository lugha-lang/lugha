//! The ownership rule: every owned local (a counted local other than a
//! parameter) is let go of, by a `release` or a `move`, exactly once on
//! every path, and never read after; at `return` only `_0` still holds a
//! value. Every path into a block agrees on what is held. A `mut`
//! parameter is lent: it holds its caller's value on entry, may let it go
//! and take another, and holds one again at `return` and `resume`.

use super::reads::place_reads;
use super::unwind::{may_panic, terminator_may_panic};
use super::verify::Invalid;
use super::{BlockId, Body, Local, Operand, Rvalue, Statement, Terminator};

/// Checks the ownership rule on `body`.
///
/// # Errors
///
/// The first place it is broken.
pub(super) fn owned_once(body: &Body) -> Result<(), Invalid> {
    let mut entry: Vec<Option<Vec<bool>>> = vec![None; body.blocks.len()];
    let mut start = vec![false; body.locals.len()];
    for held in body.mutable.iter().chain(&body.owned) {
        start[held.0 as usize] = true;
    }
    entry[0] = Some(start);
    // Breadth first, so the paths into a block are usually all seen before
    // anything past it: a mismatch is reported where the paths meet.
    let mut work = std::collections::VecDeque::from([0usize]);
    while let Some(b) = work.pop_front() {
        let mut held = entry[b].clone().expect("a block is worked on once reached");
        let mut rule = Rule {
            body,
            block: BlockId(b as u32),
            held: &mut held,
            at_panic: None,
        };
        rule.block(b)?;
        let at_panic = rule.at_panic.take();
        let block = &body.blocks[b];
        let unwinding = match (block.unwind, at_panic) {
            (Some(u), Some(state)) => Some((u, state)),
            // A lent parameter goes back to its caller, unwinding or not.
            (None, Some(state)) if (0..state.len()).any(|i| state[i] && !lent(body, i)) => {
                let i = (0..state.len())
                    .find(|&i| state[i] && !lent(body, i))
                    .expect("checked above");
                return Err(Invalid::Ownership {
                    block: BlockId(b as u32),
                    local: Local(i as u32),
                    problem: "held where a panic may start, with no unwind block",
                });
            }
            _ => None,
        };
        let edges = block
            .terminator
            .successors()
            .into_iter()
            .map(|n| (n, held.clone()))
            .chain(unwinding);
        for (next, state) in edges {
            let n = next.0 as usize;
            match &entry[n] {
                None => {
                    entry[n] = Some(state);
                    work.push_back(n);
                }
                Some(before) if *before != state => {
                    let i = (0..state.len())
                        .find(|&i| before[i] != state[i])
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

/// Whether local `i` is one of `body`'s `mut` parameters.
fn lent(body: &Body, i: usize) -> bool {
    body.mutable.contains(&Local(i as u32))
}

/// Walking one block: which owned locals hold a value.
struct Rule<'a, 'h> {
    body: &'a Body,
    block: BlockId,
    held: &'h mut Vec<bool>,
    /// What is held at the block's first place that can panic, which
    /// every other such place must match.
    at_panic: Option<Vec<bool>>,
}

impl Rule<'_, '_> {
    fn block(&mut self, b: usize) -> Result<(), Invalid> {
        let block = &self.body.blocks[b];
        for statement in &block.statements {
            if may_panic(statement) {
                self.may_panic()?;
            }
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
                // Its part's new holder is the copy already made of it.
                Statement::ReleaseExcept(local, place) => {
                    self.read_all(place_reads(place))?;
                    self.let_go(*local, "released")?;
                }
                Statement::Release(place) | Statement::Clear(place, _) => {
                    self.read_all(place_reads(place))?
                }
                Statement::Push(place, value, _) | Statement::Set(place, value) => {
                    self.operand(value)?;
                    self.read_all(place_reads(place))?;
                }
                Statement::Swap(a, b) => self.read_all(place_reads(a).chain(place_reads(b)))?,
            }
        }
        // What a call hands over is the callee's before it can panic.
        for local in super::unwind::handed(&block.terminator) {
            self.let_go(local, "moved")?;
        }
        if terminator_may_panic(&block.terminator) {
            self.may_panic()?;
        }
        match &block.terminator {
            Terminator::Branch { cond, .. } => self.operand(cond)?,
            Terminator::Panic(message) => self.operand(message)?,
            Terminator::Resume => {
                if let Some(i) = (0..self.held.len()).find(|&i| self.held[i] && !lent(self.body, i))
                {
                    return Err(self.broken(Local(i as u32), "still held at `resume`"));
                }
                self.lent_given_back()?;
            }
            Terminator::Call {
                args,
                dest,
                mutable,
                callee,
                ..
            } => {
                if let super::Callee::Value(place) = callee {
                    self.read_all(place_reads(place))?;
                }
                let own = matches!(callee, super::Callee::Own { .. });
                for (i, arg) in args.iter().enumerate() {
                    if mutable.contains(&(i as u32)) && !matches!(arg, Operand::Place(_)) {
                        return Err(self.broken(*dest, "a `mut` argument that isn't a place"));
                    }
                    // Handed over above.
                    if !(own && matches!(arg, Operand::Move(_))) {
                        self.operand(arg)?;
                    }
                }
                self.fill(*dest)?;
            }
            Terminator::SwitchVariant { place, .. } => self.read_all(place_reads(place))?,
            Terminator::Return => {
                self.lent_given_back()?;
                for i in 1..self.held.len() {
                    if self.held[i] && !lent(self.body, i) {
                        return Err(self.broken(Local(i as u32), "still held at `return`"));
                    }
                }
                if self.owned(Local(0)) && !self.held[0] {
                    return Err(self.broken(Local(0), "returned without a value"));
                }
            }
            Terminator::Goto(_)
            | Terminator::Unreachable
            | Terminator::Tick { .. }
            | Terminator::Catch { .. } => {}
        }
        Ok(())
    }

    /// A place that can panic: it must hold what the block's others do.
    fn may_panic(&mut self) -> Result<(), Invalid> {
        match &self.at_panic {
            None => self.at_panic = Some(self.held.clone()),
            Some(first) if first != self.held => {
                let i = (0..first.len())
                    .find(|&i| first[i] != self.held[i])
                    .expect("two states that differ differ somewhere");
                return Err(self.broken(
                    Local(i as u32),
                    "held at one place in the block that can panic but not another",
                ));
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// Whether the rule follows what `local` holds: an owned local, or a
    /// lent parameter.
    fn owned(&self, local: Local) -> bool {
        let i = local.0 as usize;
        self.body.owns(local) || (self.body.locals[i].counted && lent(self.body, i))
    }

    /// Whether `local` borrows: a counted parameter neither lent nor taken
    /// over, or a borrowing binding.
    fn borrowed(&self, local: Local) -> bool {
        let i = local.0 as usize;
        let decl = &self.body.locals[i];
        decl.counted
            && !self.owned(local)
            && (decl.borrows.is_some() || (i >= 1 && i <= self.body.params as usize))
    }

    /// At an exit, each lent parameter must hold a value for its caller.
    fn lent_given_back(&self) -> Result<(), Invalid> {
        match self
            .body
            .mutable
            .iter()
            .find(|l| self.owned(**l) && !self.held[l.0 as usize])
        {
            Some(l) => Err(self.broken(*l, "a `mut` parameter left holding nothing")),
            None => Ok(()),
        }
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
            Rvalue::Use(a)
            | Rvalue::Unary(_, _, a, _)
            | Rvalue::Cast(a, _)
            | Rvalue::Text(a, _)
            | Rvalue::Debug(a, ..)
            | Rvalue::ParseInt(a)
            | Rvalue::ParseFloat(a)
            | Rvalue::FromUtf8(a)
            | Rvalue::Box(a, _)
            | Rvalue::Upcast(a, _)
            | Rvalue::Holds(a, _)
            | Rvalue::Bytes(a)
            | Rvalue::FromBytes(a)
            | Rvalue::CharOf(a)
            | Rvalue::Address(a)
            | Rvalue::ViewArray(a)
            | Rvalue::ToFloat(a, _)
            | Rvalue::RefNew(a, _)
            | Rvalue::RefGet(a)
            | Rvalue::Format(a, ..)
            | Rvalue::WeakNew(a)
            | Rvalue::WeakGet(a) => self.operand(a),
            Rvalue::Slice(a, b, c, _) => {
                self.operand(a)?;
                self.operand(b)?;
                self.operand(c)
            }
            Rvalue::Pop(place, _, _) => self.read_all(place_reads(place)),
            Rvalue::Binary(_, _, a, b, _)
            | Rvalue::Repeat(a, b, _)
            | Rvalue::Concat(a, b)
            | Rvalue::HashChunk(a, b)
            | Rvalue::ViewOf(a, b, _)
            | Rvalue::CopyFrom(a, b, ..)
            | Rvalue::Same(a, b) => {
                self.operand(a)?;
                self.operand(b)
            }
            Rvalue::Aggregate(_, operands) | Rvalue::Number(_, _, operands, _) => {
                operands.iter().try_for_each(|o| self.operand(o))
            }
            Rvalue::Closure(_, env) => self.operand(env),
            Rvalue::Len(place) => self.read_all(place_reads(place)),
            Rvalue::Global(_) | Rvalue::Included(_) | Rvalue::HashKey(_) => Ok(()),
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
