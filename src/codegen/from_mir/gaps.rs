//! What compiling from the MIR doesn't cover yet: the first such thing in
//! a program, found before any code is made, so a program is compiled
//! whole or not at all.

use super::types::Types;
use crate::mir::{
    Aggregate, Body, Callee, Const, Operand, Place, Program, Projection, Rvalue, Shape, Shapes,
    Statement, Terminator, Ty,
};

/// The first thing in `program` that isn't compiled from the MIR yet, as
/// the error names it.
pub(super) fn first(program: &Program, types: &Types) -> Option<String> {
    if !program.tables.is_empty() {
        return Some("interface values".to_string());
    }
    program
        .iter()
        .find_map(|body| in_body(program, body, types))
}

fn in_body(program: &Program, body: &Body, types: &Types) -> Option<String> {
    if body.name.starts_with("$const.") {
        return Some("constants".to_string());
    }
    if !body.env.is_empty() {
        return Some("closures".to_string());
    }
    for decl in &body.locals {
        if let Err(what) = types.check(&decl.ty) {
            return Some(what);
        }
    }
    for block in &body.blocks {
        for statement in &block.statements {
            // `Concat` joins strings, or arrays when its result is one.
            if let Statement::Assign(place, Rvalue::Concat(..)) = statement
                && place.projection.is_empty()
                && let Ty::Array(_) = body.locals[place.local.0 as usize].ty
            {
                return Some("joining arrays".to_string());
            }
            if let Some(gap) = in_statement(statement) {
                return Some(gap);
            }
        }
        if let Some(gap) = in_terminator(program, &block.terminator) {
            return Some(gap);
        }
    }
    None
}

fn in_statement(statement: &Statement) -> Option<String> {
    match statement {
        Statement::Assign(place, rvalue) => written(place).or_else(|| in_rvalue(rvalue)),
        Statement::Retain(place) | Statement::Release(place) => in_place(place),
        Statement::ReleaseExcept(_, place) => in_place(place),
        Statement::Push(place, value) => written(place).or_else(|| in_operand(value)),
        Statement::Clear(place) => written(place),
        Statement::Swap(a, b) => written(a).or_else(|| written(b)),
        Statement::Set(place, value) => in_place(place).or_else(|| in_operand(value)),
    }
}

fn in_rvalue(rvalue: &Rvalue) -> Option<String> {
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, _, a) | Rvalue::Cast(a, _) => in_operand(a),
        Rvalue::Binary(_, _, a, b) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Aggregate(Aggregate::Struct { .. }, parts) => parts.iter().find_map(in_operand),
        Rvalue::Aggregate(Aggregate::Variant { .. } | Aggregate::Array, parts) => {
            parts.iter().find_map(in_operand)
        }
        Rvalue::Debug(a, ty, shapes) => {
            shown(ty, shapes, &mut Vec::new()).or_else(|| in_operand(a))
        }
        Rvalue::Repeat(a, b) => in_operand(a).or_else(|| in_operand(b)),
        Rvalue::Len(place) => in_place(place),
        Rvalue::Pop(place, _) => written(place),
        Rvalue::RefNew(a) | Rvalue::RefGet(a) => in_operand(a),
        Rvalue::Aggregate(Aggregate::Env(..), _) => Some("closures".to_string()),
        Rvalue::Concat(a, b) => in_operand(a).or_else(|| in_operand(b)),
        // A number's, `bool`'s or `char`'s: the MIR calls `show` for others.
        Rvalue::Text(a, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char) => in_operand(a),
        other => Some(name(other)),
    }
}

/// What `rvalue` does, as an error names it.
fn name(rvalue: &Rvalue) -> String {
    let plain = match rvalue {
        Rvalue::Text(..) => "a value's text (`to_string`, interpolation)",
        Rvalue::Format(..) => "format specifiers",

        Rvalue::Global(_) => "constants",
        Rvalue::Closure(..) => "closures",
        Rvalue::WeakNew(_) | Rvalue::WeakGet(_) => "weak references",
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
        Projection::Payload { .. } | Projection::Index(_) => None,
        Projection::Capture { .. } => Some("closures".to_string()),
        Projection::Inside(_) => Some("interface values".to_string()),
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

fn in_terminator(program: &Program, terminator: &Terminator) -> Option<String> {
    match terminator {
        Terminator::Goto(_) | Terminator::Return | Terminator::Unreachable | Terminator::Resume => {
            None
        }
        Terminator::Branch { cond, .. } => in_operand(cond),
        Terminator::Panic(message) => in_operand(message),
        Terminator::SwitchVariant { place, .. } => in_place(place),
        Terminator::Tick { .. } => Some("preemption points (tasks)".to_string()),
        Terminator::Catch { .. } => Some("task scopes".to_string()),
        Terminator::Call {
            callee,
            args,
            mutable,
            ..
        } => {
            let gap = match callee {
                Callee::Fn(_) | Callee::Own { .. } | Callee::Print { .. } => None,
                Callee::Value(_) => Some("calls of function values".to_string()),
                Callee::Runtime(_) => Some("the runtime's operations".to_string()),
                Callee::Dynamic(_) => Some("interface values".to_string()),
            };
            gap.or_else(|| (mutable.iter()).find_map(|i| lent(program, callee, args, *i)))
                .or_else(|| args.iter().find_map(in_operand))
        }
    }
}

/// Why argument `i` of a call of `callee`, passed `mut`, can't be: the
/// callee works on the caller's place through a pointer, so a place
/// written through a box, or holding its value in another form than a
/// local does (a `bool` inside a struct or array is a byte), can't be lent.
fn lent(program: &Program, callee: &Callee, args: &[Operand], i: u32) -> Option<String> {
    let Some(Operand::Place(place)) = args.get(i as usize) else {
        return None;
    };
    if let Some(gap) = written(place) {
        return Some(gap);
    }
    let (Callee::Fn(name) | Callee::Own { name, .. }) = callee else {
        return None;
    };
    let body = program.iter().find(|b| &b.name == name)?;
    let param = &body.locals[i as usize + 1].ty;
    (!place.projection.is_empty() && *param == Ty::Bool)
        .then(|| "a `mut` argument held as a byte".to_string())
}

/// What in `ty`'s debug form, through the types its shapes reach, isn't
/// compiled yet; `seen` holds the named types already looked at.
fn shown(ty: &Ty, shapes: &Shapes, seen: &mut Vec<String>) -> Option<String> {
    match ty {
        Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit => None,
        Ty::Option(inner) | Ty::Array(inner) | Ty::Ref(inner) => shown(inner, shapes, seen),
        Ty::Struct(name) | Ty::Enum(name) if seen.contains(name) => None,
        Ty::Struct(name) | Ty::Enum(name) => {
            seen.push(name.clone());
            match shapes.0.get(name)? {
                Shape::Struct { fields, .. } => {
                    fields.iter().find_map(|(_, t)| shown(t, shapes, seen))
                }
                Shape::Enum(variants) => (variants.iter())
                    .flat_map(|(_, ts)| ts)
                    .find_map(|t| shown(t, shapes, seen)),
            }
        }
        other => Some(format!(
            "the debug form of a value of type {}",
            super::types::describe(other)
        )),
    }
}
