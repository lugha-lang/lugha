//! Codegen — lowers a checked program's MIR to LLVM IR and native object
//! files. `program.rs` declares every body and walks each with an
//! `Emitter` (`body.rs`), the one body's state, over the `Lowerer`, which
//! holds the module's layouts, symbols and runtime calls.
//!
//! Every type comes from the checker's table; codegen never infers one.
//! Does not link — see `crate::link`.

mod actor_start;
mod actors;
mod arguments;
mod arith;
mod array;
mod assertions;
mod bits;
mod body;
mod c_abi;
mod c_abi_arm;
mod c_abi_arm32;
mod c_abi_wasm;
mod c_abi_win;
mod c_arrays;
mod c_calls;
mod c_ints;
mod c_layout;
mod c_stack;
mod call_costs;
mod callbacks;
mod cast;
mod channels;
mod cleanup_pads;
mod closures;
mod conditional;
mod construct;
mod consts;
mod control;
mod conversions;
mod copy;
mod cow;
mod cycles;
mod debug;
mod declare;
mod defaults;
mod derive_pairs;
mod dispatch;
mod emit;
mod emit_units;
mod enums;
mod equality;
mod export_bytes;
mod exports;
mod expr;
mod externs;
mod float_ops;
mod format;
mod frames;
mod fun_interfaces;
mod fun_values;
mod function;
mod gaps;
mod growth;
mod hashing;
mod heap;
mod heap_ops;
mod held;
mod hoist;
mod impls;
mod includes;
mod input;
mod instances;
mod int_checked;
mod int_methods;
mod interfaces;
mod invoke;
mod io;
mod iterators;
mod located;
mod lower;
mod lower_setup;
mod matching;
mod methods;
mod net;
mod numbers;
mod operators;
mod or_patterns;
mod os;
mod out_params;
mod patterns;
mod places;
mod printing;
mod program;
mod rc;
mod rc_at;
mod rc_objects;
mod rc_slots;
mod rebuild;
mod refs;
mod runtime;
mod scope;
mod scope_failures;
mod select;
mod source;
mod spawned_callbacks;
mod split;
mod split_leaves;
mod split_params;
mod sret;
mod stmt;
mod structs;
mod swap;
mod symbols;
mod system;
mod targets;
mod task_handles;
mod task_ops;
mod task_scopes;
mod tasks;
mod test_main;
mod text;
mod through_index;
mod tuples;
mod types;
mod unit_key;
mod unit_link;
mod units;
mod unwind;
mod upcast;
mod upcasts;
mod value;
mod values;
mod views;
mod weak;

#[cfg(test)]
mod tests;

pub use self::c_layout::{CLayout, c_layout};
pub use self::emit::{Cpu, Instruments, OptLevel, emit_ir_from_mir, emit_object_from_mir};
pub use self::emit_units::{Made, NoStore, UnitObjects, UnitStore, emit_units_from_mir};
pub use self::program::gap as mir_gap;
pub use self::targets::{Arch, Target};
pub use self::unit_key::Dep;

/// The source file being compiled, for panic locations.
#[derive(Debug, Clone, Copy)]
pub struct SourceInfo<'a> {
    /// The path as given on the command line.
    pub name: &'a str,
    /// The file's text.
    pub text: &'a str,
}

/// One module's source for panic locations: its name, where it starts in
/// the program's one offset space, and its text.
#[derive(Debug, Clone, Copy)]
pub struct ModuleSource<'a> {
    /// The name diagnostics use for the file.
    pub name: &'a str,
    /// The offset of its first byte.
    pub base: usize,
    /// The file's text.
    pub text: &'a str,
}

impl SourceInfo<'_> {
    /// 1-based line and byte column of `offset`.
    pub(crate) fn line_col(&self, offset: usize) -> (usize, usize) {
        let before = &self.text.as_bytes()[..offset.min(self.text.len())];
        let line_start = before
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        (
            before.iter().filter(|&&b| b == b'\n').count() + 1,
            before.len() - line_start + 1,
        )
    }
}

/// Why codegen could not produce output. None of these are the user's
/// mistake, so the driver reports them with exit code 2.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodegenError {
    /// The generated module is invalid — a compiler bug.
    #[error("generated LLVM IR failed verification (compiler bug): {0}")]
    Verify(String),
    /// LLVM could not set up the target, run passes, or write the object file.
    #[error("could not emit object code: {0}")]
    Emit(String),
    /// The program uses something compiling from the MIR doesn't cover
    /// yet: a limitation of lughac, not a mistake in the program.
    #[error("not compiled from the MIR yet: {0}")]
    NotFromMir(String),
    /// A unit's kept object isn't what its code makes now, though its key
    /// said it was (`LUGHA_UNITS_CHECK=1`) — a compiler bug.
    #[error("unit `{0}` was reused, but its code has changed (compiler bug)")]
    Stale(String),
}

#[cfg(test)]
pub(crate) mod test_util {
    use crate::{check, lexer, parser};

    /// The IR for `src`, which must lex, parse, type-check, lower to the
    /// MIR and compile, with the prelude as every program has it (`==` on
    /// a struct comes from it).
    /// Calls that unwind to a landing pad (`invoke`) read as plain calls:
    /// tests check what is called, `ir_raw` how.
    pub fn ir(src: &str) -> String {
        calls(ir_in(
            src,
            (super::Target::default(), Default::default()),
            false,
        ))
    }

    /// `ir` (counting is how every program is lowered).
    pub fn ir_rc(src: &str) -> String {
        ir(src)
    }

    /// `ir`, with the simulated per-call costs.
    pub fn ir_calls(src: &str) -> String {
        let costs = super::Instruments {
            call_costs: true,
            ..Default::default()
        };
        calls(ir_in(src, (super::Target::default(), costs), false))
    }

    /// `ir`, built for the owner check.
    pub fn ir_rc_check(src: &str) -> String {
        let costs = super::Instruments {
            rc_check: true,
            ..Default::default()
        };
        calls(ir_in(src, (super::Target::default(), costs), false))
    }

    /// The IR for `src` exactly as lowered, invokes and all.
    pub fn ir_raw(src: &str) -> String {
        ir_in(src, (super::Target::default(), Default::default()), false)
    }

    /// The IR for `src` lowered for `target`.
    pub fn ir_for(src: &str, target: super::Target) -> String {
        ir_in(src, (target, Default::default()), false)
    }

    /// The IR of `src` built for `lughac test`.
    pub fn test_ir(src: &str) -> String {
        ir_in(src, (super::Target::default(), Default::default()), true)
    }

    /// `ir` with every `invoke` written as a `call`.
    fn calls(ir: String) -> String {
        ir.replace(" invoke ", " call ")
            .replace("= invoke ", "= call ")
    }

    /// `src` with the prelude, checked (as tests when `tests`), lowered to
    /// the MIR and compiled for `target` with `costs`.
    fn ir_in(
        src: &str,
        (target, costs): (super::Target, super::Instruments),
        tests: bool,
    ) -> String {
        let (tokens, _) = lexer::lex(src).expect("test source lexes");
        let (mut program, _) = parser::parse(&tokens).expect("test source parses");
        crate::modules::impls::name_impls(&mut program, "");
        let main = crate::modules::Module {
            path: Vec::new(),
            file: "test.la".into(),
            base: 0,
            text: src.to_string(),
            program: Some(program),
            package: None,
            folder: None,
            imports: Vec::new(),
            ffi_denied: None,
        };
        let mut modules = vec![main];
        let mut errors = Vec::new();
        crate::modules::with_prelude(&mut modules, &mut errors);
        assert!(errors.is_empty(), "the prelude parses: {errors:?}");
        let units: Vec<check::Unit> = modules
            .iter()
            .map(|m| check::Unit {
                path: &m.path,
                program: m.program.as_ref().expect("parsed"),
                imports: &m.imports,
                ffi_denied: m.ffi_denied.as_deref(),
                package: m.package.as_deref(),
                origin: check::Origin::of(m),
            })
            .collect();
        let checking = if tests {
            check::check_tests
        } else {
            check::check_modules
        };
        let (checked, _) = checking(&units).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
        let mir = crate::mir::lower(&units, &checked, &modules, costs.call_costs)
            .unwrap_or_else(|e| panic!("{src:?}: unsupported {e:?}"));
        let names: Vec<String> = modules
            .iter()
            .map(|m| m.file.to_string_lossy().into_owned())
            .collect();
        let sources: Vec<super::ModuleSource> = modules
            .iter()
            .zip(&names)
            .map(|(m, name)| super::ModuleSource {
                name,
                base: m.base,
                text: &m.text,
            })
            .collect();
        super::emit_ir_from_mir(&units, &checked, &mir, &sources, (target, costs))
            .unwrap_or_else(|e| panic!("{src:?}: {e}"))
    }
}
