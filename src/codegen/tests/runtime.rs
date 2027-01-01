//! The runtime's value operations, upcasts and an interface value's
//! debug form.

use super::{function, ir};

/// `Pet`, extending `Named`, and `Dog` implementing both.
const PETS: &str = "interface Named { fun name(self): string; }\n\
    interface Pet: Named { fun sound(self): string; }\n\
    struct Dog { age: i64 }\n\
    impl Named for Dog { fun name(self): string = \"dog\"; }\n\
    impl Pet for Dog { fun sound(self): string = \"woof\"; }\n";

#[test]
fn an_upcast_finds_the_table_derived_from_the_values_own() {
    let ir = ir(&format!(
        "{PETS}fun main(console: Console) {{ let p: Pet = Dog {{ age: 1 }}; let n: Named = p; console.println(n.name()); }}"
    ));
    assert!(
        function(&ir, "main").contains("call ptr @lugha_up_Pet.Named("),
        "{ir}"
    );
    let table = (ir.lines())
        .find(|l| l.starts_with("@lugha_vt_Dog.Pet.Named = "))
        .expect("a derived table");
    assert!(table.contains("@\"lugha_fn_Dog.name@Named\""), "{table}");
}

#[test]
fn an_interface_values_debug_form_is_its_concrete_types_by_identity() {
    let ir = ir(&format!(
        "{PETS}fun main(console: Console) {{ let p: Pet = Dog {{ age: 1 }}; console.println(p.debug()); }}"
    ));
    let start = ir.find("define internal ptr @lugha_mir_debug_").expect(&ir);
    let shown = &ir[start..];
    assert!(
        shown.starts_with("define internal ptr @lugha_mir_debug_3Pet("),
        "{shown}"
    );
    assert!(shown.contains("@lugha_type_Dog"), "{shown}");
    assert!(ir.contains("@lugha_mir_debug_3Dog("), "{ir}");
}

#[test]
fn hashing_reads_the_runtimes_key_and_a_strings_chunks() {
    let ir =
        ir("fun main(console: Console) { let m = Map { \"a\": 1 }; console.println(m[\"a\"]); }");
    assert!(ir.contains("@lugha_rt_hash_key"), "{ir}");
    assert!(ir.contains("chunk.full"), "{ir}");
}

#[test]
fn strings_slice_and_become_bytes_and_back_through_the_runtime() {
    let main = "let s = \"hello\".slice(1, 3); let b = s.to_bytes(); console.println(b.len); console.println(string_from_utf8(b).is_ok());";
    let ir = ir(&format!("fun main(console: Console) {{ {main} }}"));
    let main = function(&ir, "main");
    for needle in ["@lugha_rt_str_slice(", "@lugha_rt_str_to_bytes("] {
        assert!(main.contains(needle), "{needle}: {main}");
    }
    // The prelude's helper, compiled from the MIR like any body.
    assert!(
        main.contains("@\"lugha_fn_$prelude/text_from_utf8\"("),
        "{main}"
    );
}

#[test]
fn parsing_and_format_specifiers_call_what_codegens_call() {
    let main = "console.println(parse_i64(\"4\").debug()); console.println(parse_f64(\"4.5\").debug()); console.println(\"{255:x}\");";
    let ir = ir(&format!("fun main(console: Console) {{ {main} }}"));
    let main = function(&ir, "main");
    assert!(
        main.contains("@\"lugha_fn_$prelude/text_parse_i64\"("),
        "{main}"
    );
    assert!(main.contains("@lugha_rt_parse_f64("), "{main}");
    assert!(main.contains("@lugha_rt_fmt_int("), "{main}");
}

#[test]
fn a_byte_becomes_a_char_and_an_integer_a_float() {
    let main =
        "let b: u8 = 104; console.println(b as char); let n: i32 = 7; console.println(n as f64);";
    let ir = ir(&format!("fun main(console: Console) {{ {main} }}"));
    let main = function(&ir, "main");
    assert!(main.contains("sitofp i32"), "{main}");
}

#[test]
fn a_box_whose_contents_print_in_lugha_is_held_on_the_runtimes_stack() {
    let ir = ir("struct P { x: i64 }\n\
                 impl Debug for P { fun debug(self): string = \"p\"; }\n\
                 fun main(console: Console) { console.println(Ref.new(P { x: 1 }).debug()); }");
    let main = function(&ir, "main");
    let enter = main.find("@lugha_rt_show_enter(").expect("the box held");
    let own = main
        .find("@\"lugha_fn_P.debug@Debug\"(")
        .expect("P's own form");
    let leave = main
        .find("@lugha_rt_show_leave(")
        .expect("the box let go of");
    assert!(enter < own && own < leave, "{main}");
}

#[test]
fn a_method_of_a_number_takes_self_by_pointer_and_is_its_tables_slot() {
    let ir = ir("interface Twice { fun twice(self): i64; }\n\
         impl Twice for i64 { fun twice(self): i64 = self * 2; }\n\
         fun main(console: Console) { let t: Twice = 4; console.println(t.twice()); console.println(5.twice()); }");
    // As the default build's: one function, the receiver a pointer to
    // the value, the table's slot and the direct call's callee both.
    assert!(
        ir.contains("define i64 @\"lugha_fn_Twice@i64.twice\"(ptr %0)"),
        "{ir}"
    );
    let table = (ir.lines())
        .find(|l| l.starts_with("@lugha_vt_i64.Twice = "))
        .expect("the table");
    assert!(table.contains("@\"lugha_fn_Twice@i64.twice\""), "{table}");
    assert!(!ir.contains("lugha_mir_receive"), "{ir}");
    assert!(
        function(&ir, "main").contains("call i64 @\"lugha_fn_Twice@i64.twice\"(ptr"),
        "{ir}"
    );
}
