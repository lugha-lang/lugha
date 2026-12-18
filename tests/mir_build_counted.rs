//! Programs compiled from the experimental MIR (`--via=mir`), run with
//! objects counted and freed ones poisoned, at `-O0` and `-O2`: strings
//! built and freed, panics unwinding through frames that hold them,
//! arrays written while shared, long lists and cycles of boxes.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) from the MIR at `-O0` and `-O2` with objects
/// counted and freed ones poisoned: what it printed, its stderr and code.
fn counted_run(dir: &Path, file: &str) -> Vec<(String, String, Option<i32>)> {
    ["-O0", "-O2"]
        .iter()
        .map(|level| {
            let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
                .args(["run", "--via=mir", level, file])
                .current_dir(dir)
                .env("LUGHA_RC_REPORT", "1")
                .env("LUGHA_RC_POISON", "1")
                .output()
                .expect("lughac starts");
            (text(&out.stdout), text(&out.stderr), out.status.code())
        })
        .collect()
}

const GREET: &str = "fun greet(name: string, times: i64): string {
    let mut out = \"\";
    let mut i = 0;
    while i < times {
        out = out + \"hi \" + name + \"! \";
        i += 1;
    }
    out
}

fun check(n: i64): i64 {
    let label = \"n = {n}\";
    if n > 2 {
        panic(\"too big: {label}\");
    }
    n * 10
}

fun main(console: Console) {
    console.println(greet(\"Ada\", 2));
    console.println(check(1));
    console.println(check(3));
}
";

#[test]
fn strings_built_and_a_panic_holding_one_free_everything() {
    let dir = TempDir::with(&[("greet.la", GREET.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "greet.la") {
        assert_eq!(out, "hi Ada! hi Ada! \n10\n", "{err}");
        assert!(
            err.contains("panic: too big: n = 3 at greet.la:14:9\n"),
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_panic_through_two_frames_frees_what_each_holds() {
    let source = "fun inner(n: i64): i64 {
    let held = \"inner {n}\";
    if n > 0 { panic(\"deep\"); }
    if held == \"\" { 0 } else { n }
}

fun outer(n: i64): i64 {
    let held = \"outer {n}\";
    let r = inner(n);
    if held == \"\" { r } else { r + 1 }
}

fun main(console: Console) {
    console.println(outer(1));
}
";
    let dir = TempDir::with(&[("deep.la", source.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "deep.la") {
        assert_eq!(out, "", "{err}");
        assert!(err.contains("panic: deep at deep.la:3:16"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_string_returned_through_three_calls_is_freed_once() {
    let source = "fun one(n: i64): string = \"n = {n}\";
fun two(n: i64): string = one(n) + \"!\";
fun three(n: i64): string = two(n);

fun main(console: Console) {
    let s = three(7);
    console.println(s);
    console.println(s);
}
";
    let dir = TempDir::with(&[("three.la", source.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "three.la") {
        assert_eq!(out, "n = 7!\nn = 7!\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

const STACK: &str = "enum List { Nil, Cons(i64, List) }

fun sum(l: List): i64 {
    match l {
        .Nil => 0,
        .Cons(x, rest) => x + sum(rest),
    }
}

fun main(console: Console) {
    let mut xs = [3, 1, 4];
    xs.push(1);
    xs[0] = 5;
    let ys = xs;
    xs.push(9);
    console.println(\"{xs.len} {ys.len} {xs[0]}\");

    let mut l = List.Nil;
    for x of xs { l = List.Cons(x, l); }
    console.println(sum(l));

    let hits = Ref.new(0);
    let seen = hits;
    hits.set(hits.get() + 2);
    console.println(seen.get());
    console.println(xs[10]);
}
";

#[test]
fn arrays_lists_and_boxes_run_from_the_mir() {
    let dir = TempDir::with(&[("stack.la", STACK.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "stack.la") {
        assert_eq!(out, "5 4 5\n20\n2\n", "{err}");
        assert!(
            err.contains("index out of bounds: the length is 5 but the index is 10"),
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_shared_array_written_through_one_name_leaves_the_other() {
    let source = "fun main(console: Console) {
    let mut grid = [[0; 3]; 2];
    let before = grid;
    grid[1][2] = 7;
    let mut row = grid[0];
    row.clear();
    swap(grid[0], grid[1]);
    console.println(\"{grid[0][2]} {grid[1][2]} {before[1][2]} {row.len}\");
}
";
    let dir = TempDir::with(&[("grid.la", source.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "grid.la") {
        assert_eq!(out, "7 0 0 0\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_long_list_walked_cell_by_cell_is_freed() {
    let source = "enum List { Nil, Cons(i64, List) }

fun main(console: Console) {
    let mut l = List.Nil;
    for i in 0..100_000 { l = List.Cons(i, l); }
    let mut total = 0;
    let mut more = true;
    while more {
        match l {
            .Cons(x, rest) => { total += x; l = rest; }
            .Nil => { more = false; }
        }
    }
    console.println(total);
}
";
    let dir = TempDir::with(&[("walk.la", source.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "walk.la") {
        assert_eq!(out, "4999950000\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_cycle_of_boxes_is_collected() {
    let source = "struct Node { next: Option<Ref<Node>>, n: i64 }

fun main(console: Console) {
    let a = Ref.new(Node { next: None, n: 1 });
    let b = Ref.new(Node { next: Some(a), n: 2 });
    a.set(Node { next: Some(b), n: 3 });
    console.println(a.get().n + b.get().n);
}
";
    let dir = TempDir::with(&[("cycle.la", source.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "cycle.la") {
        assert_eq!(out, "5\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn debug_forms_and_mut_run_from_the_mir() {
    let dir = TempDir::with(&[("tally.la", "struct Tally { name: string, hits: i64[], open: bool }\n\nenum Shape { Dot, Box(i64, i64) }\n\nfun record(mut t: Tally, n: i64) {\n    t.hits.push(n);\n    if n > 9 { t.open = false; }\n}\n\nfun main(console: Console) {\n    let mut t = Tally { name: \"a\", hits: [], open: true };\n    record(mut t, 3);\n    record(mut t, 12);\n    console.println(t.debug());\n    let shapes = [Shape.Box(2, 3), Shape.Dot];\n    console.println(shapes.debug());\n    console.println([Some('x'), None].debug());\n    record(mut t, 4 / (t.hits.len - 2));\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "tally.la") {
        assert_eq!(
            out,
            "Tally { name: \"a\", hits: [3, 12], open: false }\n[Box(2, 3), Dot]\n[Some('x'), None]\n",
            "{err}"
        );
        assert!(err.contains("panic: division by zero"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_mut_call_that_panics_leaves_what_it_wrote() {
    let dir = TempDir::with(&[("midway.la", "fun fill(mut xs: i64[], n: i64) {\n    let mut i = 0;\n    while i < n {\n        xs.push(10 / (2 - i));\n        i += 1;\n    }\n}\n\nfun main(console: Console) {\n    let mut xs = [1];\n    defer console.println(xs.debug());\n    fill(mut xs, 4);\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "midway.la") {
        assert_eq!(out, "[1, 5, 10]\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn mut_self_never_changes_an_array_shared_with_another_name() {
    let dir = TempDir::with(&[("bag.la", "struct Bag { items: i64[] }\n\nimpl Bag {\n    fun add(mut self, x: i64) { self.items.push(x); }\n}\n\nfun main(console: Console) {\n    let shared = [1, 2];\n    let mut bag = Bag { items: shared };\n    bag.add(3);\n    bag.add(4);\n    console.println(\"{bag.items.debug()} {shared.debug()}\");\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "bag.la") {
        assert_eq!(out, "[1, 2, 3, 4] [1, 2]\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn constants_and_a_numbers_methods_run_from_the_mir() {
    let dir = TempDir::with(&[("nums.la", "const LIMITS: i64[] = [10, 200];\nconst NAME: string = \"meter\";\n\nstruct Gauge { on: bool, level: u8 }\n\nfun toggle(mut on: bool) { on = !on; }\n\nfun main(console: Console) {\n    let mut g = Gauge { on: false, level: 250 };\n    toggle(mut g.on);\n    console.println(\"{NAME} {g.on} {LIMITS.debug()}\");\n    console.println(\"{g.level.wrapping_add(10)} {g.level.checked_add(10).debug()} {g.level.saturating_add(10)}\");\n    console.println(\"{300.truncate<u8>()} {(-5).saturate<u8>()} {2.5.round<i64>()} {(1 as u8).rotate_left(9)}\");\n    console.println(\"{0b1011.count_ones()} {(1.5).to_bits()} {(LIMITS + [3]).debug()}\");\n    console.println(1000.try_into<u8>().debug());\n    let big = 300.7;\n    console.println(big.round<u8>());\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "nums.la") {
        assert_eq!(
            out,
            "meter true [10, 200]\n4 None 255\n44 0 3 2\n3 4609434218613702656 [10, 200, 3]\nNone\n",
            "{err}"
        );
        assert!(err.contains("panic: conversion out of range"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_constant_array_is_read_everywhere_and_joined_without_changing() {
    let dir = TempDir::with(&[("consts.la", "const WORDS: string[] = [\"alpha\", \"beta\", \"gamma\"];\n\nfun longest(): string {\n    let mut best = \"\";\n    for w of WORDS {\n        if w.len > best.len { best = w; }\n    }\n    best\n}\n\nfun count(): i64 = WORDS.len;\n\nfun main(console: Console) {\n    let more = WORDS + [\"delta\"];\n    console.println(\"{longest()} {count()} {more.debug()} {WORDS.debug()}\");\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "consts.la") {
        assert_eq!(
            out,
            "alpha 3 [\"alpha\", \"beta\", \"gamma\", \"delta\"] [\"alpha\", \"beta\", \"gamma\"]\n",
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn function_values_and_closures_run_from_the_mir() {
    let dir = TempDir::with(&[("funs.la", "fun twice(f: fun(i64): i64, x: i64): i64 = f(f(x));\n\nfun inc(x: i64): i64 = x + 1;\n\nfun adder(n: i64): fun(i64): i64 = fun(x) = x + n;\n\nfun apply_all(fs: (fun(string): string)[], s: string): string {\n    let mut out = s;\n    for f of fs { out = f(out); }\n    out\n}\n\nfun main(console: Console) {\n    let tag = \"!\";\n    let shout = fun(s: string): string = s + tag;\n    let wrap = fun(s: string): string = \"[\" + s + \"]\";\n    console.println(\"{twice(inc, 1)} {twice(adder(10), 1)}\");\n    console.println(apply_all([shout, wrap, shout], \"hi\"));\n    let some: fun(i64): Option<i64> = Some;\n    let lookup = [some, fun(x: i64): Option<i64> = None];\n    console.println(\"{lookup[0](3).debug()} {lookup[1](3).debug()}\");\n    let divide = fun(x: i64): i64 = 100 / x;\n    console.println(twice(divide, 0));\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "funs.la") {
        assert_eq!(out, "3 21\n[hi!]!\nSome(3) None\n", "{err}");
        assert!(err.contains("panic: division by zero"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_closure_in_a_box_it_captures_is_collected_and_a_returned_one_runs() {
    let dir = TempDir::with(&[("loop.la", "struct Node { name: string, on_tick: Option<fun(i64): string> }\n\nfun counter(start: i64): fun(): i64 {\n    let cell = Ref.new(start);\n    fun(): i64 {\n        cell.set(cell.get() + 1);\n        cell.get()\n    }\n}\n\nfun main(console: Console) {\n    let node = Ref.new(Node { name: \"n\", on_tick: None });\n    let held = node;\n    node.set(Node {\n        name: \"n\",\n        on_tick: Some(fun(t: i64): string = \"{held.get().name}{t}\"),\n    });\n    match node.get().on_tick {\n        .Some(f) => console.println(f(1)),\n        .None => {}\n    }\n    let next = counter(10);\n    console.println(\"{next()} {next()} {next.debug()}\");\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "loop.la") {
        assert_eq!(out, "n1\n11 12 <fun>\n", "{err}");
        assert!(err.contains(" 0 live; 1 cycle freed"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn overwriting_an_element_of_a_shared_array_of_arrays_keeps_the_other_holders() {
    let dir = TempDir::with(&[("fill.la", "fun fill<T>(xs: T[], v: T): T[] {\n    let mut ys = xs;\n    for i in 0..ys.len { ys[i] = v; }\n    ys\n}\n\nfun main(console: Console) {\n    let rows = [[1], [2]];\n    let row = [9];\n    let filled = fill(rows, row);\n    console.println(\"{filled.debug()} {rows.debug()} {row.debug()}\");\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "fill.la") {
        assert_eq!(out, "[[9], [9]] [[1], [2]] [9]\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn interface_values_run_from_the_mir() {
    let dir = TempDir::with(&[("shapes.la", "interface Shape {\n    fun area(self): i64;\n    fun grow(mut self, k: i64);\n    fun name(self): string = \"shape\";\n}\n\nstruct Square { side: i64, tags: string[] }\nstruct Circle { r: i64 }\n\nimpl Shape for Square {\n    fun area(self): i64 = self.side * self.side;\n    fun grow(mut self, k: i64) { self.side *= k; self.tags.push(\"grown\"); }\n    fun name(self): string = \"square\";\n}\n\nimpl Shape for Circle {\n    fun area(self): i64 = 3 * self.r * self.r;\n    fun grow(mut self, k: i64) { self.r *= k; }\n}\n\nimpl Shape for i64 {\n    fun area(self): i64 = self;\n    fun grow(mut self, k: i64) { self *= k; }\n}\n\nfun total(shapes: Shape[]): i64 {\n    let mut sum = 0;\n    for s of shapes { sum += s.area(); }\n    sum\n}\n\nfun main(console: Console) {\n    let sq = Square { side: 2, tags: [] };\n    let mut shapes: Shape[] = [sq, Circle { r: 1 }, 5];\n    let before = shapes;\n    for i in 0..shapes.len { shapes[i].grow(2); }\n    console.println(\"{total(before)} {total(shapes)}\");\n    for s of shapes {\n        match s {\n            q: Square => console.println(\"{s.name()} {q.tags.len} {sq.tags.len}\"),\n            _ => console.println(s.name()),\n        }\n    }\n    let big = shapes[0].area() / (shapes[1].area() - 12);\n    console.println(big);\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "shapes.la") {
        assert_eq!(out, "12 38\nsquare 1 0\nshape\nshape\n", "{err}");
        assert!(err.contains("panic: division by zero"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn mut_self_through_a_shared_interface_value_copies_its_box() {
    let dir = TempDir::with(&[("grow.la", "interface Grower { fun grow(mut self); fun size(self): i64; }\n\nstruct Bag { items: i64[] }\n\nimpl Grower for Bag {\n    fun grow(mut self) { self.items.push(self.items.len); }\n    fun size(self): i64 = self.items.len;\n}\n\nfun main(console: Console) {\n    let mut g: Grower = Bag { items: [] };\n    g.grow();\n    let kept = g;\n    g.grow();\n    g.grow();\n    match kept {\n        b: Bag => console.println(\"{g.size()} {kept.size()} {b.items.debug()}\"),\n        _ => {}\n    }\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "grow.la") {
        assert_eq!(out, "3 1 [0]\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn the_runtimes_value_operations_and_upcasts_run_from_the_mir() {
    let dir = TempDir::with(&[("text.la", "interface Named { fun name(self): string; }\ninterface Pet: Named { fun sound(self): string; }\n\nstruct Dog { age: i64 }\nimpl Named for Dog { fun name(self): string = \"dog\"; }\nimpl Pet for Dog { fun sound(self): string = \"woof\"; }\n\nfun main(console: Console) {\n    let mut ages = Map { \"ann\": 31 };\n    ages.insert(\"rex\", 3);\n    let p: Pet = Dog { age: ages.get(\"rex\").unwrap_or(0) };\n    let n: Named = p;\n    console.println(\"{n.name()} {p.sound()} {p.debug()}\");\n    let line = \"42,3.5,héllo\";\n    let parts = line.split(\",\");\n    console.println(\"{parse_i64(parts[0]).debug()} {parse_f64(parts[1]).debug()} {parts[2].slice(0, 3)}\");\n    let bytes = parts[2].to_bytes();\n    console.println(\"{bytes.len} {string_from_utf8(bytes).debug()} {(bytes[0] as char).debug()} {(7 as f64) / 2.0}\");\n    console.println(\"[{3.14159:>8.2}] [{255:x}] [{\"ab\":*^6}]\");\n    console.println(line.slice(5, 2));\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "text.la") {
        let want = "dog woof Dog { age: 3 }\nSome(42) Some(3.5) hé\n6 Ok(\"héllo\") 'h' 3.5\n[    3.14] [ff] [**ab**]\n";
        assert_eq!(out, want, "{err}");
        assert!(
            err.contains("panic: slice out of bounds: from 5 to 2"),
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}

#[test]
fn a_map_of_strings_to_arrays_fills_and_shares_from_the_mir() {
    let dir = TempDir::with(&[("index.la", "fun main(console: Console) {\n    let mut index = Map<string, i64[]> {};\n    let words = \"b a b c a b\".split(\" \");\n    for i in 0..words.len {\n        let w = words[i];\n        match index.get(w) {\n            .Some(at) => {\n                let mut at = at;\n                at.push(i);\n                index.insert(w, at);\n            }\n            .None => index.insert(w, [i]),\n        }\n    }\n    let kept = index;\n    index.insert(\"d\", [9]);\n    console.println(\"{kept.len} {index.len}\");\n    for k of [\"a\", \"b\", \"c\", \"d\"] {\n        console.println(\"{k} {index.get(k).debug()} {kept.get(k).debug()}\");\n    }\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "index.la") {
        let want = "3 4\na Some([1, 4]) Some([1, 4])\nb Some([0, 2, 5]) Some([0, 2, 5])\nc Some([3]) Some([3])\nd Some([9]) None\n";
        assert_eq!(out, want, "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn scopes_spawn_join_and_catch_a_tasks_panic_from_the_mir() {
    let dir = TempDir::with(&[("scope.la", "import std.task;\n\nfun work(n: i64): i64 {\n    task.sleep(n);\n    n * 2\n}\n\nfun main(console: Console) {\n    let r = scope s {\n        let a = s.spawn(work(5));\n        let b = s.spawn(work(1));\n        a.join().unwrap_or(0) + b.join().unwrap_or(0)\n    };\n    console.println(r.debug());\n    let failed: Result<i64, Failure> = scope s {\n        let t = s.spawn(fun(): i64 { panic(\"boom\") }());\n        t.join().unwrap_or(-1)\n    };\n    console.println(failed.is_err());\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "scope.la") {
        assert_eq!(out, "Ok(12)\ntrue\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn cancelling_limits_deadlines_and_the_root_scope_run_from_the_mir() {
    let dir = TempDir::with(&[("scopes.la", "import std.task;\n\nfun slow(ms: i64, tag: string): string {\n    task.sleep(ms);\n    tag\n}\n\nfun fail(n: i64): Result<i64, string> {\n    if n > 1 { Err(\"too big: {n}\") } else { Ok(n) }\n}\n\nfun first(items: string[]): string {\n    let found = scope s {\n        for x of items {\n            if x == \"b\" {\n                return \"early {x}\";\n            }\n            s.spawn(slow(1, x));\n        }\n        \"none\"\n    };\n    found.unwrap_or(\"failed\")\n}\n\nfun main(console: Console, root: Scope) {\n    let r = scope s independent {\n        let a = s.spawn(fail(1));\n        let b = s.spawn(fail(5));\n        let c = s.spawn(slow(50, \"late\"));\n        c.cancel(\"not needed\");\n        console.println(a.join().debug());\n        console.println(b.join().debug());\n        console.println(c.join().debug());\n        7\n    };\n    console.println(r.debug());\n    let limited = scope s limit 2 within 1000 {\n        for i in 0..5 {\n            s.spawn(slow(2, \"t{i}\"));\n        }\n        let x = s.spawn(slow(1, \"x\"));\n        let y = s.spawn(slow(1, \"y\"));\n        let out = x.join().unwrap_or(\"?\") + y.join().unwrap_or(\"?\");\n        console.println(s.remaining().is_some());\n        out\n    };\n    console.println(limited.debug());\n    console.println(first([\"a\", \"b\", \"c\"]));\n    let bg = root.spawn(slow(1, \"root\"));\n    console.println(bg.join().unwrap_or(\"?\"));\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "scopes.la") {
        let want = "Ok(1)\nErr(Failed(\"too big: 5\"))\nErr(Cancelled(Requested(\"not needed\")))\nOk(7)\ntrue\nOk(\"xy\")\nearly b\nroot\n";
        assert_eq!(out, want, "{err}");
        // An independent scope reports its task's failure as it happens.
        assert!(err.contains("task `fail` failed: too big: 5"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_typed_scope_and_a_body_that_panics_fail_as_compiled_ones_do() {
    let dir = TempDir::with(&[("typed.la", "import std.task;\n\nenum Oops {\n    Bad(i64),\n}\n\nimpl Display for Oops {\n    fun show(self): string = match self { .Bad(n) => \"bad {n}\" };\n}\n\nimpl Error for Oops {}\n\nfun check(n: i64): Result<i64, Oops> {\n    if n < 0 { Err(Oops.Bad(n)) } else { Ok(n) }\n}\n\nfun wait(ms: i64): i64 {\n    task.sleep(ms);\n    ms\n}\n\nfun main(console: Console) {\n    let typed: Result<i64, Failure<Oops>> = scope<Oops> s {\n        let a = s.spawn(check(-3));\n        let b = s.spawn(wait(100));\n        console.println(b.join().is_err());\n        a.join().unwrap_or(0)\n    };\n    match typed {\n        .Err(f) => console.println(\"failed: {f.kind.debug()}\"),\n        .Ok(n) => console.println(n),\n    }\n    let names = [\"a\", \"b\"];\n    let body = scope s {\n        let t = s.spawn(wait(5));\n        if names.len > 1 {\n            panic(\"body gave up\");\n        }\n        t.join().unwrap_or(0)\n    };\n    console.println(body.is_err());\n    match body {\n        .Err(f) => console.println(f.debug()),\n        .Ok(_) => {}\n    }\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "typed.la") {
        assert!(out.starts_with("failed: Error(Bad(-3))\ntrue\nFailure { task: \"s\", kind: Panic(\"body gave up at "), "{out}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_scope_ending_a_unit_function_lets_go_of_its_result_from_the_mir() {
    let dir = TempDir::with(&[("tail.la", "fun work(): i64 {\n    panic(\"boom\");\n}\n\nfun main(console: Console) {\n    console.println(\"start\");\n    scope s {\n        s.spawn(work());\n    }\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "tail.la") {
        assert_eq!(out, "start\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}
