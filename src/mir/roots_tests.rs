//! Where lowering starts: `main` and the functions C calls by name.

use crate::mir::test_util::{bodies, library};
use crate::mir::{needs_system, print};

const LIB: &str = "struct Tally { n: i64 }\n\
                   fun helper(x: i64): i64 = x * 2;\n\
                   extern fun twice(x: c_long): c_long { helper(x) }\n\
                   extern fun open(start: i64): Held<Tally> = Held.new(Tally { n: start });\n\
                   extern fun add(h: Held<Tally>, by: i64): i64 { h.value().n + by }\n";

fn names(program: &crate::mir::Program) -> Vec<&str> {
    program.iter().map(|b| b.name.as_str()).collect()
}

#[test]
fn a_librarys_exports_are_lowered_without_main() {
    let lib = library(LIB);
    let names = names(&lib);
    for name in ["twice", "helper", "open", "add"] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert_eq!(names[0], "twice");
}

#[test]
fn a_programs_exports_are_lowered_beside_main_which_comes_first() {
    let src = "extern fun twice(x: i64): i64 { x * 2 }\nfun main() {}";
    let program = bodies(src);
    assert_eq!(names(&program)[..2], ["main", "twice"]);
}

#[test]
fn held_values_are_the_runtimes_and_need_the_system() {
    let lib = library(LIB);
    let printed = print(&lib);
    assert!(printed.contains("rt.held_put("), "{printed}");
    assert!(printed.contains("rt.held_get("), "{printed}");
    let reason = needs_system(&lib).expect("a held value needs the system");
    assert!(reason.starts_with("a value held for C in"), "{reason}");
}

#[test]
fn an_exports_capabilities_have_their_makers_lowered() {
    let lib = library("extern fun look(fs: Fs) { let _ = fs.cwd(); }");
    assert!(names(&lib).contains(&"$prelude.$fs"), "{:?}", names(&lib));
}

#[test]
fn only_an_export_taking_a_scope_keeps_cs_failures() {
    let keep = "$prelude.$keep_c_failure";
    let lib = library("fun work() {}\nextern fun start(s: Scope) { s.spawn(work()); }");
    assert!(names(&lib).contains(&keep), "{:?}", names(&lib));
    let spawning = bodies("fun work() {}\nfun main() { let _ = scope s { s.spawn(work()); }; }");
    assert!(!names(&spawning).contains(&keep), "{:?}", names(&spawning));
}
