//! What compiling from the MIR doesn't cover yet: the first such thing in
//! a program, found before any code is made, so a program is compiled
//! whole or not at all.

use super::types::Types;
use crate::mir::{
    Aggregate, Body, Callee, Const, Op, Operand, Place, Program, Projection, Rvalue, Shape, Shapes,
    Statement, Terminator, Ty,
};

/// The first thing in `program` that isn't compiled from the MIR yet, as
/// the error names it.
pub(super) fn first(program: &Program, types: &Types) -> Option<String> {
    program.iter().find_map(|body| in_body(body, types))
}

fn in_body(body: &Body, types: &Types) -> Option<String> {
    for decl in &body.locals {
        if let Err(what) = types.check(&decl.ty) {
            return Some(what);
        }
    }
    for block in &body.blocks {
        for statement in &block.statements {
            if let Some(gap) = in_statement(statement, types) {
                return Some(gap);
            }
        }
        if let Some(gap) = in_terminator(&block.terminator) {
            return Some(gap);
        }
    }
    None
}

fn in_statement(statement: &Statement, types: &Types) -> Option<String> {
    match statement {
        Statement::Assign(place, rvalue) => written(place).or_else(|| in_rvalue(rvalue, types)),
        Statement::Retain(place) | Statement::Release(place) => in_place(place),
        Statement::ReleaseExcept(_, place) => in_place(place),
        Statement::Push(place, value, _) => written(place).or_else(|| in_operand(value)),
        Statement::Clear(place, _) => written(place),
        Statement::Swap(a, b) => written(a).or_else(|| written(b)),
        Statement::Set(place, value) => in_place(place).or_else(|| in_operand(value)),
    }
}

fn in_rvalue(rvalue: &Rvalue, types: &Types) -> Option<String> {
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, _, a, _) | Rvalue::Cast(a, _) => in_operand(a),
        Rvalue::Binary(_, _, a, b, _) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Aggregate(Aggregate::Struct { .. }, parts) => parts.iter().find_map(in_operand),
        Rvalue::Aggregate(
            Aggregate::Variant { .. } | Aggregate::Array | Aggregate::Union { .. },
            parts,
        ) => parts.iter().find_map(in_operand),
        Rvalue::Global(_) | Rvalue::Included(_) => None,
        Rvalue::Box(a, _) | Rvalue::Holds(a, _) => in_operand(a),
        Rvalue::Number(_, _, args, _) => args.iter().find_map(in_operand),
        Rvalue::Debug(a, ty, shapes) => {
            shown(ty, shapes, types, &mut Vec::new()).or_else(|| in_operand(a))
        }
        Rvalue::Repeat(a, b, _) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Len(place) => in_place(place),
        Rvalue::Pop(place, _, _) => written(place),
        Rvalue::RefNew(a, _) | Rvalue::RefGet(a) | Rvalue::WeakNew(a) | Rvalue::WeakGet(a) => {
            in_operand(a)
        }
        Rvalue::Aggregate(Aggregate::Env(..), parts) => parts.iter().find_map(in_operand),
        Rvalue::Closure(_, env) => in_operand(env),
        Rvalue::Concat(a, b) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Upcast(a, _)
        | Rvalue::Format(a, ..)
        | Rvalue::ParseInt(a)
        | Rvalue::ParseFloat(a)
        | Rvalue::FromUtf8(a)
        | Rvalue::Bytes(a)
        | Rvalue::FromBytes(a)
        | Rvalue::CharOf(a)
        | Rvalue::Address(a)
        | Rvalue::ViewArray(a)
        | Rvalue::ToFloat(a, _) => in_operand(a),
        Rvalue::ViewOf(a, b, _) | Rvalue::CopyFrom(a, b, ..) => {
            in_operand(a).or_else(|| in_operand(b))
        }
        Rvalue::HashKey(_) => None,
        // Two channel ends, actors' handles or `Ref`s.
        Rvalue::Same(a, b) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::HashChunk(a, b) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Slice(a, b, c, _) => in_operand(a)
            .or_else(|| in_operand(b))
            .or_else(|| in_operand(c)),
        // A number's, `bool`'s or `char`'s: the MIR calls `show` for others.
        Rvalue::Text(a, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char) => in_operand(a),
        other => Some(name(other)),
    }
}

/// What `rvalue` does, as an error names it.
fn name(rvalue: &Rvalue) -> String {
    let plain = match rvalue {
        Rvalue::Text(..) => "a value's text (`to_string`, interpolation)",

        Rvalue::Global(_) => "constants",
        Rvalue::Closure(..) => "closures",
        Rvalue::Number(..) => "a number's built-in methods",
        _ => {
            // The rest by the MIR's own name for them: `Slice`, `Bytes`.
            let debug = format!("{rvalue:?}");
            let end = debug.find(['(', ' ', '{']).unwrap_or(debug.len());
            return format!("`{}`", &debug[..end]);
        }
    };
    plain.to_string()
}

fn in_operand(operand: &Operand) -> Option<String> {
    match operand {
        Operand::Place(place) => in_place(place),
        Operand::Const(Const::Fn(_)) => None,
        Operand::Move(_) | Operand::Const(_) => None,
    }
}

fn in_place(place: &Place) -> Option<String> {
    place.projection.iter().find_map(|step| match step {
        Projection::Field { .. } => None,
        Projection::Payload { .. } | Projection::Index(..) => None,
        Projection::Capture { .. } => None,
        Projection::Inside(_) => None,
    })
}

/// [`in_place`] for a place written through: a boxed payload is shared
/// and never written, in codegen's layout.
fn written(place: &Place) -> Option<String> {
    in_place(place).or_else(|| {
        (place.projection.iter())
            .any(|step| matches!(step, Projection::Payload { boxed: true, .. }))
            .then(|| "a write into a boxed payload".to_string())
    })
}

fn in_terminator(terminator: &Terminator) -> Option<String> {
    match terminator {
        Terminator::Goto(_) | Terminator::Return | Terminator::Unreachable | Terminator::Resume => {
            None
        }
        Terminator::Branch { cond, .. } => in_operand(cond),
        Terminator::Panic(message) => in_operand(message),
        Terminator::SwitchVariant { place, .. } => in_place(place),
        Terminator::Tick { .. } | Terminator::Catch { .. } => None,
        Terminator::Call {
            callee,
            args,
            mutable,
            ..
        } => {
            let gap = match callee {
                Callee::Fn(_) | Callee::Own { .. } | Callee::Print { .. } => None,
                Callee::Extern { .. } => None,
                Callee::Value(place) => in_place(place),
                Callee::Runtime(op, _) => in_op(op),
                Callee::Dynamic(..) => None,
            };
            gap.or_else(|| (mutable.iter()).find_map(|i| lent(args, *i)))
                .or_else(|| args.iter().find_map(in_operand))
        }
    }
}

/// What about the runtime's operation `op` isn't compiled yet: nothing
/// the MIR lowers, once its types are compiled.
fn in_op(op: &Op) -> Option<String> {
    let gap = match op {
        Op::ScopeEnter { .. }
        | Op::ScopeEnd
        | Op::ScopeLeave
        | Op::ScopeExit
        | Op::Spawn { .. }
        | Op::Join
        | Op::Cancel
        | Op::Name
        | Op::Sleep
        | Op::Yield
        | Op::Remaining
        | Op::ActorSpawn { .. }
        | Op::Message { .. }
        | Op::ActorStop { .. }
        | Op::ReadLine
        | Op::ReadBytes
        | Op::Flush
        | Op::Debugging
        | Op::TestSkip
        | Op::HeldPut
        | Op::HeldGet
        | Op::ShowEnter
        | Op::ShowLeave
        | Op::Os(_) => return None,
        op if super::channels::is_chan_op(op) => return None,
        Op::ShieldEnter | Op::ShieldExit | Op::ShieldCaught | Op::ShieldLost | Op::ShieldEnd => {
            return None;
        }
        _ => "the runtime's operations",
    };
    Some(gap.to_string())
}

/// Why argument `i` of a call, passed `mut`, can't be: the callee works
/// on the caller's place through a pointer, so a place written through a
/// box can't be lent.
fn lent(args: &[Operand], i: u32) -> Option<String> {
    match args.get(i as usize) {
        Some(Operand::Place(place)) => written(place),
        _ => None,
    }
}

/// What in `ty`'s debug form, through the types its shapes reach, isn't
/// compiled yet; `seen` holds the named types already looked at. An
/// interface value shows the value inside by its table's shapes, so each
/// table's concrete type is looked at, once.
fn shown(ty: &Ty, shapes: &Shapes, types: &Types, seen: &mut Vec<String>) -> Option<String> {
    match ty {
        Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit | Ty::Fun(..) => None,
        Ty::Actor(_) | Ty::Resource | Ty::Task(_) | Ty::Sender(_) | Ty::Receiver(_) => None,
        Ty::Weak(_) | Ty::Handle(_) | Ty::View(..) => None,
        Ty::Option(inner) | Ty::Array(inner) | Ty::Ref(inner) => shown(inner, shapes, types, seen),
        Ty::Struct(name) | Ty::Enum(name) if seen.contains(name) => None,
        Ty::Struct(name) | Ty::Enum(name) => {
            seen.push(name.clone());
            match shapes.0.get(name)? {
                Shape::Struct { fields, .. } => {
                    (fields.iter()).find_map(|(_, t)| shown(t, shapes, types, seen))
                }
                Shape::Enum(variants) => (variants.iter())
                    .flat_map(|(_, ts)| ts)
                    .find_map(|t| shown(t, shapes, types, seen)),
            }
        }
        // Every table's concrete type, as any may be inside.
        Ty::Interface(_) if seen.iter().any(|s| s == INTERFACES) => None,
        Ty::Interface(_) => {
            seen.push(INTERFACES.to_string());
            (types.shown.iter()).find_map(|(concrete, shapes)| match shapes {
                Some(shapes) => shown(concrete, shapes, types, seen),
                None => Some(format!(
                    "the debug form of a value of type {}",
                    super::types::describe(ty)
                )),
            })
        }
        other => Some(format!(
            "the debug form of a value of type {}",
            super::types::describe(other)
        )),
    }
}

/// What `seen` holds once the tables' concrete types are being looked at:
/// no type's name, as names never start with `<`.
const INTERFACES: &str = "<interfaces>";
