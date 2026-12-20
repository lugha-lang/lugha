//! The MIR's types: what a local holds.

/// The types the MIR knows so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int(IntTy),
    Bool,
    Unit,
    Float(FloatTy),
    /// A Unicode scalar value, held as its code point.
    Char,
    /// `string`: immutable UTF-8 bytes.
    Str,
    /// `main`'s `Console`.
    Console,
    /// A struct or tuple, by its type as the checker shows it (`Pair<i64>`).
    Struct(String),
    /// An enum, by its type as the checker shows it.
    Enum(String),
    /// `Option<T>`: `None` is variant 0, `Some` variant 1.
    Option(Box<Ty>),
    Array(Box<Ty>),
    /// A function value: its code, and a closure's environment.
    Fun(Vec<Ty>, Box<Ty>),
    /// A closure's counted environment: the named closure's, whose fields
    /// are its captures, or any closure's, opaque, where none is named.
    Env(Option<String>),
    /// A task's counted handle, `Task<T>`.
    Task(Box<Ty>),
    /// An actor's counted handle, by its state's type as the checker
    /// prints it (`Store<i64>`).
    Actor(String),
    /// A channel's sending end, counted: the channel itself.
    Sender(Box<Ty>),
    /// A channel's receiving end, counted: when the last goes, the channel
    /// is unread.
    Receiver(Box<Ty>),
    /// A scope's handle, which lives only while its scope runs: never
    /// counted.
    Scope,
    /// An interface value, by the interface: only inside a debug form's
    /// shape, which can't show what it holds.
    Interface(String),
    /// `Ref<T>`: a counted box, which copies share and change in place.
    Ref(Box<Ty>),
    /// `Weak<T>`: a box's handle that holds nothing of the box, but is
    /// counted: compiled code's is a counted cell the box empties when
    /// freed. The interpreter's holds nothing to count.
    Weak(Box<Ty>),
    /// One of the runtime's counted resources: a folder, a socket's cell.
    Resource,
    /// An `extern type`'s handle, by its key: C's pointer, never counted.
    Handle(String),
    /// A view of C's memory, by its type as the checker prints it
    /// (`MutView<c_long>`), which keeps C's element width, and its
    /// elements' type as Lugha sees them (`i64`): C's pointer and a count,
    /// never counted.
    View(String, Box<Ty>),
}

/// A float type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatTy {
    F32,
    F64,
}

impl FloatTy {
    /// The type as Lugha writes it: `f32` or `f64`.
    pub fn name(self) -> &'static str {
        match self {
            FloatTy::F32 => "f32",
            FloatTy::F64 => "f64",
        }
    }
}

/// An integer type: its width in bits and whether it is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntTy {
    pub bits: u8,
    pub signed: bool,
}

impl IntTy {
    /// The smallest value of the type.
    pub fn min(self) -> i128 {
        if self.signed {
            -(1i128 << (self.bits - 1))
        } else {
            0
        }
    }

    /// The largest value of the type.
    pub fn max(self) -> i128 {
        if self.signed {
            (1i128 << (self.bits - 1)) - 1
        } else {
            (1i128 << self.bits) - 1
        }
    }

    /// The type as Lugha writes it: `i64`, `u8`.
    pub fn name(self) -> String {
        format!("{}{}", if self.signed { 'i' } else { 'u' }, self.bits)
    }
}

/// How an actor's handle shows the actor whose state is `state`: the
/// state's bare name, without its module or type arguments
/// (`m.Store<i64>` shows as `Store`).
pub fn actor_shown(state: &str) -> &str {
    let bare = state.split('<').next().unwrap_or(state);
    bare.rsplit('.').next().unwrap_or(bare)
}
