//! `@caller_location` compiled from the experimental MIR (`--via=mir`) at
//! `-O0` and `-O2`: a marked function's panic reports its caller's place,
//! as the default build's does.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) at `-O0` and `-O2`, from the MIR and then by
/// default: what each printed, its stderr and code.
fn runs(dir: &Path, file: &str) -> Vec<[(String, String, Option<i32>); 2]> {
    let run = |via: &[&str], level: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .arg("run")
            .args(via)
            .args([level, file])
            .current_dir(dir)
            .env("LUGHA_WORKERS", "1")
            .output()
            .expect("lughac starts");
        (text(&out.stdout), text(&out.stderr), out.status.code())
    };
    ["-O0", "-O2"]
        .iter()
        .map(|level| [run(&["--via=mir"], level), run(&[], level)])
        .collect()
}

/// `src` as `main.la`, from the MIR: prints `out`, then panics with
/// `panic`, as the default build does.
fn panics_as_compiled(src: &str, out: &str, panic: &str) {
    let dir = TempDir::with(&[("main.la", src.as_bytes())]);
    for [mir, default] in runs(&dir.0, "main.la") {
        assert_eq!(mir.0, out, "{}", mir.1);
        assert!(mir.1.contains(panic), "{panic} in {}", mir.1);
        assert_eq!(mir.2, Some(101));
        assert_eq!(mir, default);
    }
}

#[test]
fn a_chain_of_marked_functions_reports_its_first_caller_from_the_mir() {
    panics_as_compiled(
        OBJECTIVE,
        "3\n",
        "panic: -1 isn't positive at main.la:14:21",
    );
}

#[test]
fn unwrap_reports_its_callers_place_from_the_mir() {
    let none = "fun main(console: Console) {\n    let o: Option<i64> = None;\n    console.println(o.unwrap());\n}\n";
    panics_as_compiled(none, "", "panic: unwrap on None at main.la:3:23");
    let err = "fun main(console: Console) {\n    let r: Result<i64, string> = Err(\"no\");\n    console.println(r.unwrap());\n}\n";
    panics_as_compiled(err, "", "panic: unwrap on Err: \"no\" at main.la:3:23");
}

#[test]
fn a_marked_method_and_assert_eq_report_their_callers_from_the_mir() {
    let method = "struct Account { balance: i64 }\n\nimpl Account {\n    @caller_location\n    fun withdraw(self, n: i64): Account {\n        if n > self.balance {\n            panic(\"not enough\");\n        }\n        Account { balance: self.balance - n }\n    }\n}\n\nfun main(console: Console) {\n    let a = Account { balance: 10 };\n    console.println(a.withdraw(3).balance);\n    console.println(a.withdraw(50).balance);\n}\n";
    panics_as_compiled(method, "7\n", "panic: not enough at main.la:16:23");
    let assert = "fun main(console: Console) {\n    assert_eq(1 + 1, 2);\n    console.println(\"fine\");\n    assert_eq(\"a\", \"b\");\n}\n";
    panics_as_compiled(
        assert,
        "fine\n",
        "panic: assert_eq failed: left \"a\", right \"b\" at main.la:4:5",
    );
}

#[test]
fn a_missing_key_in_a_marked_function_reports_its_own_place_from_the_mir() {
    let src = "@caller_location\nfun price(m: Map<string, i64>, k: string): i64 = m[k];\n\nfun main(console: Console) {\n    let m = Map { \"tea\": 3 };\n    console.println(price(m, \"tea\"));\n    console.println(price(m, \"cake\"));\n}\n";
    let dir = TempDir::with(&[("main.la", src.as_bytes())]);
    for [mir, default] in runs(&dir.0, "main.la") {
        assert_eq!(mir.0, "3\n", "{}", mir.1);
        assert!(mir.1.contains("at main.la:2:51"), "{}", mir.1);
        assert_eq!(mir, default);
    }
}

const OBJECTIVE: &str = "@caller_location
fun positive(n: i64): i64 {
    if n <= 0 {
        panic(\"{n} isn't positive\");
    }
    n
}

@caller_location
fun checked(n: i64): i64 = positive(n);

fun main(console: Console) {
    console.println(positive(3));
    console.println(checked(-1));
}
";
