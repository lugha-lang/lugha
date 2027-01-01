//! Compiling from the MIR: the IR each construct becomes, and what isn't
//! compiled yet. The helpers and the basics are here; counting, strings
//! and arrays in `heap.rs`; `mut`, debug forms, numbers, closures and
//! interfaces in `values.rs`; the runtime's value operations in
//! `runtime.rs`; scopes and tasks in `tasks.rs`; channels and `select`
//! in `channels.rs`; actors in `actors.rs`; the system's calls in
//! `system.rs`; shields, handlers and pinning in `shields.rs`; the
//! places panics name in `places.rs`; views of C's memory and unions in
//! `views.rs`; functions C calls and held values in `exports.rs`.

mod actors;
mod channels;
mod exports;
mod externs;
mod heap;
mod places;
mod runtime;
mod shields;
mod system;
mod tasks;
mod values;
mod views;

use crate::codegen::{CodegenError, ModuleSource, Target, emit_ir_from_mir};
use crate::{check, lexer, parser};

/// `src`, with the prelude, lowered to MIR and compiled from it: its IR,
/// or why it isn't compiled.
pub(super) fn compiled(src: &str) -> Result<String, CodegenError> {
    compiled_for(src, Target::default())
}

/// [`compiled`] for `target`.
pub(super) fn compiled_for(src: &str, target: Target) -> Result<String, CodegenError> {
    compiled_as(src, (target, false))
}

/// `src` as a shared library, which has no `main`: its IR, which must
/// compile.
pub(super) fn library_ir(src: &str) -> String {
    compiled_as(src, (Target::default(), true)).unwrap_or_else(|e| panic!("{src:?}: {e}"))
}

/// [`compiled_for`], checked as a shared library's when `shared`.
fn compiled_as(src: &str, (target, shared): (Target, bool)) -> Result<String, CodegenError> {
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
    let units: Vec<check::Unit> = (modules.iter())
        .map(|m| check::Unit {
            path: &m.path,
            program: m.program.as_ref().expect("parsed"),
            imports: &m.imports,
            ffi_denied: m.ffi_denied.as_deref(),
            package: m.package.as_deref(),
            origin: check::Origin::of(m),
        })
        .collect();
    let checking = if shared {
        check::check_shared
    } else {
        check::check_modules
    };
    let (checked, _) = checking(&units).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
    let program = crate::mir::lower(&units, &checked, &modules, false)
        .unwrap_or_else(|e| panic!("{src:?}: unsupported {e:?}"));
    let names: Vec<String> = (modules.iter())
        .map(|m| m.file.to_string_lossy().into_owned())
        .collect();
    let sources: Vec<ModuleSource> = (modules.iter().zip(&names))
        .map(|(m, name)| ModuleSource {
            name,
            base: m.base,
            text: &m.text,
        })
        .collect();
    emit_ir_from_mir(
        &units,
        &checked,
        &program,
        &sources,
        (target, Default::default()),
    )
}

/// `src`'s IR, which must compile.
pub(super) fn ir(src: &str) -> String {
    compiled(src).unwrap_or_else(|e| panic!("{src:?}: {e}"))
}

/// The definition of `lugha_fn_<name>` in `ir`.
pub(super) fn function<'a>(ir: &'a str, name: &str) -> &'a str {
    let head = format!("@lugha_fn_{name}(");
    let start = (ir.match_indices("\ndefine "))
        .map(|(i, _)| i + 1)
        .find(|&i| ir[i..].lines().next().is_some_and(|l| l.contains(&head)))
        .unwrap_or_else(|| panic!("no `{name}` defined in {ir}"));
    let end = start + ir[start..].find("\n}").expect("its end");
    &ir[start..end]
}

#[test]
fn integer_arithmetic_is_checked_and_panics() {
    let ir = ir("fun add(a: i32, b: i32): i32 = a + b;\nfun main(): i32 { add(2, 3) }");
    let add = function(&ir, "add");
    assert!(add.contains("@llvm.sadd.with.overflow.i32"), "{add}");
    assert!(add.contains("@lugha_rt_panic"), "{add}");
}

#[test]
fn a_loop_is_blocks_and_branches() {
    let ir = ir("fun main(): i32 {\n    let mut i = 0;\n    while i < 10 { i += 1; }\n    0\n}");
    let main = function(&ir, "main");
    assert!(main.contains("icmp slt i64"), "{main}");
    assert!(main.contains("br i1"), "{main}");
}

#[test]
fn a_direct_call_calls_the_bodys_symbol() {
    let ir = ir("fun one(): i64 = 1;\nfun main(): i32 { let x = one(); 0 }");
    assert!(
        function(&ir, "main").contains("call i64 @lugha_fn_one()"),
        "{ir}"
    );
}

#[test]
fn structs_use_codegens_layout() {
    let src = "struct P { x: i64, on: bool }\n\
               fun main(): i32 { let p = P { x: 1, on: true }; if p.on { 0 } else { 1 } }";
    let ir = ir(src);
    assert!(ir.contains("%P = type { i64, i8 }"), "{ir}");
}

#[test]
fn a_match_switches_on_the_tag() {
    let src = "enum E { A, B(i64) }\n\
               fun f(e: E): i64 { match e { .A => 0, .B(n) => n } }\n\
               fun main(): i32 { let x = f(E.B(2)); 0 }";
    let ir = ir(src);
    assert!(function(&ir, "f").contains("switch i32"), "{ir}");
}

#[test]
fn printing_calls_through_the_console_whose_real_one_calls_the_runtime() {
    let ir = ir("fun main(console: Console) { console.println(3); }");
    let main = function(&ir, "main");
    // The console's `println`, through its table, with a `Display` box.
    assert!(main.contains("getelementptr inbounds nuw { ptr,"), "{main}");
    assert!(main.contains("@lugha_rt_rc_alloc("), "{main}");
    assert!(!main.contains("@lugha_rt_print_"), "{main}");
    // `main`'s console is the one the prelude's `$console()` makes.
    assert!(
        ir.contains("call void @\"lugha_fn_$prelude/$console\"(ptr sret"),
        "{ir}"
    );
    let head = "define internal void @\"lugha_fn_$prelude/$Console.println@Console\"(";
    let real = &ir[ir.find(head).unwrap_or_else(|| panic!("{ir}"))..];
    let real = &real[..real.find("\n}").expect("its end")];
    for call in [
        "@lugha_rt_print_begin",
        "@lugha_rt_print_str",
        "@lugha_rt_print_newline",
        "@lugha_rt_print_end",
    ] {
        assert!(real.contains(call), "{call}: {real}");
    }
}

#[test]
fn the_preludes_functions_are_internal_and_the_programs_own_are_not() {
    let src = "fun first(s: string): string = s.split(\" \")[0];\n\
               fun main(console: Console) { console.println(first(\"a b\")); }";
    let ir = ir(src);
    assert!(ir.contains("define ptr @lugha_fn_first("), "{ir}");
    assert!(
        ir.contains("define internal ptr @\"lugha_fn_$prelude/"),
        "{ir}"
    );
    let external = ir
        .lines()
        .filter(|l| l.starts_with("define ") && l.contains("$prelude/"));
    assert_eq!(
        external.filter(|l| !l.contains(" internal ")).count(),
        0,
        "{ir}"
    );
}

#[test]
fn a_struct_is_passed_as_a_pointer_and_copied_in() {
    let src = "struct P { x: i64, y: i64 }\n\
               fun sum(p: P): i64 = p.x + p.y;\n\
               fun main(console: Console) { console.println(sum(P { x: 1, y: 2 })); }";
    let ir = ir(src);
    assert!(ir.contains("define i64 @lugha_fn_sum(ptr %0)"), "{ir}");
    assert!(function(&ir, "sum").contains("@llvm.memcpy"), "{ir}");
    assert!(!function(&ir, "main").contains("load %P"), "{ir}");
}

/// The IR of `main`'s body after interface `Shape`, for `Sq` and `i64`.
pub(super) fn shapes(main: &str) -> String {
    ir(&format!(
        "interface Shape {{ fun area(self): i64; fun grow(mut self, k: i64); }}\n\
         struct Sq {{ s: i64 }}\n\
         impl Shape for Sq {{ fun area(self): i64 = self.s * self.s; fun grow(mut self, k: i64) {{ self.s *= k; }} }}\n\
         impl Shape for i64 {{ fun area(self): i64 = self; fun grow(mut self, k: i64) {{ self *= k; }} }}\n\
         fun main(console: Console) {{ {main} }}"
    ))
}
