//! What `lughac facts` reports for small programs.

use super::{Facts, FunctionFacts, FunctionKind};
use crate::check::modules::test_util::loaded;
use crate::check::{Unit, check_facts};

/// The facts of `files` (`main.la` first), checked with the prelude.
fn facts(files: &[(&str, &str)]) -> Facts {
    let mut loaded = loaded(files);
    let mut errors = Vec::new();
    crate::modules::with_prelude(&mut loaded.modules, &mut errors);
    assert!(errors.is_empty(), "{errors:?}");
    let units: Vec<Unit> = loaded
        .modules
        .iter()
        .map(|m| Unit {
            path: &m.path,
            program: m.program.as_ref().expect("parsed"),
            imports: &m.imports,
            ffi_denied: m.ffi_denied.as_deref(),
            package: m.package.as_deref(),
            origin: None,
        })
        .collect();
    check_facts(&units).unwrap_or_else(|d| panic!("{d:?}")).0
}

/// The record of function `name` in a one-file program.
fn of(src: &str, name: &str) -> FunctionFacts {
    let facts = facts(&[("main.la", src)]);
    let found = facts.functions.iter().find(|f| f.name == name);
    found
        .cloned()
        .unwrap_or_else(|| panic!("no `{name}` in {facts:?}"))
}

/// `(what, by)` of each thing a function does.
fn does(f: &FunctionFacts) -> Vec<(String, String)> {
    f.does
        .iter()
        .map(|d| (d.what.clone(), d.by.clone()))
        .collect()
}

/// `(what, path)` of each thing a function reaches.
fn reaches(f: &FunctionFacts) -> Vec<(String, String)> {
    let r = f.reaches.iter();
    r.map(|r| (r.what.clone(), r.path.join(" > "))).collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

const CHANNEL: &str = "fun shout() { let (tx, rx) = Chan<i64>.new(4); }\n";

#[test]
fn a_capability_method_is_used_and_not_followed() {
    let src = "fun load(dir: Dir): string = dir.read_file(\"a\").unwrap_or(\"\");\n\
               fun main(fs: Fs) { let s = load(fs.cwd()); }\n";
    let load = of(src, "load");
    assert_eq!(load.takes, ["Dir"]);
    assert_eq!(does(&load), [pair("uses Dir", "read_file")]);
    assert!(load.reaches.is_empty(), "{:?}", load.reaches);
    let main = of(src, "main");
    assert_eq!(main.kind, FunctionKind::Main);
    assert_eq!(does(&main), [pair("uses Fs", "cwd")]);
    assert_eq!(reaches(&main), [pair("uses Dir", "main > load")]);
}

#[test]
fn effects_the_checker_records_are_done() {
    let shout = of(&format!("{CHANNEL}fun main() {{ shout(); }}\n"), "shout");
    assert_eq!(does(&shout), [pair("makes a channel", "Chan.new")]);
}

#[test]
fn calling_c_is_done_by_the_caller_and_reached_above_it() {
    let src = "extern fun abs(n: i32): i32;\n\
               fun near(): i32 = abs(-3);\n\
               fun far(): i32 = near();\n\
               fun main() { let x = far(); }\n";
    assert_eq!(does(&of(src, "near")), [pair("calls C", "abs")]);
    assert_eq!(reaches(&of(src, "far")), [pair("calls C", "far > near")]);
}

#[test]
fn the_shortest_path_is_kept_once() {
    let src = format!(
        "{CHANNEL}fun a() {{ b(); shout(); }}\nfun b() {{ shout(); }}\nfun main() {{ a(); }}\n"
    );
    assert_eq!(
        reaches(&of(&src, "a")),
        [pair("makes a channel", "a > shout")]
    );
}

#[test]
fn a_closure_is_charged_to_the_function_writing_it() {
    let src = format!(
        "{CHANNEL}fun run(f: fun()) {{ f(); }}\n\
         fun user() {{ run(fun() {{ shout(); }}); }}\nfun main() {{ user(); }}\n"
    );
    assert!(of(&src, "run").reaches.is_empty());
    assert_eq!(
        reaches(&of(&src, "user")),
        [pair("makes a channel", "user > shout")]
    );
}

#[test]
fn an_interface_method_is_charged_to_the_conversion() {
    let src = "interface Speaker { fun speak(self); }\n\
               struct Loud { n: i64 }\n\
               impl Speaker for Loud { fun speak(self) { let (t, r) = Chan<i64>.new(1); } }\n\
               fun talk(s: Speaker) { s.speak(); }\n\
               fun main() { talk(Loud { n: 1 }); }\n";
    let speak = of(src, "Loud.speak");
    assert_eq!(speak.kind, FunctionKind::Method);
    assert_eq!(does(&speak), [pair("makes a channel", "Chan.new")]);
    assert!(of(src, "talk").reaches.is_empty());
    assert_eq!(
        reaches(&of(src, "main")),
        [pair("makes a channel", "main > Loud.speak")]
    );
}

#[test]
fn a_pure_function_has_nothing_and_recursion_ends() {
    let src = "fun ping(n: i64): i64 = if n == 0 { 0 } else { pong(n - 1) };\n\
               fun pong(n: i64): i64 = ping(n);\nfun main() { let x = ping(3); }\n";
    let ping = of(src, "ping");
    assert!(ping.does.is_empty() && ping.reaches.is_empty() && ping.takes.is_empty());
}

#[test]
fn tests_are_listed_and_std_is_not() {
    let src = "import std.math;\n\
               fun main() { let x = math.sqrt(2.0); }\n\
               @test fun sums() { assert(1 + 1 == 2); }\n";
    let facts = facts(&[("main.la", src)]);
    let names: Vec<&str> = facts.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["main", "sums"]);
    assert_eq!(facts.functions[1].kind, FunctionKind::Test);
}

#[test]
fn another_modules_items_are_qualified() {
    let geo = "public fun area(w: i64, h: i64): i64 = w * h;\n";
    let main = "import geo;\nfun main() { let a = geo.area(2, 3); }\n";
    let facts = facts(&[("main.la", main), ("geo.la", geo)]);
    let names: Vec<&str> = facts.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["main", "geo.area"]);
}
