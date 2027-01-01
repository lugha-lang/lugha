//! Lowering a source string, with the prelude, for the MIR's tests.

use super::{Program, Unsupported};
use crate::{check, lexer, parser};

/// `src` lexed, parsed and checked with the prelude, then lowered; `src`
/// must type-check.
pub fn lowered(src: &str) -> Result<Program, Unsupported> {
    lowered_as(src, false)
}

/// `src` as a shared library, which has no `main`, lowered; it must
/// type-check.
pub fn library(src: &str) -> Program {
    lowered_as(src, true).unwrap_or_else(|e| panic!("{src:?}: unsupported {e:?}"))
}

/// `src` as a test executable, whose roots are its tests, lowered; it
/// must type-check.
pub fn tested(src: &str) -> Program {
    lowered_with(src, check::check_tests, false)
        .unwrap_or_else(|e| panic!("{src:?}: unsupported {e:?}"))
}

/// [`lowered`], checked as a shared library's when `shared`.
fn lowered_as(src: &str, shared: bool) -> Result<Program, Unsupported> {
    let checking = if shared {
        check::check_shared
    } else {
        check::check_modules
    };
    lowered_with(src, checking, false)
}

/// `src` lowered with call costs simulated, which must succeed.
pub fn counting_calls(src: &str) -> Program {
    lowered_with(src, check::check_modules, true)
        .unwrap_or_else(|e| panic!("{src:?}: unsupported {e:?}"))
}

/// The checker's result for a program's units, or its errors.
type Checking = for<'a> fn(
    &[check::Unit<'a>],
) -> Result<
    (check::Checked, Vec<crate::diagnostic::Diagnostic>),
    Vec<crate::diagnostic::Diagnostic>,
>;

/// `src` checked by `checking`, then lowered, counting calls when
/// `counts_calls`.
fn lowered_with(src: &str, checking: Checking, counts_calls: bool) -> Result<Program, Unsupported> {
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
    let (checked, _) = checking(&units).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
    super::lower(&units, &checked, &modules, counts_calls)
}

/// `src` lowered, which must succeed.
pub fn bodies(src: &str) -> Program {
    lowered(src).unwrap_or_else(|e| panic!("{src:?}: unsupported {e:?}"))
}

/// What `src`'s `main` prints when interpreted, and its exit code.
pub fn ran(src: &str) -> (String, i32) {
    let bodies = bodies(src);
    for body in bodies.iter() {
        super::verify(body).unwrap_or_else(|e| panic!("{}: {e:?}", super::print(&bodies)));
    }
    let mut out = Vec::new();
    let code = match super::run(&bodies, &mut out, Default::default()) {
        Ok(code) => code,
        // A panic exits 101, as a compiled program does.
        Err(super::Stop::Panic(_)) => 101,
        Err(other) => panic!("{other:?}\n{}", super::print(&bodies)),
    };
    (String::from_utf8(out).expect("printed text is UTF-8"), code)
}

/// `src` lowered and printed without what every program taking a
/// `Console` lowers with it: the prelude's bodies and its consoles'
/// tables.
pub fn printed(src: &str) -> String {
    own(bodies(src))
}

/// [`printed`] for a program already lowered.
pub fn own(mut program: Program) -> String {
    program.bodies.retain(|b| !b.name.starts_with("$prelude."));
    program
        .tables
        .retain(|t| !t.name.ends_with(" as $prelude.Console"));
    super::print(&program)
}
