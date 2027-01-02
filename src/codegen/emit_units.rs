//! Compiling a program in units (`codegen::units`) on several threads,
//! each unit in an LLVM context of its own, and reusing a unit's object
//! when its code hasn't changed (`codegen::unit_key`), without lowering
//! it: the debug build's way, where the time is in LLVM and most of a
//! program is the same from one build to the next.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use inkwell::context::Context;

use super::emit::{Cpu, Instruments, OptLevel, write_object};
use super::unit_key::{Dep, Digests, ProgramPart, deps_of, fnv1a_128, key};
use super::units::{UnitPlan, split};
use super::{CodegenError, ModuleSource, Target};
use crate::check::{Checked, Unit};

/// What a kept object of a unit was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// Its key.
    pub key: u128,
    /// Its IR's hash, when it was made with the check on; else 0.
    pub ir: u128,
    /// The bodies its code defines or declares.
    pub deps: Vec<Dep>,
}

/// Where units' objects are kept between builds; lughac's driver gives
/// one, codegen only asks it.
pub trait UnitStore: Sync {
    /// What unit `name`'s kept object was made from, if one is kept.
    fn recall(&self, name: &str) -> Option<Made>;

    /// Puts at `into` the object last made for unit `name` from code whose
    /// key is `key`, if it is still there; false if it isn't. The build
    /// links its own copy, so another build replacing the kept one at the
    /// same time can't take it away.
    fn reuse(&self, name: &str, key: u128, into: &Path) -> bool;

    /// Keeps `object`, just made for unit `name` as `made` says, for later
    /// builds.
    fn keep(&self, name: &str, made: &Made, object: &Path);
}

/// A store that keeps nothing.
pub struct NoStore;

impl UnitStore for NoStore {
    fn recall(&self, _: &str) -> Option<Made> {
        None
    }

    fn reuse(&self, _: &str, _: u128, _: &Path) -> bool {
        false
    }

    fn keep(&self, _: &str, _: &Made, _: &Path) {}
}

/// The objects a program compiled in units gave, one per unit, and how
/// many of them were reused.
#[derive(Debug)]
pub struct UnitObjects {
    pub objects: Vec<PathBuf>,
    pub reused: usize,
}

/// A unit's object, and whether it was reused rather than made.
type Built = Result<(PathBuf, bool), CodegenError>;

/// The stack each unit's thread lowers on: codegen recurses over deeply
/// nested expressions, as the main thread does with its own stack.
const UNIT_STACK: usize = 64 << 20;

/// Compiles a checked program, lowered to the MIR, at `-O0` for `cpu` on
/// `target` in units, on up to `jobs` threads, writing each unit's object
/// into `dir` unless `store` has it already. `bases` are where each of
/// `units` starts among `sources`. With `check`, a unit reused is lowered
/// anyway and its IR compared with what its object was made from.
///
/// # Errors
///
/// As [`super::emit_object_from_mir`], for the first unit that fails; and
/// with `check`, [`CodegenError::Stale`] for a unit whose kept object
/// isn't what its code makes now.
pub fn emit_units_from_mir(
    (units, checked): (&[Unit], &Checked),
    program: &crate::mir::Program,
    (sources, bases): (&[ModuleSource], &[usize]),
    (cpu, target, costs): (Cpu, Target, Instruments),
    (dir, store, jobs, check): (&Path, &dyn UnitStore, usize, bool),
) -> Result<UnitObjects, CodegenError> {
    // Read by every unit and changed by none: made once, here.
    let shared = super::program::shared(units, checked, program)?;
    let opts = (sources, target, costs, false);
    let declarations = super::program::declarations_digest((units, checked), opts)?;
    let comdats = target.is_windows();
    let settings = (cpu, target, costs, comdats);
    let part = ProgramPart::new(
        (checked, program, &shared),
        (sources, &declarations),
        settings,
    );
    let modules: Vec<String> = units.iter().map(|u| u.path.join(".")).collect();
    let digests = Digests::new((program, &shared), (&modules, bases), sources);
    let mut plans = split(&modules, program);
    // The biggest first, so no thread is left with one at the end.
    plans.sort_by_key(|p| std::cmp::Reverse(p.home.len()));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Built)>> = Mutex::default();
    let build = |plan: &UnitPlan, i: usize| -> Built {
        let context = Context::create();
        let unit = Some((plan, comdats, &shared));
        let lower = || {
            let lowered = || super::program::lower(&context, (units, checked), program, opts, unit);
            crate::timing::stage("build LLVM IR", lowered)
        };
        let path = dir.join(format!("unit{i}.o"));
        if let Some(kept) = store.recall(&plan.name)
            && key(&part, plan, &kept.deps, &digests) == Some(kept.key)
            && store.reuse(&plan.name, kept.key, &path)
        {
            if check && kept.ir != 0 && ir_key(&lower()?) != kept.ir {
                return Err(CodegenError::Stale(plan.name.clone()));
            }
            return Ok((path, true));
        }
        let module = lower()?;
        let deps = deps_of(&module, &shared.by_symbol);
        let key =
            key(&part, plan, &deps, &digests).expect("a unit names only the program's bodies");
        let ir = if check { ir_key(&module) } else { 0 };
        write_object(
            &context,
            &module,
            (OptLevel::O0, true),
            (cpu, target),
            &path,
        )?;
        store.keep(&plan.name, &Made { key, ir, deps }, &path);
        Ok((path, false))
    };
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, plans.len().max(1)) {
            let spawned = std::thread::Builder::new()
                .stack_size(UNIT_STACK)
                .spawn_scoped(scope, || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(plan) = plans.get(i) else { break };
                        let done = build(plan, i);
                        // A worker that panicked mid-unit leaves the list
                        // whole: it only grows.
                        let mut all = results.lock().unwrap_or_else(|e| e.into_inner());
                        all.push((i, done));
                    }
                });
            // A thread the system refuses: the others, or this one after
            // them, take its units.
            if spawned.is_err() {
                break;
            }
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    if results.len() < plans.len() {
        // No thread could start: build here, one unit after another.
        let done: Vec<usize> = results.iter().map(|(i, _)| *i).collect();
        for (i, plan) in plans.iter().enumerate().filter(|(i, _)| !done.contains(i)) {
            results.push((i, build(plan, i)));
        }
    }
    // In the plans' order, so the link's arguments come out alike.
    results.sort_by_key(|(i, _)| *i);
    let mut objects = UnitObjects {
        objects: Vec::new(),
        reused: 0,
    };
    for (_, result) in results {
        let (object, reused) = result?;
        objects.reused += usize::from(reused);
        objects.objects.push(object);
    }
    Ok(objects)
}

/// A unit's IR before any pass, hashed (as bitcode, which LLVM writes
/// far faster than text): what the check compares.
fn ir_key(module: &inkwell::module::Module<'_>) -> u128 {
    fnv1a_128(module.write_bitcode_to_memory().as_slice().iter().copied())
}
