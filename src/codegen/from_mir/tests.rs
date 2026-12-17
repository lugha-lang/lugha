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
fn a_string_is_retained_and_released_through_the_runtime() {
    let src = "fun keep(s: string): string = s;\n\
               fun main(console: Console) { let t = keep(\"a\"); console.println(t); }";
    let main = ir(src);
    let main = function(&main, "main");
    assert!(main.contains("@lugha_rc_dec"), "{main}");
}

#[test]
fn a_struct_is_released_field_by_field_and_except_retains_first() {
    let src = "struct Pair { a: string, b: string }\n\
               fun make(n: i64): Pair = Pair { a: \"a{n}\", b: \"b{n}\" };\n\
               fun first(p: Pair): string = p.a;\n\
               fun main(console: Console) { console.println(first(make(1))); }";
    let ir = ir(src);
    // Quoted: the name has a `$`.
    let start = ir
        .find("define ptr @\"lugha_fn_first/$own\"")
        .expect("defined");
    let first = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    let retain = first.find("@lugha_rc_inc").expect("the part retained");
    let release = first
        .find("@lugha_rc_release_at_4Pair")
        .expect("the pair released");
    assert!(retain < release, "{first}");
}

const DEEP: &str = "fun inner(n: i64): i64 {
    let held = \"inner {n}\";
    if n > 0 { panic(\"deep\"); }
    if held == \"\" { 0 } else { n }
}
fun outer(n: i64): i64 {
    let held = \"outer {n}\";
    let r = inner(n);
    if held == \"\" { r } else { r + 1 }
}
fun main(console: Console) { console.println(outer(1)); }";

#[test]
fn a_call_where_a_panic_may_start_unwinds_to_its_cleanup_block() {
    let ir = ir(DEEP);
    let outer = function(&ir, "outer");
    assert!(outer.contains("invoke i64 @lugha_fn_inner"), "{outer}");
    assert!(outer.contains("landingpad"), "{outer}");
    assert!(outer.contains("resume"), "{outer}");
    // Making the string can't panic: it unwinds to no cleanup, which
    // would let go of a string not held yet.
    assert!(
        outer.contains("call ptr @lugha_rt_to_string_i64"),
        "{outer}"
    );
    let inner = function(&ir, "inner");
    assert!(inner.contains("@lugha_rt_panic"), "{inner}");
}

#[test]
fn a_cleanup_blocks_own_release_is_a_plain_call() {
    let ir = ir(DEEP);
    let outer = function(&ir, "outer");
    assert!(!outer.contains("invoke void @lugha_rc"), "{outer}");
}

#[test]
fn strings_are_joined_and_made_as_codegen_does() {
    let ir =
        ir("fun main(console: Console) {\n    let n = 3;\n    console.println(\"n is {n}\");\n}");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_to_string_i64"), "{main}");
    assert!(main.contains("@lugha_rt_str_concat"), "{main}");
}

#[test]
fn a_panic_built_at_run_time_keeps_its_place_in_its_text() {
    let src = "fun main(console: Console) {\n    let n = 3;\n    panic(\"n is {n}\");\n}";
    let main = ir(src);
    let main = function(&main, "main");
    assert!(main.contains("@lugha_rt_panic_text"), "{main}");
}

#[test]
fn an_array_literal_allocates_and_stores_each_element() {
    let ir = ir("fun main(console: Console) { let xs = [7, 8, 9]; console.println(xs[1]); }");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_rc_alloc("), "{main}");
    assert!(main.contains("store i64 7"), "{main}");
    assert!(main.contains("store i64 9"), "{main}");
}

#[test]
fn an_index_is_bounds_checked() {
    let ir = ir("fun main(console: Console) { let xs = [7, 8]; console.println(xs[1]); }");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_panic_bounds("), "{main}");
    assert!(main.contains("icmp ult i64"), "{main}");
}

#[test]
fn a_write_through_an_index_makes_the_array_its_own_and_a_read_does_not() {
    let read = ir("fun main(console: Console) { let xs = [7, 8]; console.println(xs[0]); }");
    assert!(!function(&read, "main").contains("cow.clone"), "{read}");
    let write = ir("fun main(console: Console) {\n\
                    let mut xs = [7, 8];\n    xs[0] = 1;\n    console.println(xs[0]);\n}");
    let main = function(&write, "main");
    let own = main.find("cow.clone").expect("the write owns the array");
    let store = main.find("store i64 1").expect("the element is stored");
    assert!(own < store, "{main}");
}

#[test]
fn push_owns_the_array_then_grows_it_when_full() {
    let ir = ir(
        "fun main(console: Console) {\n    let mut xs = [1];\n    xs.push(2);\n    console.println(xs[1]);\n}",
    );
    let main = function(&ir, "main");
    let own = main.find("cow.clone").expect("push owns the array");
    let grow = main.find("@lugha_rt_array_grow(").expect("push grows");
    assert!(own < grow, "{main}");
}

#[test]
fn a_box_is_made_and_read_with_codegens_layout() {
    let src = "fun main(console: Console) {\n    let r = Ref.new(1);\n    r.set(2);\n    console.println(r.get());\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_rc_alloc("), "{main}");
    assert!(main.contains("store i64 2"), "{main}");
}

#[test]
fn a_boxed_tail_is_allocated_and_read_through() {
    let src = "enum L { Nil, Cons(i64, L) }\n\
               fun head(l: L): i64 { match l { .Nil => 0, .Cons(_, .Cons(x, _)) => x, .Cons(x, _) => x } }\n\
               fun main(console: Console) { console.println(head(L.Cons(1, L.Cons(2, L.Nil)))); }";
    let ir = ir(src);
    assert!(
        function(&ir, "main").contains("@lugha_rt_rc_alloc(i64 24,"),
        "{ir}"
    );
    assert!(function(&ir, "head").contains("load ptr"), "{ir}");
}

#[test]
fn release_except_through_a_box_checks_whether_the_box_is_shared() {
    let src = "enum L { Nil, Cons(i64, L) }\n\
               fun main(console: Console) {\n\
                   let mut l = L.Cons(1, L.Cons(2, L.Nil));\n\
                   let mut total = 0;\n\
                   let mut more = true;\n\
                   while more {\n\
                       match l {\n\
                           .Cons(x, rest) => { total += x; l = rest; }\n\
                           .Nil => { more = false; }\n\
                       }\n\
                   }\n\
                   console.println(total);\n\
               }";
    let main = ir(src);
    let main = function(&main, "main");
    assert!(main.contains("except.alone"), "{main}");
    assert!(main.contains("@lugha_rt_rc_set_drop("), "{main}");
}

#[test]
fn weak_references_and_upcasts_are_not_compiled_yet() {
    let weak = "fun main(): i32 { let r = Ref.new(1); let w = Weak.new(r); 0 }";
    assert_eq!(gap(weak), "a value of type weak reference");
    let up = "interface Named { fun name(self): string; }\n\
              interface Shape: Named { fun area(self): i64; }\n\
              struct Sq { s: i64 }\n\
              impl Named for Sq { fun name(self): string = \"sq\"; }\n\
              impl Shape for Sq { fun area(self): i64 = self.s * self.s; }\n\
              fun main(console: Console) { let s: Shape = Sq { s: 2 }; let n: Named = s; console.println(n.name()); }";
    assert_eq!(gap(up), "an interface value as an interface it extends");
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

#[test]
fn a_mut_parameter_is_the_callers_place() {
    let src = "fun bump(mut n: i64) { n += 1; }\n\
               fun main(console: Console) {\n    let mut x = 1;\n    bump(mut x);\n    console.println(x);\n}";
    let ir = ir(src);
    let bump = function(&ir, "bump");
    assert!(
        bump.contains("define void @lugha_fn_bump(ptr %0)"),
        "{bump}"
    );
    assert!(bump.contains("store i64 %value, ptr %0"), "{bump}");
    assert!(
        function(&ir, "main").contains("call void @lugha_fn_bump(ptr %_"),
        "{ir}"
    );
}

#[test]
fn a_mut_argument_makes_an_array_on_its_way_the_callers_own() {
    let src = "fun add(mut items: i64[], x: i64) { items.push(x); }\n\
               fun main(console: Console) {\n    let mut rows = [[1], [2]];\n    let other = rows;\n    add(mut rows[0], 2);\n    console.println(other.len);\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    let (before, _) = (main.split_once("@lugha_fn_add(ptr %element"))
        .unwrap_or_else(|| panic!("passes the element's address: {main}"));
    assert!(before.contains("cow.clone"), "{main}");
}

#[test]
fn a_debug_form_is_built_from_the_mirs_shapes() {
    let src = "struct P { x: i64, s: string }\n\
               fun main(console: Console) { console.println(P { x: 1, s: \"a\" }.debug()); }";
    let ir = ir(src);
    assert!(ir.contains("define internal ptr @lugha_mir_debug_"), "{ir}");
    assert!(ir.contains("@lugha_rt_str_quote"), "{ir}");
}

#[test]
fn a_mut_bool_field_passes_its_address() {
    let src = "struct S { on: bool }\n\
               fun flip(mut b: bool) { b = !b; }\n\
               fun main(console: Console) { let mut s = S { on: true }; flip(mut s.on); console.println(s.on); }";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_fn_flip(ptr %field"), "{main}");
}

#[test]
fn joining_arrays_makes_a_new_array_holding_each_element() {
    let src = "fun main(console: Console) { let xs = [\"a\"] + [\"b\"]; console.println(xs[1]); }";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert_eq!(
        main.matches("call ptr @lugha_rt_rc_alloc").count(),
        3,
        "{main}"
    );
    assert!(main.contains("joined.len"), "{main}");
}

#[test]
fn a_constant_is_a_global_filled_before_main() {
    let src = "const NAME: string = \"x\";\n\
               fun main(console: Console) { console.println(NAME); }";
    let ir = ir(src);
    let start = ir.find("define void @lugha_const_init()").expect(&ir);
    let init = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    assert!(init.contains("@\"lugha_fn_$const/NAME\"()"), "{init}");
    assert!(init.contains("@lugha_rt_rc_freeze_start"), "{init}");
    assert!(
        function(&ir, "main").contains("load ptr, ptr @lugha_const_NAME"),
        "{ir}"
    );
}

#[test]
fn a_numbers_methods_use_codegens_intrinsics() {
    let src = "fun main(console: Console) {\n    let a: u8 = 250;\n    \
               console.println(\"{a.wrapping_add(9)} {a.checked_add(9).debug()} {a.saturating_mul(2)} {a.rotate_left(3)} {a.count_ones()}\");\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    for intrinsic in [
        "@llvm.uadd.with.overflow.i8",
        "@llvm.fshl.i8",
        "@llvm.ctpop.i8",
    ] {
        assert!(main.contains(intrinsic), "{intrinsic}: {main}");
    }
}

#[test]
fn a_rounding_that_doesnt_fit_panics() {
    let src = "fun main(console: Console) { let x = 300.5; console.println(x.round<u8>()); }";
    let ir = ir(src);
    assert!(ir.contains("conversion out of range"), "{ir}");
}

#[test]
fn a_named_function_as_a_value_is_its_wrapper_and_no_environment() {
    let src = "fun inc(x: i64): i64 = x + 1;\n\
               fun main(console: Console) { let f = inc; console.println(f(1)); }";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("store ptr @\"lugha_fn_$ref/inc\""), "{main}");
    assert!(main.contains("invoke i64 %"), "{main}");
}

#[test]
fn a_closure_holds_its_captures_in_one_object_and_capturing_nothing_holds_none() {
    let src = "fun main(console: Console) {\n    let tag = \"!\";\n    \
               let f = fun(s: string): string = s + tag;\n    let g = fun(x: i64): i64 = x;\n    \
               console.println(f(\"a\"));\n    console.println(g(1));\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert_eq!(main.matches("@lugha_rt_rc_alloc(").count(), 1, "{main}");
    assert!(main.contains("@lugha_rc_drop_env."), "{main}");
}

#[test]
fn a_function_values_debug_form_is_fun() {
    let src = "fun inc(x: i64): i64 = x + 1;\n\
               fun main(console: Console) { let f = inc; console.println(f.debug()); }";
    assert!(ir(src).contains("<fun>"));
}

/// The IR of `main`'s body after interface `Shape`, for `Sq` and `i64`.
fn shapes(main: &str) -> String {
    ir(&format!(
        "interface Shape {{ fun area(self): i64; fun grow(mut self, k: i64); }}\n\
         struct Sq {{ s: i64 }}\n\
         impl Shape for Sq {{ fun area(self): i64 = self.s * self.s; fun grow(mut self, k: i64) {{ self.s *= k; }} }}\n\
         impl Shape for i64 {{ fun area(self): i64 = self; fun grow(mut self, k: i64) {{ self *= k; }} }}\n\
         fun main(console: Console) {{ {main} }}"
    ))
}

#[test]
fn a_conversion_boxes_the_value_with_its_table_and_a_call_goes_through_a_slot() {
    let ir = shapes(
        "let s: Shape = Sq { s: 2 }; let n: Shape = 5; console.println(s.area() + n.area());",
    );
    let table = "@lugha_vt_Sq.Shape = internal constant { ptr, ptr, ptr, ptr } { ptr @lugha_type_Sq, ptr @lugha_copy_2Sq_box";
    assert!(ir.contains(table), "{ir}");
    let main = function(&ir, "main");
    assert_eq!(main.matches("@lugha_rt_rc_alloc(").count(), 2, "{main}");
    // The slot after identity and copy, called with the box.
    let slot = "getelementptr inbounds nuw { ptr, ptr, ptr }";
    assert!(
        main.contains(slot) && main.contains("%slot(ptr %"),
        "{main}"
    );
    // `i64`'s `self` by value: a function loading it from the box.
    let start = ir
        .find("define internal i64 @\"lugha_mir_receive_")
        .expect(&ir);
    let receive = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    assert!(receive.contains("load i64, ptr %0"), "{receive}");
}

#[test]
fn mut_self_copies_a_shared_box_first_and_a_type_pattern_compares_identities() {
    let ir = shapes(
        "let mut s: Shape = Sq { s: 2 }; s.grow(3); match s { q: Sq => console.println(q.s), _ => {} }",
    );
    let main = function(&ir, "main");
    assert!(main.contains("box.copy"), "{main}");
    assert!(
        main.contains("icmp eq ptr") && main.contains("@lugha_type_Sq"),
        "{main}"
    );
}
