//! The checker's output:
//! what codegen reads instead of resolving or inferring anything itself.

use std::collections::{HashMap, HashSet};

use super::{Enums, Instance, InterfaceShape, Iteration, Structs, Type};
use crate::ast::ExprId;
use crate::span::Span;

/// The checker's output.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// The type of every expression, indexed by `ExprId`.
    pub types: Vec<Type>,
    /// Every struct's fields in declaration order.
    pub structs: Structs,
    /// Every enum's variants and payload types in declaration order.
    pub enums: Enums,
    /// Values read from a place for the last time: stored without a copy.
    pub moves: HashSet<ExprId>,
    /// Values stored from a kept parameter on its last use: moved only in
    /// the function's owning instance.
    pub param_moves: HashSet<ExprId>,
    /// Call arguments and receivers read from a `let` local for the last
    /// time: handed to a kept parameter without a mark.
    pub hands: HashSet<ExprId>,
    /// Arguments read from a kept parameter for the last time: handed over
    /// only in the owning instance.
    pub param_hands: HashSet<ExprId>,
    /// Per statement, the `let` locals of its block nothing mentions after
    /// it: reference counting lets their values go there.
    pub dead_after: HashMap<crate::span::Span, Vec<String>>,
    /// The bodies (by span) of `match` arms whose bindings borrow.
    pub borrowing_arms: HashSet<crate::span::Span>,
    /// Which parameters each function or method keeps, by key, receiver
    /// first for a method; only keys keeping one.
    pub keeps: HashMap<String, Vec<bool>>,
    /// As `keeps`, whatever the parameter's type: the MIR hands over any
    /// counted value a function keeps; codegen reads `keeps` only.
    pub keeps_any_type: HashMap<String, Vec<bool>>,
    /// The key of the function or extern each call calls, so
    /// codegen never resolves names itself.
    pub callees: HashMap<ExprId, String>,
    /// The resolved type of every written type, by its span (unique in the
    /// program's one offset space).
    pub annotations: HashMap<Span, Type>,
    /// The type arguments of every use of something generic — a call,
    /// associated call, struct literal or construction — in declaration
    /// order, for monomorphization.
    pub instances: HashMap<ExprId, Vec<Type>>,
    /// Every generic function and method instance the compiled code
    /// reaches, in discovery order.
    pub monos: Vec<Instance>,
    /// Every concrete type the compiled code uses, instances' bodies
    /// included, so codegen can declare each layout once.
    pub used: Vec<Type>,
    /// The names each closure literal captures, in order of first mention.
    pub captures: HashMap<ExprId, Vec<String>>,
    /// Whether the program has a `spawn`: only then does generated
    /// code count down to preemption.
    pub uses_tasks: bool,
    /// The handles declared `pinned`, by key: an extern call taking or
    /// giving one pins its task to its worker first.
    pub pinned: HashSet<String>,
    /// How each extern with callbacks passes its parameters to C, by key.
    pub c_params: super::CParams,
    /// Variants used as function values: the enum type they
    /// build, type arguments filled in, and the variant's name.
    pub variant_values: HashMap<ExprId, (Type, String)>,
    /// Every constant, by key with its type, in evaluation order: each after
    /// the constants it reads.
    pub consts: Vec<(String, Type)>,
    /// Every name (or `m.NAME`) that reads a constant, with its key.
    pub const_uses: HashMap<ExprId, String>,
    /// Every `include_bytes`/`include_str` call, with the file's contents.
    pub includes: HashMap<ExprId, super::Included>,
    /// Expressions converted to an interface value, with the interface type; the expression's own
    /// type stays in `types`.
    pub conversions: HashMap<ExprId, Type>,
    /// Every interface's methods in declaration order, by key: the
    /// slots of its dispatch tables.
    pub interfaces: HashMap<String, InterfaceShape>,
    /// The operands of `?` whose error converts to an interface error, with
    /// that interface type.
    pub try_conversions: HashMap<ExprId, Type>,
    /// Places a statement writes through a type's `index` (`g[i].x = v`,
    /// `g[i] += v`, the receiver of `g[i].push(x)`): read the element, change
    /// the copy, then hand it to `set_index` (recorded at `write_id`).
    pub through_index: HashSet<ExprId>,
    /// The `from_entries` or `from_items` call of each brace literal built
    /// as a collection: lowered instead of the struct reading.
    pub collections: HashSet<ExprId>,
    /// Every `impl I for T` block, by `T`'s key.
    pub impls: super::Impls,
    /// Calls of an item of an interface met through `impl I for T`, by
    /// a bound, on a struct or enum, or qualified (`Shape.area(c)`): the
    /// interface and its arguments, in the caller's type parameters.
    /// Codegen finds the method in the block for the receiver's type.
    pub nominal_calls: HashMap<ExprId, (String, Vec<Type>)>,
    /// Qualified calls, `Shape.area(c)`: the first argument is the receiver.
    pub qualified: HashSet<ExprId>,
    /// `impl f64 { … }` and `impl shapes.W { … }` blocks (by their span):
    /// the type their methods belong to, which isn't the module's own.
    pub impl_owners: HashMap<crate::span::Span, Type>,
    /// Calls through a bound whose callee may be a generic interface's
    /// default: the interface's arguments, in the caller's parameters.
    pub default_args: HashMap<ExprId, Vec<Type>>,
    /// Every `derive` block: which block's items a
    /// derivable interface's call reaches at a concrete type.
    pub derives: super::Derives,
    /// Calls through a bound of a derivable interface, with its key: codegen finds the item in the
    /// covering block.
    pub derived: HashMap<ExprId, String>,
    /// Every field intrinsic call, with its name (`fields`, …): codegen
    /// never decides from the syntax, since a program may have its own
    /// `derive`.
    pub derive_calls: HashMap<ExprId, String>,
    /// Each struct's and enum's `@json` options by key, as
    /// `derive.options()` gives them: `(field or variant, option, value)`.
    pub json_options: HashMap<String, super::json_options::Rows>,
    /// Every `debug(x)` call, which an optimized build rejects (E0465).
    pub debug_calls: Vec<crate::span::Span>,
    /// The keys of the functions and methods marked `@caller_location`:
    /// each takes its caller's place as three hidden parameters.
    pub located: HashSet<String>,
    /// Iterator loops: the iterated expression's id, with what its
    /// `next` yields.
    pub iterations: HashMap<ExprId, Iteration>,
    /// Under `lughac test`, the main file's tests in
    /// declaration order; `None` in every other build.
    pub tests: Option<Vec<String>>,
    /// A shared library's program (`check_shared`): no `main`, and every
    /// export is an entry point.
    pub library: bool,
    /// Which of `tests` are `@test(integration)`: given the real world, and
    /// run only under `lughac test --integration`.
    pub integration: HashSet<String>,
}
