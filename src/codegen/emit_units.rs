//! Compiling a program in units (`codegen::units`) on several threads,
//! each unit in an LLVM context of its own, and reusing a unit's object
//! when its code hasn't changed: the debug build's way, where the time is
//! in LLVM and most of a program is the same from one build to the next.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use inkwell::context::Context;

use super::emit::{Cpu, Instruments, OptLevel, write_object};
use super::units::{UnitPlan, split};
use super::{CodegenError, ModuleSource, Target};
use crate::check::{Checked, Unit};

/// Where units' objects are kept between builds; lughac's driver gives
/// one, codegen only asks it.
pub trait UnitStore: Sync {
    /// Puts at `into` the object last made for unit `name` from code whose
    /// key is `key`, if it is still there; false if it isn't. The build
    /// links its own copy, so another build replacing the kept one at the
    /// same time can't take it away.
    fn reuse(&self, name: &str, key: u128, into: &Path) -> bool;

    /// Keeps `object`, just made for unit `name` from code whose key is
    /// `key`, for later builds.
    fn keep(&self, name: &str, key: u128, object: &Path);
}

/// A store that keeps nothing.
pub struct NoStore;

impl UnitStore for NoStore {
    fn reuse(&self, _: &str, _: u128, _: &Path) -> bool {
        false
    }

    fn keep(&self, _: &str, _: u128, _: &Path) {}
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
/// into `dir` unless `store` has it already.
///
/// # Errors
///
/// As [`super::emit_object_from_mir`], for the first unit that fails.
pub fn emit_units_from_mir(
    (units, checked): (&[Unit], &Checked),
    program: &crate::mir::Program,
    sources: &[ModuleSource],
    (cpu, target, costs): (Cpu, Target, Instruments),
    (dir, store, jobs): (&Path, &dyn UnitStore, usize),
) -> Result<UnitObjects, CodegenError> {
    // Read by every unit and changed by none: made once, here.
    let shared = super::program::shared(units, checked, program)?;
    let modules: Vec<String> = units.iter().map(|u| u.path.join(".")).collect();
    let mut plans = split(&modules, program);
    // The biggest first, so no thread is left with one at the end.
    plans.sort_by_key(|p| std::cmp::Reverse(p.home.len()));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Built)>> = Mutex::default();
    let build = |plan: &UnitPlan, i: usize| -> Built {
        let context = Context::create();
        let opts = (sources, target, costs, false);
        let part = Some((plan, target.is_windows(), &shared));
        let lowered = || super::program::lower(&context, (units, checked), program, opts, part);
        let module = crate::timing::stage("build LLVM IR", lowered)?;
        let key = key(
            module.write_bitcode_to_memory().as_slice(),
            (cpu, target, costs),
        );
        let path = dir.join(format!("unit{i}.o"));
        if store.reuse(&plan.name, key, &path) {
            return Ok((path, true));
        }
        write_object(
            &context,
            &module,
            (OptLevel::O0, true),
            (cpu, target),
            &path,
        )?;
        store.keep(&plan.name, key, &path);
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

/// What decides a unit's object: its IR before any pass (as bitcode,
/// which LLVM writes far faster than text), the target, the CPU level and
/// the instruments, folded into 128 bits. LLVM at `-O0` makes the same
/// object from the same IR and settings.
fn key(ir: &[u8], (cpu, target, costs): (Cpu, Target, Instruments)) -> u128 {
    let settings = format!("{cpu:?} {} {costs:?} O0\n", target.triple());
    fnv1a_128(settings.as_bytes().iter().chain(ir))
}

/// 128-bit FNV-1a: fast, and its spread is enough to tell one build's code
/// from another's (not a defence against anyone forging a collision).
fn fnv1a_128<'a>(bytes: impl Iterator<Item = &'a u8>) -> u128 {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    bytes.fold(OFFSET, |hash, &b| {
        (hash ^ u128::from(b)).wrapping_mul(PRIME)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_changes_with_the_code_and_each_setting() {
        let base = (Cpu::X86_64, Target::default(), Instruments::default());
        let k = key(b"define void @f()", base);
        assert_eq!(k, key(b"define void @f()", base));
        assert_ne!(k, key(b"define void @g()", base));
        assert_ne!(k, key(b"define void @f()", (Cpu::V3, base.1, base.2)));
        let costs = Instruments {
            call_costs: true,
            ..Instruments::default()
        };
        assert_ne!(k, key(b"define void @f()", (base.0, base.1, costs)));
    }

    #[test]
    fn fnv1a_128_matches_its_published_value() {
        // FNV-1a 128 of "a", from the algorithm's reference tables.
        assert_eq!(fnv1a_128(b"a".iter()), 0xd228cb696f1a8caf78912b704e4a8964);
    }
}
