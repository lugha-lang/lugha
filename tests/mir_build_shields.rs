//! Shields, an `independent(f)` scope's handler, `pinned` scopes and the
//! debug forms of tasks and channels, compiled from the experimental MIR
//! (`--via=mir`) and run with objects counted and freed ones poisoned, at
//! `-O0` and `-O2`.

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
fn a_shield_in_a_defer_a_handler_and_debug_forms_from_the_mir() {
    let dir = TempDir::with(&[("objective.la", OBJECTIVE.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "objective.la") {
        let want = "<task>\n<chan>\ncleaned up\ntask `fail` failed: no\nOk(1)\n";
        assert_eq!(out, want, "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_panic_goes_on_past_a_shield_in_a_pinned_scope_from_the_mir() {
    let dir = TempDir::with(&[("tasks.la", TASKS.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "tasks.la") {
        assert_eq!(out, "shield: unwound\nrisky: unwound\ntrue\n2\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_shield_with_a_value_cut_off_ends_the_program_from_the_mir() {
    let src = std::fs::read("tests/programs/concurrency/deadlines/shield_value_lost.la")
        .expect("the case is there");
    let dir = TempDir::with(&[("lost.la", &src[..])]);
    for (out, err, code) in counted_run(&dir.0, "lost.la") {
        assert_eq!(out, "");
        let message =
            "panic: a shield with a value was cut off at its deadline while its task unwound\n";
        assert!(err.starts_with(message), "{err}");
        assert_eq!(code, Some(101));
    }
}

const OBJECTIVE: &str = "import std.task;\n\nfun worker(console: Console) {\n    defer {\n        shield within 50 {\n            task.sleep(10);\n            console.println(\"cleaned up\");\n        }\n    }\n    task.sleep(10_000);\n}\n\nfun main(console: Console) {\n    let (tx, rx) = Chan<string>.new(4);\n    let r = scope s independent(fun(f: Failure) { tx.send(\"{f}\"); }) {\n        let w = s.spawn(worker(console));\n        console.println(w.debug());\n        console.println(rx.debug());\n        task.sleep(5);\n        w.cancel(\"stop\");\n        s.spawn(fail());\n        1\n    };\n    tx.close();\n    for line of rx {\n        console.println(line);\n    }\n    console.println(r.debug());\n}\n\nfun fail(): Result<(), string> = Err(\"no\");\n";

const TASKS: &str = "import std.task;\n\nfun risky(console: Console): i64 {\n    defer console.println(\"risky: unwound\");\n    shield within 1_000 {\n        defer console.println(\"shield: unwound\");\n        let xs: i64[] = [];\n        console.println(xs[3]);\n    }\n    1\n}\n\nfun main(console: Console) {\n    let r = scope s pinned {\n        let t = s.spawn(risky(console));\n        task.yield_now();\n        t.join().is_err()\n    };\n    console.println(r.is_err());\n    let n: i64 = shield within 1_000 {\n        let words = [\"a\" + \"b\", \"c\"];\n        words.len\n    };\n    console.println(n);\n}\n";
