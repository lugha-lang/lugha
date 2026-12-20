//! Type checker: names, types and inference.
//!
//! Gives every expression a type, recorded in a table keyed by `ExprId` for
//! codegen. Reports E03xx/E04xx and keeps going: an expression that
//! already failed gets `Type::Error`, which fits anything and is never
//! reported again.
//!
//! Depends on: ast, diagnostic, span.

mod access;
mod actors;
pub mod api;
mod applied;
mod arguments;
mod array;
mod assign;
mod body;
mod bound_args;
mod bound_infer;
mod bounds;
mod builtin_impls;
#[cfg(test)]
mod builtin_impls_tests;
mod builtins;
mod c_ints;
mod call;
mod callbacks;
mod channels;
mod checked;
mod closures;
mod collections;
mod concat;
mod concrete_defaults;
mod conditional;
mod conflicts;
mod construct;
mod consts;
mod conversions;
mod defaults;
mod defer;
mod derive;
mod derive_intrinsics;
mod derive_match;
mod derive_meets;
#[cfg(test)]
mod derive_tests;
mod derive_with;
mod entry;
mod enums;
mod env;
mod eq_ord;
mod errors;
mod exports;
mod expr;
pub mod facts;
mod float_bits;
mod float_ops;
mod flow;
mod for_mut;
mod foreign_impls;
mod fun_interfaces;
mod fun_values;
mod generics;
mod globs;
mod handles;
mod hashing;
mod held;
mod helpers;
mod hostless;
mod iface_calls;
mod iface_tables;
mod iface_values;
mod impl_bounds;
mod impls;
#[cfg(test)]
mod impls_tests;
mod includes;
mod indexing;
mod infer;
mod input;
mod instances;
mod interfaces;
mod iter_helpers;
mod iterators;
mod json;
mod json_options;
mod layouts;
mod levels;
mod literal;
mod liveness;
mod located;
mod loops;
mod maps;
mod matching;
mod member_names;
mod members;
mod method_calls;
mod methods;
mod modules;
mod mut_params;
mod named_imports;
mod new;
mod numbers;
mod operators;
mod ops;
mod or_patterns;
mod ordering;
mod out_params;
mod overloads;
mod own_blocks;
mod partial;
mod partial_names;
mod patterns;
mod printing;
mod purity;
mod qualified;
mod read_modify_write;
mod realtime;
mod reexports;
mod refs;
mod results;
mod satisfy;
mod scope_settings;
mod scopes;
mod select;
mod self_type;
mod sendable;
mod siblings;
mod signatures;
mod slots;
mod stmt;
mod struct_literal;
mod struct_patterns;
mod structs;
mod swap;
mod tasks;
mod templates;
mod test_fns;
mod tuples;
mod type_args;
mod type_patterns;
mod types;
mod unit;
mod upcast;
mod usefulness;
mod value_patterns;
mod variant_values;
mod views;
mod visibility;
mod weak;

use std::collections::{HashMap, HashSet};

pub use actors::mailbox_size;
pub use c_ints::{CInt, CIntKind};
pub use callbacks::{CParam, CParams};
pub use channels::{CHAN_NEW, CHAN_UNBOUNDED, RING_NEW};
pub use checked::Checked;
pub(crate) use concat::CONCAT;
pub use conversions::{CONVERSIONS, int_bits};
pub use defaults::SELF;
pub use derive::{Block as DeriveBlock, Covers, DEBUG, DISPLAY, Derives, EQ, ORD};
pub use derive_intrinsics::{DERIVE_OPS, derive_op};
pub use entry::{ENTRY_CAPABILITIES, Entry, TEST_CAPABILITIES, lockdown_kinds, maker};
pub use exports::{c_scope, export_bytes, export_capability, export_capability_named};
pub use float_bits::{bits_of, from_bits, total_order};
pub use float_ops::{float_op, os_op, os_signature, string_op};
pub use fun_interfaces::{fun_interface_key, through_call};
pub use hashing::hash_op;
pub use held::{HELD, crosses_as_held, is_held};
pub use iface_tables::{InterfaceMethod, InterfaceShape};
pub use impls::{ImplEntry, Impls, find as find_impl};
pub use includes::{Included, MAX_INCLUDE};
pub use input::{CPTR, RESOURCE, prelude_helper};
pub use instances::{Instance, lazy_key};
pub use iterators::{ITER, Iteration};
pub use layouts::UNION_MARK;
pub use members::{Detail, Member, MemberKind, TypeMembers, type_members, value_members};
pub use modules::{
    Origin, Unit, check_api, check_facts, check_hostless, check_modules, check_shared,
    check_test_roots, check_tests, qualify, symbol,
};
pub use ordering::ORDERING;
pub use overloads::interface_of as operator_interface;
pub use partial::{Name, Partial, Target, check_partial};
pub use refs::REF_NEW;
pub use results::RESULT;
pub use signatures::Sig;
pub use slots::{cycle_prone, indirect_slot, makes_cells, slot_names_variant};
pub use templates::exact as template_exact;
pub use tuples::elements as tuple_elements;
pub use types::{End, Enums, FunOrigin, OwnFun, Structs, Type};
pub use views::VIEW_OF;
pub use weak::WEAK_NEW;

use crate::ast::{ExprId, Program};
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// Every intrinsic's name (`panic`, `parse_i64`, …): names a program may
/// call that no source declares, for the language server's completion.
pub fn intrinsics() -> impl Iterator<Item = &'static str> {
    env::INTRINSICS
        .into_iter()
        .chain(input::INPUT)
        .chain(includes::INCLUDES)
        // Those only the prelude may call: a program reaches them through a
        // capability.
        .filter(|name| !entry::AMBIENT.contains(name))
}

/// Type-checks `program`, a program of one file, returning the type table
/// and any warnings. [`check_modules`] checks several. It checks without the
/// prelude, so `==` on a struct, enum, tuple, array or `Option` (which comes
/// from the prelude's `Eq`) is E0451 here: check a
/// real program with the prelude (`modules::with_prelude`, `check_modules`).
///
/// # Errors
///
/// Every diagnostic found (errors and warnings) when there is at least one error.
pub fn check(program: &Program) -> Result<(Checked, Vec<Diagnostic>), Vec<Diagnostic>> {
    check_modules(&[Unit {
        path: &[],
        program,
        imports: &[],
        ffi_denied: None,
        package: None,
        origin: None,
    }])
}

/// A declared function.
pub(super) struct Signature {
    /// Type parameters, `fun max<T: Ord>`.
    pub generics: Vec<generics::Generic>,
    pub params: Vec<Type>,
    pub ret: Type,
    pub span: Span,
    /// An `extern fun`: never a value.
    pub is_extern: bool,
    /// A `@test` function: nothing may call it.
    pub test: bool,
    /// Which of `params` are `mut`; empty when none is, and for externs.
    pub muts: Vec<bool>,
}

/// A local variable or parameter.
#[derive(Clone)]
pub(super) struct Local {
    pub ty: Type,
    pub binding: Binding,
    /// Where the name was declared, for "declared here" labels.
    pub span: Span,
}

/// How a local was bound, which decides whether it may be assigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    Let {
        mutable: bool,
    },
    Param,
    LoopVar,
    /// A `match` payload binding: immutable and borrowed.
    Pattern,
    /// `mut self` or a `mut` parameter: assignable, but the caller's
    /// data, so never moved from.
    SelfMut,
}

/// Checking state for one program.
pub(super) struct Checker {
    types: Vec<Option<Type>>,
    diagnostics: Vec<Diagnostic>,
    functions: HashMap<String, Signature>,
    structs: HashMap<String, structs::StructInfo>,
    enums: HashMap<String, enums::EnumInfo>,
    /// Every `extern type`, by key: where it is declared.
    handles: HashMap<String, Span>,
    /// See `Checked::pinned`.
    pinned: HashSet<String>,
    /// See `Checked::c_params`.
    c_params: callbacks::CParams,
    /// See `Checked::variant_values`.
    variant_values: HashMap<ExprId, (Type, String)>,
    /// Every constant by key.
    consts: HashMap<String, consts::ConstInfo>,
    /// See `Checked::const_uses`.
    const_uses: HashMap<ExprId, String>,
    /// See `Checked::consts`.
    const_order: Vec<String>,
    /// Every `extern struct`, by key: C's layout, passed to C by value.
    c_structs: std::collections::HashSet<String>,
    /// The `extern union`s among `c_structs`.
    c_unions: std::collections::HashSet<String>,
    /// Bindings written as a struct pattern's bare field, `P { x }`.
    shorthand_bindings: std::collections::HashSet<crate::span::Span>,
    methods: methods::Methods,
    scopes: Vec<HashMap<String, Local>>,
    /// The return type of the function being checked.
    ret: Type,
    /// The loops around the current statement, their labels and values.
    loops: Vec<loops::LoopScope>,
    /// Labels of `while` and `for` statements, by their body's start, until
    /// the body is checked (`check::loops`).
    loop_labels: HashMap<usize, crate::ast::Ident>,
    /// Labels of loops outside the closures being checked, for E0512's help.
    outer_labels: Vec<String>,
    /// The `defer` whose statement is being checked, for E0455.
    deferring: Option<defer::Deferring>,
    /// True after a divergence, so nested blocks don't repeat W0101.
    dead: bool,
    /// Places being iterated by enclosing `for … of` loops, with the loop's span (E0507).
    iterating: Vec<(array::Path, Span)>,
    /// The `for … of mut` places, from `iterating`, that are copies a
    /// type's `index` gave, handed back to `set_index` when the loop ends.
    copied_loops: std::collections::HashSet<Span>,
    /// Places changed so far in the current body, for E0510.
    changes: Vec<conflicts::Change>,
    /// The local every `Name` expression resolved to, for move on last use.
    mentions: HashMap<ExprId, liveness::Mention>,
    /// The element type an iterator chain's receiver should yield, by the
    /// receiver's id (`check::iter_helpers`).
    element_hints: HashMap<ExprId, Type>,
    /// The module whose names are being resolved.
    module: Vec<String>,
    /// Its package; `None` for the root package.
    package: Option<String>,
    /// E0333's help when its package may not read C's memory
    /// (`Unit::ffi_denied`), and the packages already told so, once each.
    ffi_denied: Option<String>,
    ffi_reported: std::collections::HashSet<String>,
    /// Its file and package folder, for includes.
    origin: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// See `Checked::includes`.
    includes: HashMap<ExprId, Included>,
    /// The files included so far, read once each.
    include_reads: includes::Reads,
    /// The current module's imports: last segment → module path.
    imports: HashMap<String, Vec<String>>,
    /// Who declares what, and what is `private`.
    privacy: visibility::Privacy,
    /// Named imports and re-exports, by their key in their module.
    aliases: named_imports::Aliases,
    /// Glob names another import already binds, checked later.
    glob_clashes: Vec<globs::Pending>,
    /// Whole-module re-exports: `m.v` (as a key of `m`) → `v`'s path.
    reexports: HashMap<String, Vec<String>>,
    /// Every extern's C name: its signature and first declaration (E0306).
    externs: HashMap<String, (Vec<Type>, Type, Span)>,
    /// Every C function's first declaration: whether it is `blocking`
    /// (E0306 when another says otherwise).
    extern_blocking: HashMap<String, (bool, Span)>,
    /// Whether a written type being resolved is where Lugha meets C, so
    /// C's own integer types may be written (`c_ints.rs`).
    c_boundary: bool,
    /// Extern structs' fields of C's own integer types, by struct key.
    c_int_fields: HashMap<String, Vec<(String, c_ints::CInt)>>,
    /// See `Checked::callees`.
    callees: HashMap<ExprId, String>,
    /// See `Checked::annotations`.
    annotations: HashMap<Span, Type>,
    /// The type parameters in scope where types are being resolved or bodies checked.
    type_params: Vec<generics::Generic>,
    /// See `Checked::instances`.
    instances: HashMap<ExprId, Vec<Type>>,
    /// Every interface, by key.
    interfaces: HashMap<String, interfaces::InterfaceInfo>,
    /// The closures whose bodies are being checked, innermost last.
    closures: Vec<closures::Frame>,
    /// See `Checked::captures`.
    captures: HashMap<ExprId, Vec<String>>,
    /// See `Checked::uses_tasks`.
    uses_tasks: bool,
    /// Every actor, by key.
    actors: std::collections::HashSet<String>,
    /// The actor whose body is being read: its state may be made there.
    in_actor: Option<String>,
    /// Where `Self` was written as a type (`Program::self_types`): for an
    /// actor, these mean its state, and its name its handle.
    self_types: std::collections::HashSet<Span>,
    /// The operand of the `spawn` being checked: an actor's state may be made there.
    spawn_operand: Option<ExprId>,
    /// See `Checked::conversions`.
    conversions: HashMap<ExprId, Type>,
    /// See `Checked::try_conversions`.
    try_conversions: HashMap<ExprId, Type>,
    /// See `Checked::through_index`.
    through_index: std::collections::HashSet<ExprId>,
    /// See `Checked::collections`.
    collections: HashSet<ExprId>,
    /// See `Checked::impls`.
    impls: impls::Impls,
    /// See `derive_with::Asking`.
    asking: derive_with::Asking,
    /// See `Checked::nominal_calls`.
    nominal_calls: HashMap<ExprId, applied::Applied>,
    /// See `Checked::qualified`.
    qualified: std::collections::HashSet<ExprId>,
    /// Which function a function-typed expression holds, where known.
    fun_origins: HashMap<ExprId, FunOrigin>,
    /// The same for an immutable local, by where it was declared.
    local_origins: HashMap<Span, FunOrigin>,
    /// Sendable checks met before derive blocks are known, run after.
    pending_sends: Vec<sendable::Pending>,
    /// True once derive blocks are known: sendable checks run at once.
    sends_ready: bool,
    /// See `Checked::impl_owners`.
    impl_owners: HashMap<Span, Type>,
    /// See `Checked::default_args`.
    default_args: HashMap<ExprId, Vec<Type>>,
    /// See `Checked::iterations`.
    iterations: HashMap<ExprId, Iteration>,
    /// The key of the function or method whose body is being checked.
    owner: String,
    /// Integer literals typed as type parameters.
    param_literals: Vec<literal::ParamLiteral>,
    /// Every generic call, with the body it is in.
    uses: Vec<instances::Use>,
    /// Plain calls, kept only for the purity of constants.
    calls: Vec<instances::Use>,
    /// What each body does outside the program, by owner.
    effects: HashMap<String, Vec<purity::Effect>>,
    /// Each call of a capability's method, by owner: what `lughac facts` shows.
    capability_calls: HashMap<String, Vec<facts::CapabilityCall>>,
    /// The constants each body reads, by owner.
    reads: HashMap<String, Vec<String>>,
    /// Every `derive` block.
    derives: derive::Derives,
    /// The derive block being checked, whose `Self` field intrinsics read.
    deriving: Option<derive::Block>,
    /// See `Checked::derived`.
    derived: HashMap<ExprId, String>,
    /// See `Checked::debug_calls`.
    debug_calls: Vec<Span>,
    /// See `Checked::located`.
    located: HashSet<String>,
    /// See `Checked::derive_calls`.
    derive_calls: HashMap<ExprId, String>,
    /// Every type's `@json` options (`json_options`).
    json: json_options::JsonOptions,
    /// Each generic body's types that mention its parameters, by its key.
    body_types: HashMap<String, Vec<Type>>,
    /// Names and expression spans for the language server's hover.
    hover: partial::Recorder,
    /// Uses whose written type arguments a call, value or literal took;
    /// any others are E0418 (`type_args`).
    written_used: HashSet<ExprId>,
    /// Checking for `lughac test`: no `main` needed.
    test_mode: bool,
    /// Checking a pattern that tests a value, where a constant's name may
    /// not be bound (`tested_pattern`).
    pattern_tests: bool,
    /// Checking a shared library's program (`check_shared`): no `main`.
    library_mode: bool,
    /// Each export's C name and where it is first declared (E0486).
    exports: HashMap<String, Span>,
}

impl Checker {
    fn report(&mut self, mut diagnostic: Diagnostic) {
        // A prelude type is named as programs write it, `Map<K, V>`, not by
        // its key (`$prelude.Map`), which symbols keep using.
        let texts = std::iter::once(&mut diagnostic.message)
            .chain(diagnostic.label.as_mut())
            .chain(diagnostic.help.as_mut())
            .chain(diagnostic.labels.iter_mut().map(|l| &mut l.message));
        for text in texts {
            if text.contains(PRELUDE_PREFIX) {
                *text = shown(text);
            }
        }
        self.diagnostics.push(diagnostic);
    }

    fn record(&mut self, expr: &crate::ast::Expr, ty: Type) {
        self.body_type(&ty);
        self.types[expr.id.0 as usize] = Some(ty);
        self.hover.expr(expr);
        // The ids a `[ ]` keeps for a write through it hold a type even when
        // no write uses them; a write records the real one over it.
        if let crate::ast::ExprKind::Index(..) = expr.kind {
            for id in [expr.write_id(), expr.element_id(), expr.update_id()] {
                self.types[id.0 as usize].get_or_insert(Type::Unit);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_util;

/// How a prelude type's key starts: `$prelude.Map`.
const PRELUDE_PREFIX: &str = "$prelude.";

/// `text` with prelude types named as programs write them: `$prelude.Map<string, i64>`
/// becomes `Map<string, i64>`. For anything shown to people; symbols keep the key.
pub fn shown(text: &str) -> String {
    text.replace(PRELUDE_PREFIX, "")
}
