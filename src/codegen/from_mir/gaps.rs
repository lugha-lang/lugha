//! What compiling from the MIR doesn't cover yet: the first such thing in
//! a program, found before any code is made, so a program is compiled
//! whole or not at all.

use super::types::Types;
use crate::mir::{
    Aggregate, Body, Callee, Const, Operand, Place, Program, Projection, Rvalue, Statement,
    Terminator,
};

/// The first thing in `program` that isn't compiled from the MIR yet, as
/// the error names it.
pub(super) fn first(program: &Program, types: &Types) -> Option<String> {
    if !program.tables.is_empty() {
        return Some("interface values".to_string());
    }
    program.iter().find_map(|body| in_body(body, types))
}

fn in_body(body: &Body, types: &Types) -> Option<String> {
    if body.name.starts_with("$const.") {
        return Some("constants".to_string());
    }
    if !body.env.is_empty() {
        return Some("closures".to_string());
    }
    if !body.mutable.is_empty() {
        return Some("`mut` parameters".to_string());
    }
    for decl in &body.locals {
        if let Err(what) = types.check(&decl.ty) {
            return Some(what);
        }
    }
    for block in &body.blocks {
        for statement in &block.statements {
            if let Some(gap) = in_statement(statement) {
                return Some(gap);
            }
        }
        if let Some(gap) = in_terminator(&block.terminator) {
            return Some(gap);
        }
    }
    // After what the blocks do: a cleanup block's `release` says more.
    body.blocks
        .iter()
        .any(|b| b.unwind.is_some())
        .then(|| "an unwind block (cleanup on a panic)".to_string())
}

fn in_statement(statement: &Statement) -> Option<String> {
    let what = match statement {
        Statement::Assign(place, rvalue) => {
            return in_place(place).or_else(|| in_rvalue(rvalue));
        }
        Statement::Retain(_) => "`retain` (counting)",
        Statement::Release(_) => "`release` (counting)",
        Statement::ReleaseExcept(..) => "`release … except` (counting)",
        Statement::Push(..) => "`push`",
        Statement::Clear(_) => "`clear`",
        Statement::Swap(..) => "`swap`",
        Statement::Set(..) => "a box's `set`",
    };
    Some(what.to_string())
}

fn in_rvalue(rvalue: &Rvalue) -> Option<String> {
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, _, a) | Rvalue::Cast(a, _) => in_operand(a),
        Rvalue::Binary(_, _, a, b) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Aggregate(Aggregate::Struct { .. }, parts) => parts.iter().find_map(in_operand),
        Rvalue::Aggregate(Aggregate::Variant { boxed, .. }, _) if boxed.contains(&true) => {
            Some("a variant boxing its payload".to_string())
        }
        Rvalue::Aggregate(Aggregate::Variant { .. }, parts) => parts.iter().find_map(in_operand),
        Rvalue::Aggregate(Aggregate::Array, _) | Rvalue::Repeat(..) => Some("arrays".to_string()),
        Rvalue::Aggregate(Aggregate::Env(..), _) => Some("closures".to_string()),
        other => Some(name(other)),
    }
}

/// What `rvalue` does, as an error names it.
fn name(rvalue: &Rvalue) -> String {
    let plain = match rvalue {
        Rvalue::Concat(..) => "joining strings",
        Rvalue::Text(..) => "a value's text (`to_string`, interpolation)",
        Rvalue::Format(..) => "format specifiers",
        Rvalue::Debug(..) => "debug forms",
        Rvalue::Len(_) => "`len`",
        Rvalue::Pop(..) => "`pop`",
        Rvalue::Global(_) => "constants",
        Rvalue::Closure(..) => "closures",
        Rvalue::RefNew(_) | Rvalue::RefGet(_) | Rvalue::WeakNew(_) | Rvalue::WeakGet(_) => "boxes",
        Rvalue::Box(..) | Rvalue::Upcast(..) | Rvalue::Holds(..) => "interface values",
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
        Operand::Const(Const::Fn(_)) => Some("a function value".to_string()),
        Operand::Move(_) | Operand::Const(_) => None,
    }
}

fn in_place(place: &Place) -> Option<String> {
    place.projection.iter().find_map(|step| match step {
        Projection::Field { .. } => None,
        Projection::Payload { boxed: false, .. } => None,
        Projection::Payload { boxed: true, .. } => Some("a boxed payload".to_string()),
        Projection::Index(_) => Some("arrays".to_string()),
        Projection::Capture { .. } => Some("closures".to_string()),
        Projection::Inside(_) => Some("interface values".to_string()),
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
        Terminator::Tick { .. } => Some("preemption points (tasks)".to_string()),
        Terminator::Catch { .. } => Some("task scopes".to_string()),
        Terminator::Call { mutable, .. } if !mutable.is_empty() => {
            Some("`mut` arguments".to_string())
        }
        Terminator::Call { callee, args, .. } => {
            let gap = match callee {
                Callee::Fn(_) | Callee::Own { .. } | Callee::Print { .. } => None,
                Callee::Value(_) => Some("calls of function values".to_string()),
                Callee::Runtime(_) => Some("the runtime's operations".to_string()),
                Callee::Dynamic(_) => Some("interface values".to_string()),
            };
            gap.or_else(|| args.iter().find_map(in_operand))
        }
    }
}
