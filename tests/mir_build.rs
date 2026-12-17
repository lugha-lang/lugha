//! Compiling from the experimental MIR (`--via=mir`) against the files the
//! compiled programs are checked with: every `tests/programs/` case the
//! MIR path compiles is built, at `-O0` and `-O2`, run as the suite runs
//! it, and must print the same and exit the same way. Each runs with the
//! counting checks on (a freed object used panics), and must leave no more
//! objects live at exit than codegen's build of it. Cases it doesn't cover
//! yet are counted, never failed. Then the command line's own cases.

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
    // Objects allocated by the MIR's builds and by codegen's.
    let (mut from_mir, mut from_ast) = (0, 0);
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
            let (out, code, mir_rc) = run(&exe, workdir, &case.extras.args, &case.extras.stdin);
            if !optimised {
                let ast = scratch.0.join("prog-ast");
                let built = Command::new(env!("CARGO_BIN_EXE_lughac"))
                    .args(["build", "-O0", "-o"])
                    .arg(&ast)
                    .arg(path)
                    .current_dir(workdir)
                    .output()
                    .expect("lughac starts");
                assert!(
                    built.status.success(),
                    "{}: codegen's build failed",
                    case.name
                );
                let (_, _, ast_rc) = run(&ast, workdir, &case.extras.args, &case.extras.stdin);
                match (mir_rc, ast_rc) {
                    (Some(mir), Some(ast)) if mir.live <= ast.live => {
                        (from_mir, from_ast) = (from_mir + mir.allocated, from_ast + ast.allocated);
                    }
                    // A program ending without the runtime's exit (its
                    // `exit` code given to the system) reports nothing.
                    (None, None) => {}
                    (mir, ast) => failures.push(format!(
                        "{}: counted {mir:?} from the MIR, {ast:?} from the AST",
                        case.name
                    )),
                }
            }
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
    eprintln!("mir: they allocate {from_mir} objects; codegen's builds {from_ast}");
    for (what, count) in common.iter().take(10) {
        eprintln!("  {count:4}  {what}");
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    assert!(built > 0, "no program compiled from the MIR");
}

/// What the runtime's report counted at exit.
#[derive(Debug, Clone, Copy)]
struct Counted {
    allocated: u64,
    live: u64,
}

/// Runs `exe` in `workdir` as the suite runs a case (one worker, its
/// arguments and stdin), with objects counted and freed ones poisoned.
/// What it printed, its exit code (-1 if a signal ended it), and what the
/// report counted, if it printed one.
fn run(
    exe: &Path,
    workdir: &Path,
    args: &[String],
    stdin: &Option<Vec<u8>>,
) -> (Vec<u8>, i32, Option<Counted>) {
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(workdir)
        .env("LUGHA_WORKERS", "1")
        .env("LUGHA_RC_REPORT", "1")
        .env("LUGHA_RC_POISON", "1")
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
    let counted = text(&output.stderr).lines().rev().find_map(counted);
    (output.stdout, output.status.code().unwrap_or(-1), counted)
}

/// `rc: 15 allocated, 15 freed, 0 live` read.
fn counted(line: &str) -> Option<Counted> {
    let words: Vec<&str> = line.strip_prefix("rc: ")?.split(' ').collect();
    match words[..] {
        // Cycles collected may follow on the same line.
        [allocated, "allocated,", _, "freed,", live, ..] => Some(Counted {
            allocated: allocated.parse().ok()?,
            live: live.parse().ok()?,
        }),
        _ => None,
    }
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
    let source = "fun main(console: Console) {\n    let xs = [1, 2];\n    console.println(1);\n}\n";
    let dir = TempDir::with(&[("words.la", source.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--via=mir", "words.la", "-o", "words"]);
    assert!(
        text(&out.stderr).contains("not compiled from the MIR yet: a value of type array"),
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
