//! `LUGHA_TIME=1`: how long each stage of a build took, on stderr after
//! the command; nothing without it, and the build itself unchanged.

#[path = "common/cli.rs"]
mod cli;

use std::process::{Command, Output};

use cli::{TempDir, text};

const HELLO: &str = "fun main(console: Console) {\n    console.println(\"hi\");\n}\n";

/// Runs `lughac <args>` in a folder holding `main.la`, timing on when `time`.
fn lughac(args: &[&str], time: Option<&str>) -> Output {
    let dir = TempDir::with(&[("main.la", HELLO.as_bytes())]);
    let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
    // A cache of its own, so no unit is reused and every stage runs.
    command
        .args(args)
        .current_dir(&dir.0)
        .env("LUGHA_CACHE", dir.0.join("cache"))
        .env_remove("LUGHA_TIME");
    if let Some(value) = time {
        command.env("LUGHA_TIME", value);
    }
    command.output().expect("lughac runs")
}

/// The stage names of a report, in order.
fn stages(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter_map(|l| l.strip_prefix("lughac: "))
        .map(|l| l.split("  ").next().unwrap_or("").trim().to_string())
        .collect()
}

#[test]
fn a_build_reports_each_stage_then_the_total() {
    let out = lughac(&["build", "-o", "hello", "main.la"], Some("1"));
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        stages(&text(&out.stderr)),
        [
            "load and parse",
            "parse prelude",
            "check",
            "lower to MIR",
            "build LLVM IR",
            "LLVM passes",
            "machine code",
            "C and link",
            // Not a stage: how many of the program's units were made.
            "units",
            "total",
        ]
    );
    // A stage run once per unit says how many times after its time.
    let timed = |l: &&str| !l.starts_with("lughac: units ");
    assert!(
        text(&out.stderr)
            .lines()
            .filter(timed)
            .all(|l| l.contains(" ms"))
    );
}

#[test]
fn a_check_reports_only_the_stages_it_runs() {
    let out = lughac(&["check", "main.la"], Some("1"));
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        stages(&text(&out.stderr)),
        ["load and parse", "parse prelude", "check", "total"]
    );
}

#[test]
fn a_run_keeps_the_programs_output_apart() {
    let out = lughac(&["run", "main.la"], Some("1"));
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "hi\n");
    assert!(text(&out.stderr).contains("lughac: total"));
}

#[test]
fn nothing_is_reported_without_the_variable_or_with_another_value() {
    for time in [None, Some("0"), Some("yes")] {
        let out = lughac(&["build", "-o", "hello", "main.la"], time);
        assert!(out.status.success());
        assert_eq!(text(&out.stderr), "", "LUGHA_TIME={time:?}");
    }
}
