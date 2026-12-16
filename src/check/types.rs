//! The types the checker knows.

use std::collections::HashMap;
use std::fmt;

/// Every struct's fields in declaration order, by struct name.
pub type Structs = HashMap<String, Vec<(String, Type)>>;

/// Every enum's variants and their payload types in declaration order, by enum name.
pub type Enums = HashMap<String, Vec<(String, Vec<Type>)>>;

/// Which end of a channel a handle is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    /// `Sender<T>`: sends, and closes.
    Send,
    /// `Receiver<T>`: receives, and iterates.
    Recv,
    /// `RingSender<T>`: a ring's writing end, which never waits.
    Ring,
}

/// A type in the checker.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    I32,
    I64,
    U8,
    F64,
    /// Unsigned 32- and 64-bit integers, and a 32-bit float.
    U32,
    U64,
    F32,
    I8,
    I16,
    U16,
    /// C's own integer type and its width (`c_long`): only in a written
    /// type where Lugha meets C, never an expression's.
    CInt(super::c_ints::CInt),
    /// A Unicode scalar value.
    Char,
    Bool,
    /// Immutable UTF-8 text.
    String,
    /// `T[]`: a fixed-length array on the heap.
    Array(Box<Type>),
    /// A user-declared struct, by key, with its type arguments (empty
    /// unless it is generic).
    Struct(String, Vec<Type>),
    /// A user-declared enum, by key, with its type arguments.
    Enum(String, Vec<Type>),
    /// A type parameter inside generic code, by name: abstract, allowing
    /// only what its bounds provide.
    Param(String),
    /// The built-in `Option<T>`: `Some(T)` or `None`.
    Option(Box<Type>),
    /// A shared box, `Ref<T>`: copies share one box.
    Ref(Box<Type>),
    /// A weak reference to a `Ref<T>`'s box, `Weak<T>`, which doesn't keep
    /// it alive.
    Weak(Box<Type>),
    /// A green thread's handle, `Task<T>`, or a plain `Task` when `T` is
    /// `()`: copies share one task.
    Task(Box<Type>),
    /// One end of a channel, `Sender<T>` or `Receiver<T>`: copies share
    /// one channel, whose two ends `Chan<T>.new(n)` makes.
    Chan(End, Box<Type>),
    /// `View<T>` (`false`) or `MutView<T>` (`true`): C's memory, a pointer
    /// and a count of `T`s, valid only during the call it was given to.
    View(bool, Box<Type>),
    /// An actor's handle, by the actor's key and its type arguments:
    /// copies reach the same actor. Inside the actor its state is `Struct`.
    Actor(String, Vec<Type>),
    /// A handle, by its `extern type`'s key: an opaque C pointer.
    Handle(String),
    /// A function value, `fun(A, B): R`; `R` is `Unit` for no result.
    /// It is that signature's interface: any function, which one hidden.
    Fun(Vec<Type>, Box<Type>),
    /// One function's own type: a closure's or a named function's, which
    /// implements its signature's interface. A generic argument only, so an
    /// instance knows which function it calls.
    Own(Box<OwnFun>),
    /// A value of an interface type, by the interface's key, with its type
    /// arguments (empty unless it is generic): some type that satisfies
    /// it, chosen at run time.
    Interface(String, Vec<Type>),
    /// `()`, the unit type and its one value:
    /// statements, blocks without a tail, `if` without `else`, functions
    /// without a return type.
    Unit,
    /// Control never gets here (`return`, `break`, `continue`, or every
    /// branch of an `if` doing so); fits any expected type.
    Never,
    /// An expression that already produced a diagnostic. Fits anything and
    /// is never reported, so one mistake gives one error.
    Error,
}

/// One function, as its own type: where it comes from and its signature.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OwnFun {
    pub origin: FunOrigin,
    pub params: Vec<Type>,
    pub ret: Type,
}

/// Which function an own type is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FunOrigin {
    /// A closure literal, by its expression's id, how it is shown
    /// (`closure 2 in main`), and what it captured, by name.
    Closure(u32, String, Vec<(String, Type)>),
    /// A named function, by its key.
    Named(String),
}

impl OwnFun {
    /// The function type it implements, `fun(A): R`.
    pub fn signature(&self) -> Type {
        Type::Fun(self.params.clone(), Box::new(self.ret.clone()))
    }
}

impl Type {
    /// `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32` or `u64`.
    pub fn is_integer(&self) -> bool {
        matches!(
            self,
            Type::I8
                | Type::I16
                | Type::I32
                | Type::I64
                | Type::U8
                | Type::U16
                | Type::U32
                | Type::U64
        )
    }

    /// An integer type, `f32` or `f64`.
    pub fn is_numeric(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    /// `self` with each type parameter named in `map` replaced: how codegen
    /// makes a generic body's types concrete for one instance.
    pub fn substitute(&self, map: &HashMap<String, Type>) -> Type {
        let all = |args: &[Type]| args.iter().map(|a| a.substitute(map)).collect();
        match self {
            Type::Param(name) => map.get(name).cloned().unwrap_or_else(|| self.clone()),
            Type::Array(inner) => Type::Array(Box::new(inner.substitute(map))),
            Type::Option(inner) => Type::Option(Box::new(inner.substitute(map))),
            Type::Ref(inner) => Type::Ref(Box::new(inner.substitute(map))),
            Type::Weak(inner) => Type::Weak(Box::new(inner.substitute(map))),
            Type::Task(inner) => Type::Task(Box::new(inner.substitute(map))),
            Type::Chan(end, inner) => Type::Chan(*end, Box::new(inner.substitute(map))),
            Type::Struct(key, args) => Type::Struct(key.clone(), all(args)),
            Type::Actor(key, args) => Type::Actor(key.clone(), all(args)),
            Type::Fun(params, ret) => Type::Fun(all(params), Box::new(ret.substitute(map))),
            Type::Enum(key, args) => Type::Enum(key.clone(), all(args)),
            Type::Interface(key, args) => Type::Interface(key.clone(), all(args)),
            other => other.clone(),
        }
    }

    /// True if a value of type `self` may appear where `expected` is wanted.
    pub(super) fn fits(&self, expected: &Type) -> bool {
        match (self, expected) {
            // An argument that already failed doesn't make the whole type wrong.
            (Type::Struct(k, a), Type::Struct(l, b))
            | (Type::Enum(k, a), Type::Enum(l, b))
            | (Type::Actor(k, a), Type::Actor(l, b))
            | (Type::Interface(k, a), Type::Interface(l, b)) => {
                k == l && a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.fits(y))
            }
            // A `MutView` reads too: the same pointer and count.
            (Type::View(true, a), Type::View(false, b)) => a.fits(b),
            _ => {
                self == expected
                    || matches!(self, Type::Never | Type::Error)
                    || *expected == Type::Error
            }
        }
    }

    /// The literal range of an integer type: (largest positive, largest negated magnitude).
    pub(super) fn literal_range(&self) -> (u64, u64) {
        match self {
            Type::I32 => (i32::MAX as u64, 1 << 31),
            Type::I8 => (i8::MAX as u64, 1 << 7),
            Type::I16 => (i16::MAX as u64, 1 << 15),
            Type::U8 => (u64::from(u8::MAX), 0),
            Type::U16 => (u64::from(u16::MAX), 0),
            Type::U32 => (u64::from(u32::MAX), 0),
            Type::U64 => (u64::MAX, 0),
            _ => (i64::MAX as u64, 1 << 63),
        }
    }

    /// True if an interface type appears anywhere in `self`: in an
    /// element, a payload, a type argument or a function type.
    pub fn mentions_interface(&self) -> bool {
        match self {
            Type::Interface(..) => true,
            Type::Array(inner)
            | Type::Option(inner)
            | Type::Ref(inner)
            | Type::Weak(inner)
            | Type::Task(inner)
            | Type::Chan(_, inner) => inner.mentions_interface(),
            Type::Struct(_, args) | Type::Enum(_, args) | Type::Actor(_, args) => {
                args.iter().any(Type::mentions_interface)
            }
            Type::Fun(params, ret) => {
                params.iter().any(Type::mentions_interface) || ret.mentions_interface()
            }
            _ => false,
        }
    }

    /// True if type parameter `name` appears anywhere in `self`.
    pub fn mentions_param(&self, name: &str) -> bool {
        match self {
            Type::Param(n) => n == name,
            Type::Array(inner)
            | Type::Option(inner)
            | Type::Ref(inner)
            | Type::Weak(inner)
            | Type::Task(inner)
            | Type::Chan(_, inner) => inner.mentions_param(name),
            Type::Struct(_, args)
            | Type::Enum(_, args)
            | Type::Actor(_, args)
            | Type::Interface(_, args) => args.iter().any(|a| a.mentions_param(name)),
            Type::Fun(params, ret) => {
                params.iter().any(|p| p.mentions_param(name)) || ret.mentions_param(name)
            }
            _ => false,
        }
    }

    /// True for numbers, `bool`, `char` and `()`: values holding nothing
    /// counted, whatever an instance makes of other types.
    pub fn is_scalar(&self) -> bool {
        matches!(
            self,
            Type::I8
                | Type::I16
                | Type::I32
                | Type::I64
                | Type::U8
                | Type::U16
                | Type::U32
                | Type::U64
                | Type::F32
                | Type::F64
                | Type::CInt(_)
                | Type::Char
                | Type::Bool
                | Type::Unit
        )
    }

    /// True for arrays, interface values and anything holding one inline:
    /// values that are deep-copied.
    /// Terminates for valid programs: only an array can close a struct cycle (E0307).
    /// Enums and `Option` are false even with array payloads: payloads are
    /// immutable, so enum values share them and are never deep-copied.
    pub fn is_deep(&self, structs: &Structs) -> bool {
        match self {
            // An interface value's inside can change through `mut self`.
            Type::Array(_) | Type::Interface(..) => true,
            // Tables are keyed by the type as it prints: `Stack<i64>`.
            Type::Struct(..) => structs
                .get(&self.to_string())
                .is_some_and(|fields| fields.iter().any(|(_, ty)| ty.is_deep(structs))),
            _ => false,
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Type::I32 => "i32",
            Type::I64 => "i64",
            Type::U8 => "u8",
            Type::F64 => "f64",
            Type::U32 => "u32",
            Type::U64 => "u64",
            Type::F32 => "f32",
            Type::I8 => "i8",
            Type::I16 => "i16",
            Type::U16 => "u16",
            Type::CInt(c) => c.kind.name(),
            Type::Char => "char",
            Type::Bool => "bool",
            Type::String => "string",
            // `(fun(i64): i64)[]`: without parentheses `[]` would be the return type's.
            Type::Array(element) if matches!(**element, Type::Fun(..)) => {
                return write!(f, "({element})[]");
            }
            Type::Array(element) => return write!(f, "{element}[]"),
            // One function: its signature, and which function it is.
            Type::Own(own) => {
                let which = match &own.origin {
                    FunOrigin::Closure(_, label, _) => label.clone(),
                    FunOrigin::Named(key) => key.clone(),
                };
                return write!(f, "{} {{{which}}}", own.signature());
            }
            Type::Fun(params, ret) => {
                let params: Vec<String> = params.iter().map(ToString::to_string).collect();
                write!(f, "fun({})", params.join(", "))?;
                return match **ret {
                    Type::Unit => Ok(()),
                    ref ret => write!(f, ": {ret}"),
                };
            }
            // The prelude's enums and interfaces print without their module:
            // `Result<i64, string>`. Its structs keep it, since
            // codegen names LLVM types by these strings and a program may
            // declare a `Range` of its own.
            Type::Struct(name, args)
            | Type::Enum(name, args)
            | Type::Interface(name, args)
            | Type::Actor(name, args)
                if !args.is_empty() =>
            {
                let args: Vec<String> = args.iter().map(ToString::to_string).collect();
                // A tuple prints as written, `(i64, string)`.
                if name.starts_with("$tuple") {
                    return write!(f, "({})", args.join(", "));
                }
                // A function interface prints as the function type it is.
                if let Type::Interface(_, types) = self
                    && name
                        .strip_prefix("$prelude.$Fun")
                        .is_some_and(|n| n.parse::<usize>().is_ok())
                    && let Some((ret, params)) = types.split_last()
                {
                    return write!(f, "{}", Type::Fun(params.to_vec(), Box::new(ret.clone())));
                }
                let name = match self {
                    Type::Struct(..) | Type::Actor(..) => name,
                    _ => name.strip_prefix("$prelude.").unwrap_or(name),
                };
                return write!(f, "{name}<{}>", args.join(", "));
            }
            // A non-generic enum prints as its key, like a struct: the
            // prelude's `Ordering` is `$prelude.Ordering`, so it can't
            // be confused with a module's own `Ordering` in the layout tables.
            Type::Struct(name, _)
            | Type::Enum(name, _)
            | Type::Handle(name)
            | Type::Actor(name, _) => name,
            Type::Param(name) | Type::Interface(name, _) => name,
            Type::Option(inner) => return write!(f, "Option<{inner}>"),
            Type::Ref(inner) => return write!(f, "Ref<{inner}>"),
            Type::Weak(inner) => return write!(f, "Weak<{inner}>"),
            Type::Task(inner) if **inner == Type::Unit => "Task",
            Type::Task(inner) => return write!(f, "Task<{inner}>"),
            Type::Chan(End::Send, inner) => return write!(f, "Sender<{inner}>"),
            Type::Chan(End::Recv, inner) => return write!(f, "Receiver<{inner}>"),
            Type::Chan(End::Ring, inner) => return write!(f, "RingSender<{inner}>"),
            Type::View(false, inner) => return write!(f, "View<{inner}>"),
            Type::View(true, inner) => return write!(f, "MutView<{inner}>"),
            Type::Unit => "()",
            Type::Never => "never",
            Type::Error => "{error}",
        })
    }
}
