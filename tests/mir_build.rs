//! Compiling from the experimental MIR (`--via=mir`) against the files the
//! compiled programs are checked with: every `tests/programs/` case the
//! MIR path compiles is built, at `-O0` and `-O2`, run as the suite runs
//! it, and must print the same and exit the same way. Cases it doesn't
//! cover yet are counted, never failed. Then the command line's own cases.

// Only the runner's discovery is used here: running processes isn't.
#[allow(dead_code, unused_imports)]
mod support;

#[path = "common/cli.rs"]
mod cli;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use cli::{TempDir, lughac, text};
use lugha::driver::{FromMir, build_from_mir};
use support::runner::{Mode, discover, format_malformed};

#[test]
fn programs_compiled_from_the_mir_match_the_compiled_ones() {
    let workdir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases = match discover(&workdir.join("tests/programs")) {
        Ok(cases) => cases,
        Err(malformed) => panic!("\n{}", format_malformed(&malformed)),
    };
    let scratch = TempDir::with(&[]);
    let (mut lowered, mut built, mut matched) = (0, 0, 0);
    let mut failures = Vec::new();
    let mut gaps: BTreeMap<String, usize> = BTreeMap::new();
    for case in &cases {
        let Mode::Run { stdout, exit, .. } = &case.mode else {
            continue;
        };
        if !case.extras.envvars.is_empty() || case.extras.scratch {
            continue;
        }
        // Relative to the repository, as the suite runs them, so the
        // places panics name match.
        let path = case.path.strip_prefix(workdir).unwrap_or(&case.path);
        for optimised in [false, true] {
            let exe = scratch.0.join("prog");
            match build_from_mir(path, &exe, optimised) {
                FromMir::Built => {}
                FromMir::NotYet(what) => {
                    lowered += 1;
                    *gaps.entry(what).or_default() += 1;
                    break;
                }
                FromMir::Unsupported(_) | FromMir::Rejected => break,
                FromMir::Failed(why) => {
                    failures.push(format!("{}: building failed: {why}", case.name));
                    break;
                }
            }
            if !optimised {
                (lowered, built) = (lowered + 1, built + 1);
            }
            let (out, code) = run(&exe, workdir, &case.extras.args, &case.extras.stdin);
            if out == *stdout && code == *exit {
                matched += usize::from(!optimised);
            } else {
                let level = if optimised { "-O2" } else { "-O0" };
                failures.push(format!(
                    "{} at {level}: printed {:?} and exited {code}; the compiled program prints {:?} and exits {exit}",
                    case.name,
                    text(&out),
                    text(stdout),
                ));
            }
        }
    }
    let mut common: Vec<_> = gaps.into_iter().collect();
    common.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    eprintln!(
        "mir: {built} of {lowered} lowered programs compile from the MIR; {matched} of {built} match"
    );
    for (what, count) in common.iter().take(10) {
        eprintln!("  {count:4}  {what}");
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    assert!(built > 0, "no program compiled from the MIR");
}

/// Runs `exe` in `workdir` as the suite runs a case: one worker, its
/// arguments and stdin. What it printed, and its exit code (-1 if a
/// signal ended it).
fn run(exe: &Path, workdir: &Path, args: &[String], stdin: &Option<Vec<u8>>) -> (Vec<u8>, i32) {
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(workdir)
        .env("LUGHA_WORKERS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built program starts");
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // A write error only means the program stopped reading early.
        let _ = pipe.write_all(bytes);
    }
    let output = child.wait_with_output().expect("the program ends");
    (output.stdout, output.status.code().unwrap_or(-1))
}

const SHAPES: &str = "struct Point { x: i64, y: i64 }

enum Shape { Dot(Point), Line(Point, Point) }

fun length(s: Shape): i64 {
    match s {
        .Dot(_) => 0,
        .Line(a, b) => (b.x - a.x) + (b.y - a.y),
    }
}

fun main(console: Console) {
    let mut i = 0;
    while i < 3 {
        console.println(length(Shape.Line(Point { x: 0, y: 0 }, Point { x: i, y: 2 * i })));
        i += 1;
    }
    console.println(\"done\");
}
";

#[test]
fn a_program_runs_the_same_from_the_mir() {
    let dir = TempDir::with(&[("shapes.la", SHAPES.as_bytes())]);
    let ast = lughac(&dir.0, &["run", "shapes.la"]);
    let mir = lughac(&dir.0, &["run", "--via=mir", "shapes.la"]);
    assert_eq!(
        text(&mir.stdout),
        "0\n3\n6\ndone\n",
        "{}",
        text(&mir.stderr)
    );
    assert_eq!(mir.stdout, ast.stdout);
    assert_eq!(mir.status.code(), Some(0));
}

#[test]
fn an_overflow_from_the_mir_panics() {
    let source = "fun grow(x: i32): i32 = x * 1000;\n\
                  fun main(console: Console) {\n    let mut v: i32 = 1;\n    \
                  loop { v = grow(v); console.println(v); }\n}\n";
    let dir = TempDir::with(&[("over.la", source.as_bytes())]);
    let out = lughac(&dir.0, &["run", "--via=mir", "over.la"]);
    assert_eq!(text(&out.stdout), "1000\n1000000\n1000000000\n");
    assert!(
        text(&out.stderr).contains("integer overflow"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(101));
}

#[test]
fn a_panic_from_the_mir_names_its_place() {
    let source = "fun main(console: Console) {\n    console.println(1);\n    panic(\"boom\");\n}\n";
    let dir = TempDir::with(&[("p.la", source.as_bytes())]);
    let out = lughac(&dir.0, &["run", "--via=mir", "p.la"]);
    assert_eq!(text(&out.stdout), "1\n");
    assert!(
        text(&out.stderr).contains("panic: boom at p.la:3:5"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(101));
}

#[test]
fn what_isnt_compiled_yet_stops_the_build() {
    let source =
        "fun main(console: Console) {\n    let n = 3;\n    console.println(\"n is {n}\");\n}\n";
    let dir = TempDir::with(&[("words.la", source.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--via=mir", "words.la", "-o", "words"]);
    assert!(
        text(&out.stderr).contains("not compiled from the MIR yet: a value's text"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(!dir.0.join("words").exists(), "nothing is built");
}

#[test]
fn via_mir_is_refused_with_shared_and_other_stages() {
    let dir = TempDir::with(&[("a.la", cli::ARITH.as_bytes())]);
    for args in [
        &["build", "--via=mir", "--shared", "a.la"][..],
        &["build", "--via=mir", "--emit=mir", "a.la"][..],
    ] {
        let out = lughac(&dir.0, args);
        assert!(
            text(&out.stderr).contains("`--via=mir`"),
            "{}",
            text(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn emit_ir_via_mir_prints_the_mirs_ir() {
    let dir = TempDir::with(&[("a.la", cli::ARITH.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--via=mir", "--emit=ir", "a.la"]);
    let ir = text(&out.stdout);
    assert!(ir.contains("define i32 @lugha_fn_main()"), "{ir}");
    assert!(ir.contains("llvm.smul.with.overflow.i32"), "{ir}");
    let run = lughac(&dir.0, &["run", "--via=mir", "a.la"]);
    assert_eq!(run.status.code(), Some(14));
}
