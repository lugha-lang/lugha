//! Every `tests/programs/` case built at `-O0` and `-O2` and run as the
//! suite runs it, with the counting checks on (a freed object used
//! panics): each must print and exit as its files say, report the same
//! panic places, and leave no more objects live at `-O2` than at `-O0`.
//! Then the command line's own cases.

// Only the runner's discovery is used here: running processes isn't.
#[allow(dead_code, unused_imports)]
mod support;

#[path = "common/cli.rs"]
mod cli;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cli::{TempDir, lughac, text};
use lugha::driver::{FromMir, build_from_mir};
use support::runner::{Mode, discover, format_malformed};

#[test]
fn programs_match_their_files_at_both_levels() {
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
        let Mode::Run {
            stdout,
            exit,
            stderr,
        } = &case.mode
        else {
            continue;
        };
        if !case.extras.envvars.is_empty() || case.extras.scratch {
            continue;
        }
        // Relative to the repository and written with `/` on every system,
        // as the suite runs them, so the places panics name match.
        let path = slashed(case.path.strip_prefix(workdir).unwrap_or(&case.path));
        let path = path.as_path();
        // What the `-O0` build counted, which `-O2`'s must not exceed.
        let mut unoptimised: Option<Counted> = None;
        for optimised in [false, true] {
            let exe = scratch.0.join("prog");
            match build_from_mir(path, &exe, optimised) {
                FromMir::Built => {}
                FromMir::NotYet(what) => {
                    lowered += 1;
                    *gaps.entry(what).or_default() += 1;
                    break;
                }
                FromMir::Unsupported(_) | FromMir::Rejected | FromMir::Refused => break,
                FromMir::Failed(why) => {
                    failures.push(format!("{}: building failed: {why}", case.name));
                    break;
                }
            }
            if !optimised {
                (lowered, built) = (lowered + 1, built + 1);
            }
            let (out, code, counted, err) =
                run(&exe, workdir, &case.extras.args, &case.extras.stdin);
            // What a panic or a deadlock report says, places included; the
            // counting reports follow it. A warning is printed by the
            // build, not the program, so isn't looked for.
            if let Some(want) = stderr.as_ref().filter(|want| !want.starts_with(b"warning"))
                && !err.contains(&text(want))
            {
                let level = if optimised { "-O2" } else { "-O0" };
                failures.push(format!(
                    "{} at {level}: reported {err:?}; the compiled program reports {:?}",
                    case.name,
                    text(want),
                ));
            }
            if !optimised {
                unoptimised = counted;
            } else if let (Some(o0), Some(o2)) = (unoptimised, counted)
                && o2.live > o0.live
            {
                failures.push(format!(
                    "{}: {} objects live at -O2, {} at -O0",
                    case.name, o2.live, o0.live
                ));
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
    eprintln!("mir: {built} of {lowered} lowered programs build; {matched} of {built} match");
    for (what, count) in common.iter().take(10) {
        eprintln!("  {count:4}  {what}");
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    assert!(built > 0, "no program compiled from the MIR");
}

/// What the runtime's reports counted at exit.
#[derive(Debug, Clone, Copy)]
struct Counted {
    live: u64,
}

/// Runs `exe` in `workdir` as the suite runs a case (one worker, its
/// arguments and stdin), with objects counted and freed ones poisoned.
/// What it printed, its exit code (128 plus the signal's number if a
/// signal ended it, as `lughac run` reports it), what the
/// report counted, if it printed one, and its stderr.
fn run(
    exe: &Path,
    workdir: &Path,
    args: &[String],
    stdin: &Option<Vec<u8>>,
) -> (Vec<u8>, i32, Option<Counted>, String) {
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
    let stderr = text(&output.stderr);
    let counted = stderr.lines().rev().find_map(counted);
    let code = exit_code(output.status);
    (output.stdout, code, counted, stderr)
}

/// `status` as a number, a death by signal as `lughac run` reports it.
fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(-1)
}

/// `rc: 15 allocated, 15 freed, 0 live` read.
fn counted(line: &str) -> Option<Counted> {
    let words: Vec<&str> = line.strip_prefix("rc: ")?.split(' ').collect();
    match words[..] {
        // Cycles collected may follow on the same line.
        [_, "allocated,", _, "freed,", live, ..] => Some(Counted {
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
    let mir = lughac(&dir.0, &["run", "shapes.la"]);
    assert_eq!(
        text(&mir.stdout),
        "0\n3\n6\ndone\n",
        "{}",
        text(&mir.stderr)
    );
    assert_eq!(mir.status.code(), Some(0));
}

#[test]
fn blocks_for_another_modules_types_run_the_same_from_the_mir() {
    let geo = "import shapes;\nstruct Square { s: f64 }\nstruct Circle { r: f64 }\n\
               impl shapes.Shape for Circle { fun area(self): f64 = 3.0 * self.r * self.r; }\n";
    let shapes = "import geo;\npublic struct W { public k: f64 }\n\
                  interface Shape { fun area(self): f64; fun name(self): string = \"shape\"; }\n\
                  impl Shape for geo.Square { fun area(self): f64 = self.s * self.s; }\n";
    let main = "import geo;\nimport shapes;\nstruct V { x: f64 }\n\
                impl Mul<V> for shapes.W { fun mul(self, v: V): V = V { x: self.k * v.x }; }\n\
                fun main(console: Console) {\n\
                let sq = geo.Square { s: 2.0 };\n\
                let all: shapes.Shape[] = [sq, geo.Circle { r: 1.0 }];\n\
                console.println(\"{all[0].area()} {all[1].area()} {sq.name()}\");\n\
                console.println(shapes.Shape.area(sq));\n\
                console.println((shapes.W { k: 4.0 } * V { x: 0.5 }).x);\n}\n";
    let dir = TempDir::with(&[
        ("geo.la", geo.as_bytes()),
        ("shapes.la", shapes.as_bytes()),
        ("main.la", main.as_bytes()),
    ]);
    let mir = lughac(&dir.0, &["run", "main.la"]);
    assert_eq!(
        text(&mir.stdout),
        "4.0 3.0 shape\n4.0\n2.0\n",
        "{}",
        text(&mir.stderr)
    );
    assert_eq!(mir.status.code(), Some(0));
}

#[test]
fn an_overflow_from_the_mir_panics() {
    let source = "fun grow(x: i32): i32 = x * 1000;\n\
                  fun main(console: Console) {\n    let mut v: i32 = 1;\n    \
                  loop { v = grow(v); console.println(v); }\n}\n";
    let dir = TempDir::with(&[("over.la", source.as_bytes())]);
    let out = lughac(&dir.0, &["run", "over.la"]);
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
    let out = lughac(&dir.0, &["run", "p.la"]);
    assert_eq!(text(&out.stdout), "1\n");
    assert!(
        text(&out.stderr).contains("panic: boom at p.la:3:5"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(101));
}

#[test]
fn build_run_and_test_take_no_route() {
    let test = "@test fun adds() { assert_eq(1 + 1, 2); }\n";
    let dir = TempDir::with(&[("a.la", cli::ARITH.as_bytes()), ("t.la", test.as_bytes())]);
    let ran = lughac(&dir.0, &["run", "a.la"]);
    assert_eq!(ran.status.code(), Some(14), "{}", text(&ran.stderr));
    let tested = lughac(&dir.0, &["test", "t.la"]);
    assert_eq!(tested.status.code(), Some(0), "{}", text(&tested.stdout));
    // One route: the option that chose between two is gone.
    for (command, file) in [("build", "a.la"), ("run", "a.la"), ("test", "t.la")] {
        for route in ["--via=ast", "--via=mir"] {
            let refused = lughac(&dir.0, &[command, route, file]);
            assert_eq!(refused.status.code(), Some(2), "{command} {route}");
            let err = text(&refused.stderr);
            assert!(
                err.contains("unexpected argument '--via"),
                "{command} {route}: {err}"
            );
        }
    }
}

#[test]
fn emit_ir_prints_the_mirs_ir() {
    let dir = TempDir::with(&[("a.la", cli::ARITH.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--emit=ir", "a.la"]);
    let ir = text(&out.stdout);
    assert!(ir.contains("define i32 @lugha_fn_main()"), "{ir}");
    assert!(ir.contains("llvm.smul.with.overflow.i32"), "{ir}");
    let run = lughac(&dir.0, &["run", "a.la"]);
    assert_eq!(run.status.code(), Some(14));
}

#[test]
fn a_program_deriving_debug_emits_the_same_ir_every_build() {
    // Derived `Debug` instances for many types, emitted in a fixed order,
    // so a build is reproducible byte for byte.
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = here.join("tests/programs/text/printing_anything/more.la");
    let path = path.to_str().expect("the repository's path is UTF-8");
    let first = text(&lughac(here, &["build", "--emit=ir", path]).stdout);
    assert!(first.contains("define"), "{first}");
    for _ in 0..4 {
        let again = text(&lughac(here, &["build", "--emit=ir", path]).stdout);
        assert!(again == first, "two builds emitted different IR");
    }
}

#[test]
fn a_box_whose_contents_print_in_lugha_prints_the_same_from_the_mir() {
    let src = "struct P { x: i64 }\n\
               impl Debug for P { fun debug(self): string = \"p{self.x}\"; }\n\
               struct N { p: P, me: Option<Ref<N>> }\n\
               fun main(console: Console) {\n\
               let r = Ref.new(N { p: P { x: 1 }, me: None });\n\
               let mut n = r.get(); n.me = Some(r); r.set(n);\n\
               console.println(r.debug());\n\
               console.println([Ref.new(P { x: 2 })].debug());\n\
               let mut c = r.get(); c.me = None; r.set(c);\n}\n";
    let dir = TempDir::with(&[("cycle.la", src.as_bytes())]);
    for level in ["-O0", "-O2"] {
        let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .args(["run", level, "cycle.la"])
            .current_dir(&dir.0)
            .env("LUGHA_RC_REPORT", "1")
            .env("LUGHA_RC_POISON", "1")
            .output()
            .expect("lughac starts");
        let err = text(&out.stderr);
        assert_eq!(
            (text(&out.stdout).as_str(), out.status.code()),
            ("Ref(N { p: p1, me: Some(Ref(…)) })\n[Ref(p2)]\n", Some(0)),
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
    }
}

/// What the program owning its arrays once per loop prints.
const OWNED_OUT: &str =
    "[1, 2, 3] [11, 21, 31] [[11, 20, 30], [11, 21, 30], [11, 21, 31]] [16, 26, 36]\n";

#[test]
fn arrays_owned_once_per_loop_copy_alike_at_both_levels() {
    // `xs` is shared before the first loop and copied once before it; the
    // second loop shares it partway, so each of its writes is tested.
    let src = "struct Grid { cells: i64[] }\n\
               fun fill(mut g: Grid, by: i64) { for i in 0..g.cells.len { g.cells[i] += by; } }\n\
               fun main(console: Console) {\n\
               let mut xs = [1, 2, 3];\n\
               let before = xs;\n\
               for i in 0..3 { xs[i] = xs[i] * 10; }\n\
               let mut kept: i64[][] = [];\n\
               for i in 0..3 { xs[i] += 1; kept.push(xs); }\n\
               let mut g = Grid { cells: xs };\n\
               fill(mut g, 5);\n\
               console.println(\"{before.debug()} {xs.debug()} {kept.debug()} {g.cells.debug()}\");\n}\n";
    let dir = TempDir::with(&[("owned.la", src.as_bytes())]);
    let report = |level: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .args(["run", level, "owned.la"])
            .current_dir(&dir.0)
            .env("LUGHA_RC_REPORT", "1")
            .env("LUGHA_RC_POISON", "1")
            .env("LUGHA_COPY_REPORT", "1")
            .output()
            .expect("lughac starts");
        let err = text(&out.stderr);
        let copies = (err.lines())
            .find(|l| l.starts_with("lugha: copies made by writes"))
            .map(str::to_string);
        (text(&out.stdout), out.status.code(), copies, err)
    };
    let (out, code, copies, err) = report("-O0");
    assert_eq!((out.as_str(), code), (OWNED_OUT, Some(0)), "{err}");
    assert!(err.contains(" 0 live"), "{err}");
    let (o2_out, o2_code, o2_copies, err) = report("-O2");
    assert_eq!((o2_out, o2_code, o2_copies), (out, code, copies), "{err}");
    assert!(err.contains(" 0 live"), "{err}");
}

/// `path` written with `/`: Windows takes either separator, and the
/// expected output names programs with `/`.
fn slashed(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().replace('\\', "/"))
}
