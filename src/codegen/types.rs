//! The MIR's types as the checker's: codegen's layouts and helpers take
//! the checker's types, and the MIR names a struct or enum as the checker
//! prints it, so a table from that name finds the type.

use std::collections::HashMap;

use crate::check::{Checked, Type};
use crate::codegen::value::is_aggregate;
use crate::mir::{FloatTy, IntTy, Ty};

/// How the prelude's scope handles print, before their error type.
const SCOPE: &str = "$prelude.Scope<";

/// Every struct and enum type the program has, by its printed name.
pub(super) struct Types {
    by_name: HashMap<String, Type>,
    /// Each body's function type as a value: its parameters after the
    /// environment, and its result. Only bodies taking an environment
    /// first are ever used as values.
    pub(super) values: HashMap<String, Type>,
    /// Each dispatch table, by the MIR's name for it (`Circle as Shape`):
    /// its concrete type and its interface.
    tables: HashMap<String, (Type, Type)>,
    /// Each concrete type an interface value may hold, once, with the
    /// shapes its debug form is built from, when the MIR gives them.
    pub(super) shown: Vec<(Ty, Option<crate::mir::Shapes>)>,
    /// The methods taking a `self` that is neither a struct nor an enum,
    /// nor `mut`: see [`Types::by_pointer`].
    pointed: std::collections::HashSet<String>,
}

impl Types {
    /// What of this table no one body's signature shows, as text that is
    /// the same on every build of the same program: the types interface
    /// values hold and the methods taken by pointer.
    pub(super) fn digest(&self) -> String {
        let mut pointed: Vec<&String> = self.pointed.iter().collect();
        pointed.sort();
        format!("{:?}\n{pointed:?}", self.shown)
    }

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
        Types {
            by_name,
            values: HashMap::new(),
            tables: HashMap::new(),
            shown: Vec::new(),
            pointed: Default::default(),
        }
    }

    /// The concrete type and interface of the table the MIR names `name`.
    pub(super) fn table(&self, name: &str) -> (Type, Type) {
        self.tables[name].clone()
    }

    /// Whether body `name` takes its `self` as a pointer to the value,
    /// as codegen's methods all do: a struct, an enum or a `mut self`
    /// already come that way, and this is the rest (`i64`, `string`, a
    /// function value), for every method and every body a table calls, so
    /// the table holds the body itself.
    pub(super) fn by_pointer(&self, name: &str) -> bool {
        self.pointed.contains(name)
    }

    /// Notes each of `program`'s bodies' types as a function value, and
    /// each of its tables' types, and which methods take `self` by pointer.
    pub(super) fn note_values(&mut self, program: &crate::mir::Program) {
        for table in &program.tables {
            let interface =
                (table.name.rsplit_once(" as ")).and_then(|(_, i)| self.by_name.get(i).cloned());
            if let (Ok(concrete), Some(interface)) = (self.check(&table.concrete), interface) {
                (self.tables).insert(table.name.clone(), (concrete, interface));
            }
            if !self.shown.iter().any(|(ty, _)| *ty == table.concrete) {
                (self.shown).push((table.concrete.clone(), table.shapes.clone()));
            }
        }
        // What a table calls, whatever made it: a function value's or a
        // handle's method too.
        let slots: std::collections::HashSet<&String> = (program.tables.iter())
            .flat_map(|t| t.methods.iter().map(|(_, body)| body))
            .collect();
        for body in program.iter() {
            let receives = matches!(
                body.origin,
                crate::mir::Origin::Instance { receiver: true, .. }
            );
            if (receives || slots.contains(&body.name))
                && !body.mutable.contains(&crate::mir::Local(1))
                && (self.check(&body.locals[1].ty)).is_ok_and(|t| !is_aggregate(&t))
            {
                self.pointed.insert(body.name.clone());
            }
            let ty = |d: &crate::mir::LocalDecl| self.check(&d.ty);
            let params: Result<Vec<Type>, String> = (body.locals.iter())
                .skip(2)
                .take((body.params as usize).saturating_sub(1))
                .map(ty)
                .collect();
            if let (Ok(params), Ok(ret)) = (params, ty(&body.locals[0])) {
                (self.values).insert(body.name.clone(), Type::Fun(params, Box::new(ret)));
            }
        }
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
            Ty::Struct(name) | Ty::Enum(name) => self
                .by_name
                .get(name)
                .cloned()
                .ok_or_else(|| format!("a value of type `{name}`"))?,
            Ty::Option(inner) => Type::Option(Box::new(self.check(inner)?)),
            Ty::Array(inner) => Type::Array(Box::new(self.check(inner)?)),
            Ty::Ref(inner) => Type::Ref(Box::new(self.check(inner)?)),
            Ty::Weak(inner) => Type::Weak(Box::new(self.check(inner)?)),
            Ty::Fun(params, ret) => {
                let params = params
                    .iter()
                    .map(|p| self.check(p))
                    .collect::<Result<_, _>>()?;
                Type::Fun(params, Box::new(self.check(ret)?))
            }
            // An environment is a pointer to a counted object, or null:
            // counted as a string's pointer is, null skipped. Nothing else
            // reads it as a string.
            Ty::Env(_) => Type::String,
            Ty::Interface(name) => (self.by_name.get(name).cloned())
                .ok_or_else(|| format!("a value of type `{name}`"))?,
            // The prelude's handle, `{ record }`, whatever its tasks fail
            // with: every `Scope<E>` has the same layout.
            Ty::Scope => (self.by_name.iter())
                .filter(|(name, _)| name.starts_with(SCOPE))
                .map(|(_, ty)| ty.clone())
                .min_by_key(|ty| ty.to_string())
                .ok_or_else(|| "a value of type scope".to_string())?,
            Ty::Task(result) => Type::Task(Box::new(self.check(result)?)),
            // A handle by its state's struct.
            Ty::Actor(state) => match self.by_name.get(state) {
                Some(Type::Struct(key, args)) => Type::Actor(key.clone(), args.clone()),
                _ => return Err(format!("a value of type `{state}`")),
            },
            // A folder, a socket or a hasher: the runtime's, counted.
            Ty::Resource => Type::Handle(crate::check::RESOURCE.to_string()),
            Ty::Handle(key) => Type::Handle(key.clone()),
            Ty::View(name, _) => (self.by_name.get(name).cloned())
                .ok_or_else(|| format!("a value of type `{name}`"))?,
            // A ring's writing end is laid out and counted as a channel's.
            Ty::Sender(t) => Type::Chan(crate::check::End::Send, Box::new(self.check(t)?)),
            Ty::Receiver(t) => Type::Chan(crate::check::End::Recv, Box::new(self.check(t)?)),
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
        // A view, by its name, which keeps C's element type.
        Type::View(..) => {
            out.entry(ty.to_string()).or_insert_with(|| ty.clone());
        }
        // A handle's state, which names it.
        Type::Actor(key, args) => collect(&Type::Struct(key.clone(), args.clone()), out),
        Type::Fun(params, ret) => {
            for ty in params.iter().chain(std::iter::once(&**ret)) {
                collect(ty, out);
            }
        }
        Type::Interface(_, args) => {
            out.entry(ty.to_string()).or_insert_with(|| ty.clone());
            for arg in args {
                collect(arg, out);
            }
        }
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
        _ => "resource",
    }
}
