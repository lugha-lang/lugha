//! `lughac test` by both routes: a command run as given (from the MIR),
//! then again with `--via=ast`, which must exit and print the same, so
//! every test program these files build is compiled both ways.

use std::path::Path;
use std::process::{Command, Output};

/// `lughac` with `args` in `cwd`, `HOME` there and `env` set. A `lughac
/// test` that builds runs a second time with `--via=ast`, which must give
/// the same exit code, stdout and stderr (JSON's times and order aside); a drawn
/// `--shuffle` seed differs from run to run, so that command runs once.
pub fn lughac(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let run = |route: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
        command
            .args(args)
            .args(route)
            .current_dir(cwd)
            .env("HOME", cwd);
        for (name, value) in env {
            command.env(name, value);
        }
        command.output().expect("lughac runs")
    };
    let mir = run(None);
    let builds = args.first() == Some(&"test") && !args.contains(&"--list");
    if builds && !args.contains(&"--shuffle") {
        let ast = run(Some("--via=ast"));
        let what = format!("`lughac {}` by both routes", args.join(" "));
        assert_eq!(mir.status.code(), ast.status.code(), "{what}: exit codes");
        // JSON lines come as tests finish, in parallel: compared as a set.
        let json = args.contains(&"--json");
        let lines = |out: &[u8]| {
            let mut lines: Vec<String> = untimed(out).lines().map(String::from).collect();
            if json {
                lines.sort();
            }
            lines
        };
        assert_eq!(lines(&mir.stdout), lines(&ast.stdout), "{what}: stdout");
        assert_eq!(untimed(&mir.stderr), untimed(&ast.stderr), "{what}: stderr");
    }
    mir
}

/// `bytes` as text, each JSON `"ms":N` made `"ms":0` and each test's
/// folder (`lughac-<process id>-`, after `/` or Windows' backslash) made
/// `lughac-0-`: both change from run to run.
fn untimed(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    zeroed(&zeroed(&zeroed(&text, "\"ms\":"), "/lughac-"), "\\lughac-")
}

/// `text` with the digits after each `marker` made one `0`.
fn zeroed(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let (before, after) = rest.split_at(at + marker.len());
        out.push_str(before);
        let digits = after.trim_start_matches(|c: char| c.is_ascii_digit());
        if digits.len() < after.len() {
            out.push('0');
        }
        rest = digits;
    }
    out.push_str(rest);
    out
}
