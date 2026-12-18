//! Actors compiled from the experimental MIR (`--via=mir`), run with
//! objects counted and freed ones poisoned, at `-O0` and `-O2`: states
//! handed over or built on the actor's task, messages that wait and ones
//! that don't, generic actors, a handle used through an interface, and
//! the panic of a message to a stopped actor.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) from the MIR at `-O0` and `-O2` with objects
/// counted and freed ones poisoned, on one worker as the suite runs:
/// what it printed, its stderr and code.
fn counted_run(dir: &Path, file: &str) -> Vec<(String, String, Option<i32>)> {
    ["-O0", "-O2"]
        .iter()
        .map(|level| {
            let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
                .args(["run", "--via=mir", level, file])
                .current_dir(dir)
                .env("LUGHA_WORKERS", "1")
                .env("LUGHA_RC_REPORT", "1")
                .env("LUGHA_RC_POISON", "1")
                .output()
                .expect("lughac starts");
            (text(&out.stdout), text(&out.stderr), out.status.code())
        })
        .collect()
}

#[test]
fn an_actor_takes_messages_and_stops_from_the_mir() {
    let dir = TempDir::with(&[("tally.la", "actor Tally {\n    seen: string[],\n    fun add(mut self, word: string) { self.seen.push(word); }\n    fun count(self): i64 = self.seen.len;\n    fun last(self): Option<string> = self.seen.last();\n}\n\nfun main(console: Console) {\n    let r = scope s {\n        let t = s.spawn(Tally { seen: [] });\n        for w of [\"a\", \"b\", \"c\"] {\n            t.add(w);\n        }\n        console.println(t.count());\n        console.println(t.last().debug());\n        console.println(t.debug());\n        t.stop();\n        t.count()\n    };\n    console.println(r.is_err());\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "tally.la") {
        assert_eq!(out, "3\nSome(\"c\")\n<actor Tally>\ntrue\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn generic_built_and_interface_actors_run_from_the_mir() {
    let dir = TempDir::with(&[("shelf.la", "interface Counter {\n    fun bump(mut self, by: i64): i64;\n}\n\nactor Shelf<T: Sendable> {\n    items: T[],\n    fun put(mut self, x: T) { self.items.push(x); }\n    fun size(self): i64 = self.items.len;\n    fun first(self): Option<T> = self.items.first();\n}\n\nactor Meter {\n    n: i64,\n    fun new(start: i64): Self {\n        if start < 0 {\n            panic(\"negative start\");\n        }\n        Self { n: start }\n    }\n}\n\nimpl Counter for Meter {\n    fun bump(mut self, by: i64): i64 {\n        self.n += by;\n        self.n\n    }\n}\n\nfun twice(c: Counter): i64 {\n    let mut c = c;\n    c.bump(1);\n    c.bump(2)\n}\n\nfun main(console: Console) {\n    let r = scope s {\n        let words = s.spawn(Shelf<string> { items: [] });\n        let nums = s.spawn(Shelf<i64> { items: [] });\n        words.put(\"a\");\n        nums.put(7);\n        nums.put(8);\n        console.println(\"{words.size()} {nums.size()} {words.first().debug()} {nums.first().debug()}\");\n        let m = s.spawn(Meter.new(10));\n        console.println(twice(m));\n        console.println(m.debug());\n        m.stop();\n        0\n    };\n    console.println(r.debug());\n    let bad = scope s {\n        let m = s.spawn(Meter.new(-1));\n        m.stop();\n        1\n    };\n    console.println(bad.is_err());\n    let late = scope s {\n        let w = s.spawn(Shelf<string> { items: [] });\n        w.stop();\n        w.size()\n    };\n    console.println(late.debug());\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "shelf.la") {
        let want = "1 2 Some(\"a\") Some(7)\n13\n<actor Meter>\nOk(0)\ntrue\nErr(Failure { task: \"s\", kind: Panic(\"actor `Shelf` has stopped at shelf.la:59:9\") })\n";
        assert_eq!(out, want, "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}
