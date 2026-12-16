//! Compiling from the MIR: the IR each construct becomes, and what isn't
//! compiled yet.

use crate::codegen::{CodegenError, ModuleSource, Target, emit_ir_from_mir};
use crate::{check, lexer, parser};

/// `src`, with the prelude, lowered to MIR and compiled from it: its IR,
/// or why it isn't compiled.
fn compiled(src: &str) -> Result<String, CodegenError> {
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
    let (checked, _) = check::check_modules(&units).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
    let program = crate::mir::lower(&units, &checked, &modules)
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
        &checked,
        &program,
        &sources,
        (Target::default(), Default::default()),
    )
}

/// `src`'s IR, which must compile.
fn ir(src: &str) -> String {
    compiled(src).unwrap_or_else(|e| panic!("{src:?}: {e}"))
}

/// The definition of `lugha_fn_<name>` in `ir`.
fn function<'a>(ir: &'a str, name: &str) -> &'a str {
    let head = format!("@lugha_fn_{name}(");
    let start = (ir.match_indices("\ndefine "))
        .map(|(i, _)| i + 1)
        .find(|&i| ir[i..].lines().next().is_some_and(|l| l.contains(&head)))
        .unwrap_or_else(|| panic!("no `{name}` defined in {ir}"));
    let end = start + ir[start..].find("\n}").expect("its end");
    &ir[start..end]
}

/// Why `src` isn't compiled from the MIR.
fn gap(src: &str) -> String {
    match compiled(src) {
        Err(CodegenError::NotFromMir(what)) => what,
        other => panic!("{src:?} compiled: {other:?}"),
    }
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
fn printing_calls_the_runtime_as_codegen_does() {
    let ir = ir("fun main(console: Console) { console.println(3); }");
    let main = function(&ir, "main");
    for call in [
        "@lugha_rt_print_begin",
        "@lugha_rt_print_i64",
        "@lugha_rt_print_newline",
        "@lugha_rt_print_end",
    ] {
        assert!(main.contains(call), "{call}: {main}");
    }
}

#[test]
fn counting_is_not_compiled_yet() {
    assert_eq!(
        gap("fun main(console: Console) {\n    let n = 3;\n    console.println(\"n is {n}\");\n}"),
        "a value's text (`to_string`, interpolation)"
    );
    let src = "fun keep(s: string): string = s;\n\
               fun main(console: Console) { let t = keep(\"a\"); console.println(t); }";
    assert!(gap(src).contains("counting"), "{}", gap(src));
}

#[test]
fn arrays_and_closures_are_not_compiled_yet() {
    assert_eq!(
        gap("fun main(): i32 { let xs = [1, 2]; 0 }"),
        "a value of type array"
    );
    let src = "fun main(): i32 { let k = 2; let f = fun(x: i64): i64 = x * k; let y = f(1); 0 }";
    assert!(gap(src).contains("function value"), "{}", gap(src));
}
