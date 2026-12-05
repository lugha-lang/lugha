//! The checker's entry points: a program, a program's tests, and a shared
//! library's exports.

use super::{Unit, check_with, run_with};
use crate::check::api::Api;
use crate::check::facts::Facts;
use crate::check::{Checked, Checker, Instance, Type};
use crate::diagnostic::{Diagnostic, Severity};

/// What the checker, monomorphization and the type tables give a program.
type Run = (Checker, Vec<Instance>, Vec<Type>, Vec<Type>);

/// Every check of `units` up to codegen's tables, then the whole-program
/// ones: what `realtime` callbacks reach and, `hostless`, what a module
/// with no host's exports reach. `tests` checks the tests too; `library`
/// checks as a shared library's.
///
/// # Errors
///
/// Every diagnostic found (errors and warnings) when there is at least one error.
pub(super) fn sound(
    units: &[Unit],
    tests: bool,
    (library, hostless): (bool, bool),
) -> Result<Run, Vec<Diagnostic>> {
    let (mut checker, monos, layouts, used) = run_with(units, tests, library);
    let realtime = crate::check::realtime::check(units, &checker);
    checker.diagnostics.extend(realtime);
    let failed = |c: &Checker| c.diagnostics.iter().any(|d| d.severity == Severity::Error);
    // Only for a program that is otherwise sound: its calls are known.
    if hostless && !failed(&checker) {
        let found = crate::check::hostless::check(units, &checker);
        checker.diagnostics.extend(found);
    }
    let elements = crate::check::views::plain_elements(&checker);
    checker.diagnostics.extend(elements);
    if failed(&checker) {
        return Err(checker.diagnostics);
    }
    Ok((checker, monos, layouts, used))
}

/// Type-checks a program, its tests included, as `lughac facts` does, and
/// gives what each of its functions takes, does and reaches.
///
/// # Errors
///
/// As [`check_modules`].
pub fn check_facts(units: &[Unit]) -> Result<(Facts, Vec<Diagnostic>), Vec<Diagnostic>> {
    let (checker, ..) = sound(units, true, (false, false))?;
    let facts = crate::check::facts::collect(units, &checker);
    Ok((facts, checker.diagnostics))
}

/// Type-checks a package's modules as `lughac test` checks them, and gives
/// the public API of those of package `package`.
///
/// # Errors
///
/// As [`check_modules`].
pub fn check_api(units: &[Unit], package: &str) -> Result<(Api, Vec<Diagnostic>), Vec<Diagnostic>> {
    let (checker, _, layouts, _) = sound(units, true, (false, false))?;
    let mut api = crate::check::api::collect(units, &checker, package);
    (api.structs, api.enums) = checker.tables(&layouts);
    Ok((api, checker.diagnostics))
}

/// Type-checks a whole program of modules, the main file first.
///
/// # Errors
///
/// Every diagnostic found (errors and warnings) when there is at least one error.
pub fn check_modules(units: &[Unit]) -> Result<(Checked, Vec<Diagnostic>), Vec<Diagnostic>> {
    check_with(units, None, (false, false))
}

/// [`check_modules`] for `lughac test`: the main file
/// needs no `main`, and [`Checked::tests`] lists its tests.
///
/// # Errors
///
/// As [`check_modules`].
pub fn check_tests(units: &[Unit]) -> Result<(Checked, Vec<Diagnostic>), Vec<Diagnostic>> {
    check_test_roots(units, 1)
}

/// [`check_tests`] for a program of several roots, the first `roots`
/// units: every root's tests are listed, in order.
///
/// # Errors
///
/// As [`check_modules`].
pub fn check_test_roots(
    units: &[Unit],
    roots: usize,
) -> Result<(Checked, Vec<Diagnostic>), Vec<Diagnostic>> {
    check_with(units, Some(roots), (false, false))
}

/// [`check_modules`] for `lughac build --shared`: the main file has no
/// `main` (E0338), and at least one function C calls by name.
///
/// # Errors
///
/// As [`check_modules`].
pub fn check_shared(units: &[Unit]) -> Result<(Checked, Vec<Diagnostic>), Vec<Diagnostic>> {
    check_with(units, None, (true, false))
}

/// [`check_shared`] for a WebAssembly module with no host: no export may
/// reach a task, a channel, a wait, printing, the operating system, or C
/// that blocks or calls back later (E0515).
///
/// # Errors
///
/// As [`check_modules`].
pub fn check_hostless(units: &[Unit]) -> Result<(Checked, Vec<Diagnostic>), Vec<Diagnostic>> {
    check_with(units, None, (true, true))
}
