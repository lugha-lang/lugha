//! Maps, sets and indexing through a type's own methods, each program
//! checked against what compiled lughac prints running it.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const MAPS: &str = r#"
struct Point { x: i64, y: i64 }

struct Grid { w: i64, cells: f64[] }

impl Grid {
    fun index(self, at: i64): f64 = self.cells[at];
    fun set_index(mut self, at: i64, v: f64) {
        self.cells[at] = v;
    }
}

fun count(words: string[]): Map<string, i64> {
    let mut counts: Map<string, i64> = Map {};
    for w of words {
        if counts.has(w) {
            counts[w] += 1;
        } else {
            counts[w] = 1;
        }
    }
    counts
}

fun main(console: Console) {
    let mut ages = Map { "ann": 31, "bob": 27 };
    ages["cy"] = 40;
    ages["ann"] = 32;
    console.println(ages.debug());
    console.println("{ages["bob"]} {ages.len} {ages.get("zed").debug()}");
    let counts = count(["a", "b", "a", "c", "a"]);
    for (w, n) of counts.iter() {
        console.println("{w}={n}");
    }
    let mut lists: Map<string, i64[]> = Map { "xs": [1] };
    lists["xs"].push(2);
    lists["xs"][0] = 9;
    console.println(lists.debug());
    let mut points: Map<i64, Point> = Map { 1: Point { x: 0, y: 0 } };
    points[1].x = 5;
    console.println(points[1].x);
    let seen = Set { 3, 1, 3, 2 };
    console.println("{seen.debug()} {seen.has(2)} {seen.has(7)} {seen.len}");
    let mut s: Set<string> = Set {};
    console.println("{s.insert("x")} {s.insert("x")} {s.debug()}");
    console.println(ages.remove("bob").debug());
    console.println(ages.debug());
    let mut g = Grid { w: 2, cells: [0.0, 1.0] };
    g[1] = 4.5;
    console.println("{g[0]} {g[1]}");
    let empty: Map<string, i64> = Map {};
    console.println(empty.debug());
    console.println(ages["zed"]);
}
"#;

#[test]
fn maps_sets_and_own_indexing_run_as_compiled() {
    let printed = "Map { \"ann\": 32, \"bob\": 27, \"cy\": 40 }\n27 3 None\na=3\nb=1\nc=1\n\
                   Map { \"xs\": [9, 2] }\n5\nSet { 3, 1, 2 } true false 3\ntrue false Set { \"x\" }\n\
                   Some(27)\nMap { \"ann\": 32, \"cy\": 40 }\n0.0 4.5\nMap {}\n";
    // The last line reads a missing key, which panics.
    assert_eq!(ran(MAPS), (printed.into(), 101));
}

#[test]
fn a_missing_key_panics_at_the_bracket_before_the_value_is_computed() {
    let src = "fun loud(console: Console): i64 { console.println(\"computed\"); 1 }\n\
               fun main(console: Console) {\n\
               let mut m = Map { \"a\": 1 };\n\
               m[\"b\"] += loud(console);\n}\n";
    assert_eq!(ran(src), (String::new(), 101));
}

#[test]
fn entries_and_hashing_print_by_name() {
    let src = "fun main(console: Console) {\n\
               let mut m = Map { \"a\": 1 };\n\
               m[\"a\"] += 1;\n\
               console.println(m[\"a\"]);\n}\n";
    let printed = print(&bodies(src));
    for pin in [
        "call $prelude.Map<string, i64>.$entry(",
        "call $prelude.Map<string, i64>.$slot(",
        "switch variant _",
        ".$vals[_",
        "hash_key 0",
        "hash_chunk _",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
}
