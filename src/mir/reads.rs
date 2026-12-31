//! Which locals each statement, rvalue, operand, place and terminator
//! reads, and which it assigns whole: what liveness, counting, cleanup and
//! the verifiers all walk.

use super::{Local, Operand, Place, Projection, Rvalue, Statement, Terminator};

/// The local a statement assigns whole, if any.
pub(super) fn defined(statement: &Statement) -> Option<Local> {
    match statement {
        Statement::Assign(place, _) if place.projection.is_empty() => Some(place.local),
        _ => None,
    }
}

/// Every local a statement reads, once per mention.
pub(super) fn statement_reads(statement: &Statement) -> Vec<Local> {
    match statement {
        Statement::Assign(place, rvalue) => {
            let mut reads = rvalue_reads(rvalue);
            // Writing into part of a local reads the rest of it.
            if !place.projection.is_empty() {
                reads.extend(place_reads(place));
            }
            reads
        }
        Statement::Retain(place)
        | Statement::Release(place)
        | Statement::ReleaseExcept(_, place)
        | Statement::Clear(place, _) => place_reads(place).collect(),
        Statement::Push(place, value, _) | Statement::Set(place, value) => {
            operand_reads(value).chain(place_reads(place)).collect()
        }
        Statement::Swap(a, b) => place_reads(a).chain(place_reads(b)).collect(),
    }
}

/// Every local an rvalue reads, once per mention.
pub(super) fn rvalue_reads(rvalue: &Rvalue) -> Vec<Local> {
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
        | Rvalue::WeakGet(a) => operand_reads(a).collect(),
        Rvalue::Slice(a, b, c, _) => operand_reads(a)
            .chain(operand_reads(b))
            .chain(operand_reads(c))
            .collect(),
        Rvalue::Pop(place, _, _) => place_reads(place).collect(),
        Rvalue::Binary(_, _, a, b, _)
        | Rvalue::Repeat(a, b, _)
        | Rvalue::Concat(a, b)
        | Rvalue::HashChunk(a, b)
        | Rvalue::ViewOf(a, b, _)
        | Rvalue::CopyFrom(a, b, ..)
        | Rvalue::Same(a, b) => operand_reads(a).chain(operand_reads(b)).collect(),
        Rvalue::Aggregate(_, operands) | Rvalue::Number(_, _, operands, _) => {
            operands.iter().flat_map(operand_reads).collect()
        }
        Rvalue::Closure(_, env) => operand_reads(env).collect(),
        Rvalue::Len(place) => place_reads(place).collect(),
        Rvalue::Global(_) | Rvalue::Included(_) | Rvalue::HashKey(_) => Vec::new(),
    }
}

/// The locals an operand reads.
pub(super) fn operand_reads(operand: &Operand) -> Box<dyn Iterator<Item = Local> + '_> {
    match operand {
        Operand::Place(place) => Box::new(place_reads(place)),
        Operand::Move(local) => Box::new(std::iter::once(*local)),
        Operand::Const(_) => Box::new(std::iter::empty()),
    }
}

/// A place's local, then the locals its indexes read.
pub(super) fn place_reads(place: &Place) -> impl Iterator<Item = Local> + '_ {
    std::iter::once(place.local).chain(index_reads(place))
}

/// The locals a place's indexes read.
fn index_reads(place: &Place) -> impl Iterator<Item = Local> + '_ {
    place.projection.iter().filter_map(|step| match step {
        Projection::Index(at, ..) => Some(*at),
        _ => None,
    })
}

/// The locals a terminator reads.
pub(super) fn terminator_reads(terminator: &Terminator) -> Box<dyn Iterator<Item = Local> + '_> {
    match terminator {
        Terminator::Branch { cond, .. } => operand_reads(cond),
        Terminator::Call { args, callee, .. } => {
            let value = match callee {
                super::Callee::Value(place) => Some(place),
                _ => None,
            };
            Box::new(
                value
                    .into_iter()
                    .flat_map(place_reads)
                    .chain(args.iter().flat_map(operand_reads)),
            )
        }
        Terminator::SwitchVariant { place, .. } => Box::new(place_reads(place)),
        Terminator::Return => Box::new(std::iter::once(Local(0))),
        Terminator::Panic(message) => operand_reads(message),
        Terminator::Catch { scope, .. } => Box::new(std::iter::once(*scope)),
        Terminator::Goto(_)
        | Terminator::Unreachable
        | Terminator::Resume
        | Terminator::Tick { .. } => Box::new(std::iter::empty()),
    }
}

/// The operands an rvalue reads, in order; `Len` and `Pop` read a place
/// instead and give none.
pub(super) fn rvalue_operands(rvalue: &Rvalue) -> Vec<&Operand> {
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
        | Rvalue::WeakGet(a)
        | Rvalue::Closure(_, a) => vec![a],
        Rvalue::Slice(a, b, c, _) => vec![a, b, c],
        Rvalue::Binary(_, _, a, b, _)
        | Rvalue::Repeat(a, b, _)
        | Rvalue::Concat(a, b)
        | Rvalue::HashChunk(a, b)
        | Rvalue::ViewOf(a, b, _)
        | Rvalue::CopyFrom(a, b, ..)
        | Rvalue::Same(a, b) => vec![a, b],
        Rvalue::Aggregate(_, operands) | Rvalue::Number(_, _, operands, _) => {
            operands.iter().collect()
        }
        Rvalue::Pop(..)
        | Rvalue::Len(_)
        | Rvalue::Global(_)
        | Rvalue::Included(_)
        | Rvalue::HashKey(_) => Vec::new(),
    }
}
