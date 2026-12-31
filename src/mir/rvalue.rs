//! What an assignment computes: rvalues, their operands and constants.

use super::{FloatTy, IntTy, Local, Place, Ty};

/// A value computed by an assignment.
#[derive(Debug, Clone, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Integer arithmetic panics on overflow and division by zero, as
    /// compiled code does, and float arithmetic follows IEEE 754;
    /// comparisons give a `bool`, strings compared byte by byte. The type is
    /// the operands'; the offset is the operator's, where a panic says it
    /// started.
    Binary(BinOp, Ty, Operand, Operand, usize),
    /// The type is the operand's; the offset is the expression's, where a
    /// negation's overflow says it started.
    Unary(UnOp, Ty, Operand, usize),
    /// `x as T` between integer types: the checker allows only casts that
    /// keep every value, so only the type changes.
    Cast(Operand, IntTy),
    /// A struct (tuples are structs), variant or array built from its parts.
    Aggregate(Aggregate, Vec<Operand>),
    /// `[value; count]`: a negative count panics, at the offset given.
    Repeat(Operand, Operand, usize),
    /// An array's length, or a string's in bytes, an `i64`.
    Len(Place),
    /// Two strings joined into a new one.
    Concat(Operand, Operand),
    /// An integer, `bool` or float of the given type as text, as
    /// `to_string` gives it.
    Text(Operand, Ty),
    /// `x.debug()`: the debug form of a value of the given type, with the
    /// named types it reaches.
    Debug(Operand, Ty, Shapes),
    /// `xs.pop()`: the last element taken out of the array at the place,
    /// made unique, as `Some`, or `None`; `true` when `Some` boxes its slot.
    /// The offset is the place's, where a copy made to write it is reported.
    Pop(Place, bool, usize),
    /// `include_bytes(…)`: the bytes the checker read, as a `u8[]`; in
    /// compiled code one read-only object no count ever changes, so a
    /// write copies it first.
    Included(std::sync::Arc<[u8]>),
    /// A number's built-in method on the operands, the receiver first, whose
    /// type is given: `x.truncate<u8>()`, `a.wrapping_add(b)`. A
    /// conversion out of range panics at the offset given, the method's.
    Number(NumberOp, Ty, Vec<Operand>, usize),
    /// A copy of constant `key`'s value, computed before `main`.
    Global(String),
    /// A closure: the named body's code with the environment given.
    Closure(String, Operand),
    /// `{x:spec}`: an integer or float of the type formatted by the
    /// specifier as written, or a string padded by it.
    Format(Operand, Ty, String),
    /// `Ref.new(v)`: a new box holding `v`, holder and all; the offset is
    /// the call's, where a report of cycles says the box was made.
    RefNew(Operand, usize),
    /// `r.get()`: a copy of what the box holds, with a holder of its own.
    RefGet(Operand),
    /// `Weak.new(r)`: a handle to `r`'s box that holds nothing.
    WeakNew(Operand),
    /// `w.get()`: `Some` with the box, held again, while it is live, else
    /// `None`.
    WeakGet(Operand),
    /// `$hash.key(i)`: word `i` (0 or 1) of the process's hash key; the
    /// interpreter's is fixed, as a map's order never depends on it.
    HashKey(u8),
    /// `$hash.chunk(s, i)`: up to eight of `s`'s bytes from `i`, as a
    /// little-endian `u64`, zero past its end.
    HashChunk(Operand, Operand),
    /// `parse_i64(s)`: `Some` for an optional `-` and digits that fit.
    ParseInt(Operand),
    /// `parse_f64(s)`: `Some` for an optional `-`, digits, an optional
    /// `.` and digits, and an optional exponent, nothing else.
    ParseFloat(Operand),
    /// `string_from_utf8(bytes)`: a `Result<string, string>`.
    FromUtf8(Operand),
    /// The value, held in a new box, as an interface value whose table is
    /// the program's table of that name (`Circle as Shape`).
    Box(Operand, String),
    /// An interface value as an interface its own extends: the same box,
    /// whose methods behave as they did.
    Upcast(Operand, String),
    /// Whether the interface value holds a value of the type.
    Holds(Operand, Ty),
    /// `s.slice(from, to)`: a new string of the bytes `from..to`; panics
    /// unless `0 <= from <= to <= s.len`, at the offset given, the method's.
    Slice(Operand, Operand, Operand, usize),
    /// `s.to_bytes()`: a new `u8[]` of the string's bytes.
    Bytes(Operand),
    /// `$string.from_bytes(bytes)`: a new string of bytes that are UTF-8.
    FromBytes(Operand),
    /// `b as char`: the character of a byte's code point.
    CharOf(Operand),
    /// `derive.address(h)`: a C handle's address, a `u64`.
    Address(Operand),
    /// `p.view(n, …)`'s view of `n` elements at C's pointer `p`; panics,
    /// at the offset given, for a length too large, a null `p` with
    /// elements, or a `p` not aligned for them.
    ViewOf(Operand, Operand, usize),
    /// `v.to_array()`: a new array of a view's elements.
    ViewArray(Operand),
    /// `m.copy_from(xs)`: the array's elements written into C's memory;
    /// panics at the first offset given unless the lengths are the same,
    /// and at the second (the array's) for an element C's integer can't
    /// hold.
    CopyFrom(Operand, Operand, usize, usize),
    /// `x as f64` (or `f32`) from an integer or a float: lossless, as the
    /// checker allows only casts a float holds exactly.
    ToFloat(Operand, FloatTy),
    /// `a.is(b)` on channels' ends: whether both are the same end.
    Same(Operand, Operand),
}

/// A number's built-in method.
#[derive(Debug, Clone, PartialEq)]
pub enum NumberOp {
    /// A conversion to the given type.
    Convert(Conversion, Ty),
    /// `wrapping_add` and kin: the result modulo 2^width; never panics.
    Wrapping(BinOp),
    /// `checked_add` and kin: `None` where the operator would panic.
    Checked(BinOp),
    /// `saturating_add` and kin: the result clamped to the type's range.
    Saturating(BinOp),
    /// `rotate_left` when `true`, else `rotate_right`, by an `i64` count
    /// taken modulo the width.
    Rotate(bool),
    CountOnes,
    LeadingZeros,
    TrailingZeros,
    /// A float's IEEE 754 bits.
    ToBits,
    /// `f64.from_bits(b)`: the float of the given type with those bits.
    FromBits(FloatTy),
    /// A float built-in std calls, `$float.sqrt(x)` and kin, at the given
    /// float type: LLVM's intrinsic of that name, or `from_f64`, an `f64`
    /// rounded to the type.
    Float(&'static str, FloatTy),
}

/// How a conversion method converts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Conversion {
    /// `Some` exactly when the target holds the value exactly.
    TryInto,
    /// Integers' low bits, two's complement.
    Truncate,
    /// The nearest value in the target's range; NaN to an integer is 0.
    Saturate,
    /// Halves away from zero; these three panic where the target can't
    /// hold the result.
    Round,
    Floor,
    Ceil,
}

/// The structs and enums a debug form reaches, by type name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shapes(pub std::collections::BTreeMap<String, Shape>);

/// What a debug form shows of a named type.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A struct, by its bare name, or a tuple, with its fields' names and
    /// types.
    Struct {
        bare: String,
        tuple: bool,
        fields: Vec<(String, Ty)>,
    },
    /// An enum's variants, with their payloads' types.
    Enum(Vec<(String, Vec<Ty>)>),
}

/// What an aggregate builds.
#[derive(Debug, Clone, PartialEq)]
pub enum Aggregate {
    /// A struct or tuple of type `name`: one operand per field, in
    /// declaration order.
    Struct {
        name: String,
        fields: Vec<String>,
    },
    /// Variant `index` (`variant`) of enum type `name`, with its payloads.
    /// `boxed` says, per payload, whether its slot lives in a counted box.
    Variant {
        name: String,
        variant: String,
        index: u32,
        boxed: Vec<bool>,
    },
    Array,
    /// An `extern union` of type `name` with its one field `field`
    /// written, its other bytes zero.
    Union {
        name: String,
        field: String,
    },
    /// Closure `name`'s environment: a counted object of its captures.
    Env(String, Vec<(String, Ty)>),
}

/// An input to an rvalue, a branch or a call.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    /// A copy of what a place holds: its holders stay where they are.
    Place(Place),
    /// What a local holds, its holder handed over with it: the local is
    /// not read or released after.
    Move(Local),
    Const(Const),
}

impl Operand {
    /// A copy of the whole of `local`.
    pub fn local(local: Local) -> Operand {
        Operand::Place(Place::local(local))
    }
}

/// A constant.
#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    Int(i128, IntTy),
    Bool(bool),
    /// A float; an `f32`'s value is already rounded to `f32`.
    Float(f64, FloatTy),
    Char(char),
    Unit,
    Str(String),
    /// A function as a value, by its body's name: no captures.
    Fn(String),
    /// `CPtr.null`: C's NULL.
    Null,
}

/// The binary operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// The bit operators: `&`, `|`, `^`, and the shifts, which panic for
    /// an amount below zero or at least the type's width.
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

/// The unary operations: `neg` panics on the smallest signed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    /// `~x`: every bit flipped.
    BitNot,
}
