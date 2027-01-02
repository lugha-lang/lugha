//! The module: every function, then the C `main` that calls `lugha_fn_main`.

use std::collections::{HashMap, HashSet};

use inkwell::builder::Builder;
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, FunctionValue, ValueKind};

use super::CodegenError;
use super::function::Signature;
use super::runtime::Constants;
use super::source::OwnedSource;
use crate::check::{Enums, InterfaceShape, Structs, Type};
use crate::span::Span;

/// Every builder call below happens after `position_at_end`, so a
/// `BuilderError` can only mean a compiler bug.
pub(super) const POSITIONED: &str = "builder is positioned in a block";

/// Lowering state for one module.
pub(super) struct Lowerer<'ctx> {
    /// The platform: how extern structs cross to C depends on it.
    pub(super) target: super::Target,
    /// What the build adds for measuring or checking: simulated per-call
    /// costs (`LUGHA_CALL_COSTS=1`), the owner check (`LUGHA_RC_CHECK=1`).
    pub(super) instruments: super::Instruments,
    /// An optimized build, a release: `debug(x)` left in a dependency is
    /// just `x` there (the program's own is E0465 before codegen).
    pub(super) release: bool,
    /// The slots the function being lowered releases.
    pub(super) rc_slots: super::rc_slots::RcSlots,
    /// Closure environment drops made so far, for their names.
    pub(super) rc_envs: usize,
    pub(super) context: &'ctx Context,
    pub(super) module: Module<'ctx>,
    pub(super) builder: Builder<'ctx>,
    /// Every struct's fields in declaration order.
    pub(super) structs: Structs,
    /// Every enum's variants and payload types in declaration order.
    pub(super) enums: Enums,
    /// The landing pads made so far (`codegen::unwind`).
    pub(super) pads: super::unwind::Pads<'ctx>,
    /// A failure lowering a pad's `defer`s, reported when lowering ends.
    pub(super) pad_error: Option<CodegenError>,
    /// Every declared function, by key (`geometry.origin`).
    pub(super) functions: HashMap<String, Signature<'ctx>>,
    /// Under `lughac test`, the main file's tests to run, each with
    /// whether it is an integration test; `None` leaves every test out.
    pub(super) tests: Option<Vec<(String, bool)>>,
    /// The checker's type for every written type, by span.
    pub(super) annotations: HashMap<Span, Type>,
    /// Every method and associated function, by `Type.name`.
    pub(super) methods: HashMap<String, super::methods::Method<'ctx>>,
    /// Every concrete type the program uses (`Checked::used`).
    pub(super) used: Vec<Type>,
    /// Every generic function and method instance, by `key<args>`.
    pub(super) monos: HashMap<String, super::methods::Method<'ctx>>,
    /// The type parameters of the instance being lowered, and their types.
    pub(super) subst: HashMap<String, Type>,
    /// Whether loops and functions count down to preemption (`Checked::uses_tasks`).
    pub(super) uses_tasks: bool,
    /// Whether the program makes weak references, so every box carries
    /// a weak cell's word (`codegen::weak`).
    pub(super) uses_weak: bool,
    /// How externs with callbacks pass their parameters (`Checked::c_params`).
    pub(super) c_params: crate::check::CParams,
    /// The handles declared `pinned` (`Checked::pinned`).
    pub(super) pinned: HashSet<String>,
    /// C entries made so far, for `lugha_cfn_<n>`.
    pub(super) c_entries: usize,
    /// The global of each included `u8[]`, by its bytes' address.
    pub(super) include_globals: HashMap<usize, inkwell::values::PointerValue<'ctx>>,
    /// Every constant's global and type.
    pub(super) const_globals: HashMap<String, (inkwell::values::GlobalValue<'ctx>, Type)>,
    /// `lugha_const_init`, if the program has constants.
    pub(super) const_init: Option<FunctionValue<'ctx>>,
    /// See `Checked::impls`.
    pub(super) impls: crate::check::Impls,
    /// `impl f64 { … }` blocks' types (`Checked::impl_owners`).
    pub(super) impl_owners: HashMap<crate::span::Span, Type>,
    /// Every derive block (`Checked::derives`).
    pub(super) derives: crate::check::Derives,
    /// Dispatch tables and conversions between interfaces.
    pub(super) upcasts: super::upcast::Upcasts<'ctx>,
    /// Every interface's methods in order (`Checked::interfaces`).
    pub(super) interfaces: HashMap<String, InterfaceShape>,
    /// Closures emitted so far per enclosing symbol, for `lugha_closure_<f>.<n>`.
    pub(super) closure_counts: HashMap<String, usize>,
    /// The function being emitted, for appending basic blocks.
    pub(super) function: Option<FunctionValue<'ctx>>,
    /// String literals and the file name, emitted once each.
    pub(super) constants: Constants<'ctx>,
    /// Every module's source, for panic locations.
    pub(super) source: OwnedSource,
    /// The keys of `@caller_location` functions (`Checked::located`).
    pub(super) located: std::collections::HashSet<String>,
    /// Their declarations, which take the hidden place parameters.
    pub(super) located_functions: std::collections::HashSet<FunctionValue<'ctx>>,
    /// The marked function being lowered, with its place parameters.
    pub(super) location: Option<(FunctionValue<'ctx>, [BasicValueEnum<'ctx>; 3])>,
    /// In a body built from the MIR that takes its caller's place, that
    /// place as the MIR passes it, one string: where its copies are noted.
    pub(super) copy_place: Option<BasicValueEnum<'ctx>>,
    /// When the program is compiled in units, how this one links to the
    /// others (`codegen::unit_link`); `None` for a whole program.
    pub(super) unit: Option<UnitMode>,
}

/// How a unit of a program compiled in parts links to the others.
#[derive(Debug, Clone, Copy)]
pub(super) struct UnitMode {
    /// The main module's unit, which defines the constants, the interface
    /// tables and the C entries the others only declare.
    pub main: bool,
    /// Whether one of several equal definitions needs a comdat (Windows).
    pub comdats: bool,
}

impl Lowerer<'_> {
    /// Fills every constant, after the runtime starts and before any test or
    /// `main` runs.
    pub(super) fn call_const_init(&mut self) {
        if let Some(init) = self.const_init {
            self.builder.build_call(init, &[], "").expect(POSITIONED);
        }
    }
}

impl<'ctx> Lowerer<'ctx> {
    /// C's `size_t` on the target, in bytes: 4 or 8.
    pub(super) fn c_size_bytes(&self) -> u8 {
        u8::try_from(self.target.pointer_bytes()).expect("4 or 8")
    }

    /// The integer as wide as a pointer on the target: C's `uintptr_t` and
    /// `size_t`, `i32` on a 32-bit target, else `i64`.
    pub(super) fn usize_type(&self) -> inkwell::types::IntType<'ctx> {
        if self.target.pointer_bytes() == 4 {
            self.context.i32_type()
        } else {
            self.context.i64_type()
        }
    }

    /// Limits the process to the capability kinds in `params`, once they
    /// are made and before any of the program's code runs.
    pub(super) fn lock_down(&mut self, params: &[Type]) {
        let kinds = crate::check::lockdown_kinds(params);
        let function = self.runtime("lugha_rt_lockdown", &[Type::I64], None);
        let value = self.context.i64_type().const_int(kinds as u64, false);
        self.builder
            .build_call(function, &[value.into()], "")
            .expect(POSITIONED);
    }

    /// One value per parameter in `params`, in order: the arguments array
    /// for `string[]`, and for each capability the one `entry` is given
    /// (a test's stand-ins, or the real ones).
    pub(super) fn entry_arguments(
        &mut self,
        params: &[Type],
        entry: crate::check::Entry,
    ) -> Vec<BasicMetadataValueEnum<'ctx>> {
        let mut values = Vec::with_capacity(params.len());
        for param in params {
            let value = match param {
                Type::Array(_) => self.call_runtime_value("lugha_rt_args", &[], &[]),
                Type::Interface(key, _) | Type::Struct(key, _) => {
                    let make = crate::check::maker(key, entry)
                        .expect("checked: an entry takes only capabilities it can be given");
                    self.capability(make)
                }
                _ => unreachable!("checked: `main` takes only what the runtime supplies"),
            };
            values.push(self.entry_passed(param, value));
        }
        values
    }

    /// A fresh capability, made by the prelude function `make`.
    pub(super) fn capability(&mut self, make: &str) -> BasicValueEnum<'ctx> {
        let function = self
            .monos
            .get(make)
            .or_else(|| self.methods.get(make))
            .unwrap_or_else(|| panic!("checked: `{make}` is listed"))
            .signature
            .function;
        let site = self
            .builder
            .build_call(function, &[], "capability")
            .expect(POSITIONED);
        match site.try_as_basic_value() {
            ValueKind::Basic(value) => value,
            ValueKind::Instruction(_) => unreachable!("it returns the capability"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn main_returns_a_real_i32() {
        let ir = ir("fun main(): i32 { 2 + 3 * 4 }");
        assert!(ir.contains("define i32 @lugha_fn_main()"), "{ir}");
        assert!(ir.contains("define i32 @main(i32 %0, ptr %1)"), "{ir}");
        assert!(ir.contains("call i32 @lugha_fn_main()"), "{ir}");
        assert!(!ir.contains("trunc"), "no truncation in the C main: {ir}");
    }

    #[test]
    fn void_main_exits_with_zero() {
        let ir = ir("fun main() { }");
        assert!(ir.contains("define void @lugha_fn_main()"), "{ir}");
        assert!(ir.contains(", i32 101, i32 0"), "{ir}");
    }
}
