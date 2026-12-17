//! The MIR's types as the checker's: codegen's layouts and helpers take
//! the checker's types, and the MIR names a struct or enum as the checker
//! prints it, so a table from that name finds the type.

use std::collections::HashMap;

use crate::check::{Checked, Type};
use crate::mir::{FloatTy, IntTy, Ty};

/// The key `main`'s console has as an interface.
const CONSOLE: &str = "$prelude.Console";

/// Every struct and enum type the program has, by its printed name.
pub(super) struct Types {
    by_name: HashMap<String, Type>,
}

impl Types {
    /// The table for `checked`: every type an expression, a field or a
    /// payload has, and every type the program uses.
    pub(super) fn new(checked: &Checked) -> Types {
        let mut by_name = HashMap::new();
        let fields = checked.structs.values().flatten().map(|(_, t)| t);
        let payloads = checked.enums.values().flatten().flat_map(|(_, ps)| ps);
        for ty in checked
            .types
            .iter()
            .chain(&checked.used)
            .chain(fields)
            .chain(payloads)
        {
            collect(ty, &mut by_name);
        }
        // A type nothing holds or computes is still declared by its key.
        for key in checked.structs.keys() {
            by_name
                .entry(key.clone())
                .or_insert_with(|| Type::Struct(key.clone(), Vec::new()));
        }
        for key in checked.enums.keys() {
            by_name
                .entry(key.clone())
                .or_insert_with(|| Type::Enum(key.clone(), Vec::new()));
        }
        Types { by_name }
    }

    /// The checker's type for `ty`, or what about it isn't compiled yet.
    pub(super) fn check(&self, ty: &Ty) -> Result<Type, String> {
        Ok(match ty {
            Ty::Int(int) => int_type(*int),
            Ty::Bool => Type::Bool,
            Ty::Unit => Type::Unit,
            Ty::Char => Type::Char,
            Ty::Float(FloatTy::F32) => Type::F32,
            Ty::Float(FloatTy::F64) => Type::F64,
            Ty::Str => Type::String,
            // Only printing reads it, which calls the runtime directly.
            Ty::Console => Type::Interface(CONSOLE.to_string(), Vec::new()),
            Ty::Struct(name) | Ty::Enum(name) => self
                .by_name
                .get(name)
                .cloned()
                .ok_or_else(|| format!("a value of type `{name}`"))?,
            Ty::Option(inner) => Type::Option(Box::new(self.check(inner)?)),
            Ty::Array(inner) => Type::Array(Box::new(self.check(inner)?)),
            Ty::Ref(inner) => Type::Ref(Box::new(self.check(inner)?)),
            other => return Err(format!("a value of type {}", describe(other))),
        })
    }
}

/// The checker's integer type of `int`.
pub(super) fn int_type(int: IntTy) -> Type {
    match (int.bits, int.signed) {
        (8, true) => Type::I8,
        (16, true) => Type::I16,
        (32, true) => Type::I32,
        (64, true) => Type::I64,
        (8, false) => Type::U8,
        (16, false) => Type::U16,
        (32, false) => Type::U32,
        (64, false) => Type::U64,
        _ => unreachable!("the MIR has 8-, 16-, 32- and 64-bit integers only"),
    }
}

/// Adds every struct and enum type in `ty`, by its printed name.
fn collect(ty: &Type, out: &mut HashMap<String, Type>) {
    match ty {
        Type::Struct(_, args) | Type::Enum(_, args) => {
            out.entry(ty.to_string()).or_insert_with(|| ty.clone());
            for arg in args {
                collect(arg, out);
            }
        }
        Type::Option(inner) | Type::Array(inner) | Type::Ref(inner) => collect(inner, out),
        _ => {}
    }
}

/// A MIR type the way an error names it.
pub(super) fn describe(ty: &Ty) -> &'static str {
    match ty {
        Ty::Array(_) => "array",
        Ty::Fun(..) | Ty::Env(_) => "function value",
        Ty::Task(_) => "task",
        Ty::Actor(_) => "actor",
        Ty::Sender(_) | Ty::Receiver(_) => "channel",
        Ty::Scope => "scope",
        Ty::Interface(_) => "interface",
        // The MIR counts no `Weak`; codegen's is a counted cell.
        Ty::Weak(_) => "weak reference",
        _ => "resource",
    }
}
