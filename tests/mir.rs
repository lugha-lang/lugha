//! The MIR's interpreter against the compiler: every `tests/programs/` case
//! that lowers fully is interpreted, and must print what the compiled
//! program prints and exit the same way. Cases the MIR can't lower yet
//! are counted, never failed.

// Only the runner's discovery is used here: running processes isn't.
#[allow(dead_code, unused_imports)]
mod support;

#[path = "common/cli.rs"]
mod cli;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lugha::driver::{Interpreted, interpret, interpret_counting};
use support::runner::{Mode, discover, format_malformed};

#[test]
fn lowered_programs_match_the_compiled_ones() {
    let workdir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases = match discover(&workdir.join("tests/programs")) {
        Ok(cases) => cases,
        Err(malformed) => panic!("\n{}", format_malformed(&malformed)),
    };
    let (mut lowered, mut matched, mut too_long, mut system) = (0, 0, 0, 0);
    let mut failures = Vec::new();
    let mut gaps: BTreeMap<String, usize> = BTreeMap::new();
    let mut considered = 0;
    let mut tally = lugha::mir::Counts::default();
    for case in &cases {
        let Mode::Run { stdout, exit, .. } = &case.mode else {
            continue;
        };
        // The interpreter gives a program its arguments and stdin, but no
        // environment.
        let extras = &case.extras;
        if !extras.envvars.is_empty() {
            continue;
        }
        considered += 1;
        let input = lugha::mir::Input {
            args: std::iter::once(slashed(
                case.path.strip_prefix(workdir).unwrap_or(&case.path),
            ))
            .map(|p| p.display().to_string())
            .chain(extras.args.iter().cloned())
            .collect(),
            stdin: extras.stdin.clone().unwrap_or_default(),
            tally: None,
        };
        // Relative to the repository and written with `/` on every system,
        // as the suite runs them, so the places panics name match.
        let path = slashed(case.path.strip_prefix(workdir).unwrap_or(&case.path));
        let path = path.as_path();
        let (interpreted, counts) = interpret_counting(path, input);
        tally.retains += counts.retains;
        tally.releases += counts.releases;
        match interpreted {
            Interpreted::Ran { stdout: out, code } => {
                lowered += 1;
                if out == *stdout && code == *exit {
                    matched += 1;
                } else {
                    failures.push(format!(
                        "{}: printed {:?} and exited {code}; the compiled program prints {:?} and exits {exit}",
                        case.name,
                        String::from_utf8_lossy(&out),
                        String::from_utf8_lossy(stdout),
                    ));
                }
            }
            Interpreted::TooLong => too_long += 1,
            Interpreted::NeedsSystem(_) => system += 1,
            Interpreted::Unsupported(what) => *gaps.entry(what).or_default() += 1,
            Interpreted::Rejected => {}
            Interpreted::Broken(why) => failures.push(format!("{}: broken MIR: {why}", case.name)),
        }
    }
    let mut common: Vec<_> = gaps.into_iter().collect();
    common.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    eprintln!(
        "mir: {lowered} of {considered} programs lower and run; {matched} of {lowered} match; {too_long} too long to interpret; {system} lower but need the system"
    );
    eprintln!(
        "mir: their retains touched {} objects, their releases {}",
        tally.retains, tally.releases
    );
    for (what, count) in common.iter().take(10) {
        eprintln!("  {count:4}  {what}");
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    assert!(lowered > 0, "no program lowered");
}

/// Tasks, a channel, a failing scope, `select` and a deadlock, with
/// `std.task`'s sleep and yield: as compiled lughac runs it on one worker.
const TASKS: &str = r#"import std.task;

fun produce(tx: Sender<i64>, n: i64) {
    for i in 0..n {
        tx.send(i);
    }
    tx.close();
}

fun square(x: i64): i64 = x * x;

fun fail(): i64 {
    task.sleep(5);
    panic("boom");
}

fun main(console: Console) {
    let total = scope s {
        let (tx, rx) = Chan<i64>.new(1);
        s.spawn(produce(tx, 4));
        let t = s.spawn(square(7));
        let mut sum = 0;
        for x of rx {
            console.println("got {x}");
            sum += x;
        }
        sum + t.join().unwrap()
    };
    console.println(total.debug());
    let r = scope s {
        s.spawn(fail());
        task.sleep(100);
        console.println("never");
    };
    match r {
        .Ok(_) => console.println("ok"),
        .Err(f) => console.println("{f.task} failed"),
    }
    let (tx, rx) = Chan<string>.new(0);
    let picked = scope s {
        s.spawn(fun() { task.yield_now(); tx.send("late"); }());
        select {
            v = rx.recv() => v,
            after(50) => None,
        }
    };
    console.println(picked.debug());
    let (_, never) = Chan<i64>.new(0);
    console.println("waiting");
    never.recv();
}
"#;

#[test]
fn tasks_and_channels_run_as_on_one_worker() {
    let dir = cli::TempDir::with(&[("main.la", TASKS.as_bytes())]);
    let printed = "got 0\ngot 1\ngot 2\ngot 3\nOk(55)\nfail failed\nOk(Some(\"late\"))\nwaiting\n";
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: printed.into(),
            code: 101
        }
    );
}

/// `limit`, nested deadlines and shields: as compiled lughac runs it.
const TIMES: &str = r#"import std.task;

fun nap(console: Console, n: i64) {
    task.sleep(n);
    console.println("nap {n}");
}

fun main(console: Console) {
    let r = scope s limit 2 {
        s.spawn(nap(console, 30));
        s.spawn(nap(console, 10));
        s.spawn(nap(console, 5));
        console.println("spawned all");
    };
    console.println(r.is_ok());
    let r = scope outer within 100 {
        let inner = scope s within 1_000 {
            console.println(s.remaining().unwrap() <= 100);
            task.sleep(500);
        };
        console.println("inner {inner.is_err()}");
    };
    match r {
        .Err(f) => console.println("{f.task} {f}"),
        .Ok(_) => console.println("?"),
    }
    let n = shield within 50 {
        task.sleep(20);
        3
    };
    console.println(n);
    let t = scope s within 40 {
        let r = shield within 10 {
            task.sleep(100);
            1
        };
        console.println("shield gave {r}");
        task.sleep(100);
        2
    };
    console.println(t.debug());
}
"#;

#[test]
fn a_limit_deadlines_and_shields_run_as_compiled_code_runs() {
    let dir = cli::TempDir::with(&[("main.la", TIMES.as_bytes())]);
    let printed = "nap 10\nspawned all\nnap 5\nnap 30\ntrue\ntrue\ninner true\nouter scope `outer` passed its deadline\n3\nErr(Failure { task: \"s\", kind: Deadline })\n";
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: printed.into(),
            code: 0
        }
    );
}

/// `until`, on the interpreter's clock, which starts at 0 as a plain
/// test's does, and a shield in a `defer` cut off at its deadline.
const CLOCK: &str = r#"import std.task;

fun worker(console: Console) {
    defer {
        shield within 10 {
            defer console.println("cut off");
            task.sleep(10_000);
            console.println("never");
        }
        console.println("after");
    }
    task.sleep(10_000);
}

fun main(console: Console) {
    let r = scope s until 100 {
        console.println(s.remaining().debug());
        task.sleep(30);
        console.println(s.remaining().debug());
    };
    console.println(r.is_ok());
    let r = scope s {
        let w = s.spawn(worker(console));
        task.sleep(5);
        w.cancel("stop");
        console.println(w.join().is_err());
    };
    console.println(r.is_ok());
}
"#;

#[test]
fn until_counts_from_zero_and_a_shield_in_a_defer_is_cut_off() {
    let dir = cli::TempDir::with(&[("main.la", CLOCK.as_bytes())]);
    let printed = "Some(100)\nSome(70)\ntrue\ncut off\nafter\ntrue\ntrue\n";
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: printed.into(),
            code: 0
        }
    );
}

const SHAPES: &str = r#"public const UNIT: f64 = 1.5;

public struct Size { public w: i64, public h: i64 }

impl Display for Size {
    fun show(self): string = "{self.w}x{self.h}";
}

public fun area(s: Size): i64 = s.w * s.h;

public fun square(n: i64): Size = Size { w: n, h: n };
"#;

const SMALL_GAPS: &str = r#"import shapes;
import std.math;
import std.random;

const LIMIT: i64 = 10;

enum Level { Low, High }

impl Display for Level {
    fun show(self): string = match self { .Low => "low", .High => "high" };
}

fun log(console: Console, s: string) {
    console.eprintln("log: {s}");
}

fun main(console: Console) {
    let s = shapes.square(3);
    console.println("{shapes.area(s)} {s} {shapes.UNIT}");
    console.println(s);
    console.println(to_string(Level.High) + " " + "{Level.Low}");
    console.println(math.sqrt(2.0));
    console.println("{math.pow(2.0, 10.0)} {math.floor(-1.5)} {math.round(2.5)} {math.clamp(15, 0, 10)}");
    console.println(math.sqrt(2.0 as f32));
    let mut rng = random.seeded(7);
    console.println(rng.below(100) < 100);
    console.println("{i64.MAX} {i8.MIN} {u8.MAX} {u64.MAX}");
    let small: u8 = 200;
    let half: f32 = 0.5;
    console.println("{small as f64} {(small as i16) as f32} {half as f64} {7 as f64 / 2.0}");
    console.println("{parse_f64("3").debug()} {parse_f64("-1.5e3").debug()} {parse_f64(".5").debug()} {parse_f64("5.").debug()} {parse_f64("1e999").debug()}");
    console.println("{parse_u64("18446744073709551615").debug()} {parse_u64("-1").debug()}");
    let n = debug(LIMIT + 1) * 2;
    console.println(n);
    let o: Option<i64> = Some(10);
    let a = match o { .Some(== LIMIT) => "limit", .Some(_) => "some", .None => "none" };
    console.println(a);
    let () = log(console, "unit");
    let r: Result<(), string> = Ok(());
    match r {
        .Ok(()) => console.println("ok"),
        .Err(e) => console.println(e),
    }
    let ok = true;
    console.println(match ok { true => "yes", false => "no" });
}
"#;

#[test]
fn modules_std_casts_parsers_and_show_run_as_compiled() {
    let dir = cli::TempDir::with(&[
        ("main.la", SMALL_GAPS.as_bytes()),
        ("shapes.la", SHAPES.as_bytes()),
    ]);
    // Stderr's lines, `debug(x)`'s and `eprintln`'s, aren't compared.
    let printed = "9 3x3 1.5\n3x3\nhigh low\n1.4142135623730951\n1024.0 -2.0 3.0 10\n1.4142135\ntrue\n9223372036854775807 -128 255 18446744073709551615\n200.0 200.0 0.5 3.5\nSome(3.0) Some(-1500.0) None None Some(inf)\nSome(18446744073709551615) None\n22\nlimit\nok\nyes\n";
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: printed.into(),
            code: 0
        }
    );
}

/// JSON's encoding and decoding, hashing and the debug form, which reach
/// every derive intrinsic that reads or builds a value.
const DERIVED: &str = r##"import std.json;

struct Point { x: i64, label: string } with json.Json, Key

enum Shape { Dot, Line(i64, i64), Named(string) } with json.Json, Key

fun main(console: Console) {
    let p = Point { x: 5, label: "q" };
    let text = json.stringify(json.encode(p)).unwrap();
    console.println(text);
    let back: Point = json.decode(json.parse(text).unwrap()).unwrap();
    console.println(back.debug());
    let shapes = [Shape.Dot, Shape.Line(2, 3), Shape.Named("z")];
    for s of shapes {
        let t = json.stringify(json.encode(s)).unwrap();
        let back: Shape = json.decode(json.parse(t).unwrap()).unwrap();
        console.println("{t} -> {back.debug()}");
    }
    match json.decode<Point>(json.parse(r#"{"x": "no", "label": "q"}"#).unwrap()) {
        .Ok(_) => console.println("decoded"),
        .Err(e) => console.println(e.message()),
    }
    match json.decode<Shape>(json.parse(r#"{"Circle": []}"#).unwrap()) {
        .Ok(_) => console.println("decoded"),
        .Err(e) => console.println(e.message()),
    }
    let mut seen: Map<Shape, i64> = Map {};
    seen[Shape.Line(1, 2)] = 1;
    seen[Shape.Line(1, 2)] = 2;
    seen[Shape.Line(2, 1)] = 3;
    seen[Shape.Dot] = 4;
    let mut places: Map<Point, string> = Map {};
    places[p] = "here";
    places[Point { x: 5, label: "r" }] = "there";
    console.println("{seen.len} {seen[Shape.Line(1, 2)]} {places.len} {places[back]}");
}
"##;

#[test]
fn derive_blocks_read_and_build_values_as_compiled() {
    let dir = cli::TempDir::with(&[("main.la", DERIVED.as_bytes())]);
    let printed = "{\"x\":5,\"label\":\"q\"}\nPoint { x: 5, label: \"q\" }\n\"Dot\" -> Dot\n{\"Line\":[2,3]} -> Line(2, 3)\n{\"Named\":\"z\"} -> Named(\"z\")\nx: expected an integer, found a string\nunknown variant Circle\n3 2 2 here\n";
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: printed.into(),
            code: 0
        }
    );
}

/// Reads a file through the capability `main` takes.
const FILES: &str = "fun main(console: Console, fs: Fs) {
    console.println(\"before\");
    match fs.cwd().read_file(\"main.la\") {
        .Ok(text) => console.println(text.len),
        .Err(e) => console.println(e),
    }
}
";

#[test]
fn a_program_reaching_the_system_lowers_but_never_runs() {
    let dir = cli::TempDir::with(&[("main.la", FILES.as_bytes())]);
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::NeedsSystem("`main` taking a `Fs`".into())
    );
}

/// Function values, a callable struct and an actor behind interfaces.
const WRAPPED: &str = r#"interface Pricing: fun(i64): i64 {}

interface Named {
    fun name(self): string;
}

interface Job: fun(): i64 + Named {}

struct Answer {}

impl Named for Answer {
    fun name(self): string = "answer";
}

impl fun(): i64 for Answer {
    fun call(self): i64 = 42;
}

impl Job for Answer {}

struct Scale { k: i64 }

impl fun(i64): i64 for Scale {
    fun call(self, x: i64): i64 = x * self.k;
}

interface Counter {
    fun add(mut self, n: i64);
    fun total(self): i64;
    fun twice(self): i64 = self.total() * 2;
}

actor Tally { n: i64 }

impl Counter for Tally {
    fun add(mut self, n: i64) { self.n += n; }
    fun total(self): i64 = self.n;
}

fun total(rule: Pricing, xs: i64[]): i64 {
    let mut sum = 0;
    for x of xs {
        sum += rule(x);
    }
    sum
}

fun apply(f: fun(i64): i64, x: i64): i64 = f(x);

fun main(console: Console, root: Scope) {
    let rate = 3;
    console.println(total(fun(x: i64): i64 = x * rate, [1, 2]));
    let job: Job = Answer {};
    console.println("{job.name()}: {job()}");
    let s = Scale { k: 4 };
    console.println("{s(2)} {apply(s, 3)}");
    let mut c: Counter = root.spawn(Tally { n: 0 });
    c.add(5);
    console.println("{c.total()} {c.twice()}");
}
"#;

#[test]
fn functions_callable_structs_and_actors_as_interfaces_run_as_compiled() {
    let dir = cli::TempDir::with(&[("main.la", WRAPPED.as_bytes())]);
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: "9\nanswer: 42\n8 12\n5 10\n".into(),
            code: 0
        }
    );
}

/// `path` written with `/`: Windows takes either separator, and the
/// expected output names programs with `/`.
fn slashed(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().replace('\\', "/"))
}
