//! Codegen and linking end to end through the library: real
//! executables are built, run, and judged by their exit status.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicUsize, Ordering};

use lugha::codegen::{self, Cpu, OptLevel, Target};
use lugha::link::{self, LinkError};
use lugha::{check, lexer, modules, parser};

/// The exit status of a panic.
const PANIC: i32 = 101;

/// A temporary directory removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-codegen-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir is writable");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Builds `src`, with the prelude as every program has it (`==` on a
/// struct comes from it), into `object`.
fn emit(src: &str, opt: OptLevel, cpu: Cpu, object: &Path) {
    let (tokens, _) = lexer::lex(src).expect("lexes");
    let (program, _) = parser::parse(&tokens).expect("parses");
    let main = modules::Module {
        path: Vec::new(),
        file: "test.la".into(),
        base: 0,
        text: src.to_string(),
        program: Some(program),
        package: None,
        folder: None,
        imports: Vec::new(),
        ffi_denied: None,
    };
    let mut all = vec![main];
    let mut errors = Vec::new();
    modules::with_prelude(&mut all, &mut errors);
    assert!(errors.is_empty(), "the prelude parses: {errors:?}");
    let units: Vec<check::Unit> = all
        .iter()
        .map(|m| check::Unit {
            path: &m.path,
            program: m.program.as_ref().expect("parsed"),
            imports: &m.imports,
            ffi_denied: m.ffi_denied.as_deref(),
            package: m.package.as_deref(),
            origin: check::Origin::of(m),
        })
        .collect();
    let (checked, _) = check::check_modules(&units).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    let names: Vec<String> = all
        .iter()
        .map(|m| m.file.to_string_lossy().into_owned())
        .collect();
    let sources: Vec<codegen::ModuleSource> = all
        .iter()
        .zip(&names)
        .map(|(m, name)| codegen::ModuleSource {
            name,
            base: m.base,
            text: &m.text,
        })
        .collect();
    let mir =
        lugha::mir::lower(&units, &checked, &all, false).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    codegen::emit_object_from_mir(
        &units,
        &checked,
        &mir,
        &sources,
        opt,
        (cpu, Target::native(), codegen::Instruments::default()),
        object,
    )
    .unwrap_or_else(|e| panic!("{src}: {e}"));
}

fn build_and_run(src: &str, opt: OptLevel) -> ExitStatus {
    let dir = TempDir::new();
    let (object, exe) = (dir.0.join("prog.o"), dir.0.join("prog"));
    emit(src, opt, Cpu::default(), &object);
    link::link(&[&object], &exe).unwrap_or_else(|e| panic!("{src}: {e}"));
    Command::new(&exe).status().expect("built program runs")
}

/// The object file `src` makes at -O2 for `cpu`, and the exit code of the
/// program linked from it.
#[cfg(target_arch = "x86_64")]
fn object_and_exit(src: &str, cpu: Cpu) -> (Vec<u8>, Option<i32>) {
    let dir = TempDir::new();
    let (object, exe) = (dir.0.join("prog.o"), dir.0.join("prog"));
    emit(src, OptLevel::O2, cpu, &object);
    link::link(&[&object], &exe).unwrap_or_else(|e| panic!("{src}: {e}"));
    let status = Command::new(&exe).status().expect("built program runs");
    (
        std::fs::read(&object).expect("object is readable"),
        status.code(),
    )
}

/// True if `code` holds a `popcnt`: `F3`, an optional REX prefix, `0F B8`.
#[cfg(target_arch = "x86_64")]
fn has_popcnt(code: &[u8]) -> bool {
    let plain = code.windows(3).any(|w| w == [0xF3, 0x0F, 0xB8]);
    let rex = code
        .windows(4)
        .any(|w| w[0] == 0xF3 && (0x40..=0x4F).contains(&w[1]) && w[2..] == [0x0F, 0xB8]);
    plain || rex
}

// x86-64's instruction levels: an ARM64 machine has none of them.
#[cfg(target_arch = "x86_64")]
#[test]
fn the_default_cpu_is_baseline_x86_64_and_cpu_levels_add_instructions() {
    // `args()` keeps the value unknown until the program runs, so LLVM
    // can't fold the count away: 12345 has six bits set.
    let src = "fun main(args: string[]): i32 { let x = args.len.truncate<u64>() * 12345; x.count_ones().truncate<i32>() }\n";
    let (baseline, code) = object_and_exit(src, Cpu::default());
    assert_eq!(code, Some(6));
    assert!(!has_popcnt(&baseline), "baseline x86-64 has no popcnt");
    let (v2, code) = object_and_exit(src, Cpu::V2);
    assert_eq!(code, Some(6));
    assert!(has_popcnt(&v2), "x86-64-v2 counts bits with popcnt");
}

/// The signal that ended a program: none on Windows, which has none.
fn signal(status: &ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

/// Runs `src` at -O0 and -O2, asserts both agree, and returns the status.
fn run(src: &str) -> ExitStatus {
    let o0 = build_and_run(src, OptLevel::O0);
    let o2 = build_and_run(src, OptLevel::O2);
    assert_eq!(
        (o0.code(), signal(&o0)),
        (o2.code(), signal(&o2)),
        "{src}: -O0 vs -O2"
    );
    o0
}

fn exit_code(body: &str) -> Option<i32> {
    run(&format!("fun main(): i32 {{ {body} }}")).code()
}

#[test]
fn milestone_1_program_exits_with_14() {
    assert_eq!(exit_code("2 + 3 * 4"), Some(14));
}

#[test]
fn division_truncates_and_remainder_takes_the_dividends_sign() {
    // -3 as the low 8 bits of an exit status is 253; Windows keeps all 32.
    let minus_three = if cfg!(unix) { 253 } else { -3 };
    assert_eq!(exit_code("-7 / 2"), Some(minus_three));
    assert_eq!(exit_code("7 % -3"), Some(1));
    assert_eq!(exit_code("-(3 - 10)"), Some(7));
}

#[test]
fn integer_overflow_panics() {
    for body in [
        "let x: i64 = 9223372036854775807; (x + 1).truncate<i32>()",
        "let x: i32 = -2147483648; let y = -x; y",
        "let b: u8 = 16; (b * b) as i32",
    ] {
        assert_eq!(exit_code(body), Some(PANIC), "{body}");
    }
}

#[test]
fn bad_divisions_panic() {
    for body in [
        "1 / 0",
        "1 % 0",
        "let m: i64 = -9223372036854775808; (m / -1).truncate<i32>()",
    ] {
        let status = run(&format!("fun main(): i32 {{ {body} }}"));
        assert_eq!(status.code(), Some(PANIC), "{body}: {status:?}");
    }
}

#[test]
fn void_main_exits_with_zero() {
    assert_eq!(run("fun main() { }").code(), Some(0));
    assert_eq!(run("fun main() { 5 }").code(), Some(0));
}

#[test]
fn link_failure_reports_cc_stderr() {
    let dir = TempDir::new();
    let missing = Path::new("/nonexistent/lugha/prog.o");
    match link::link(&[missing], &dir.0.join("prog")) {
        Err(LinkError::Failed { stderr, .. }) => assert!(!stderr.is_empty()),
        other => panic!("expected LinkError::Failed, got {other:?}"),
    }
}

#[test]
fn run_programs_agree_at_o0_and_o2() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
    let mut checked = 0;
    for dir in [
        "basics/control_flow",
        "basics/checker",
        "c/runtime",
        "basics/heap",
        "types/enums",
        "types/methods",
        "collections/growable_arrays",
        "patterns/equality",
        "basics/swap",
        "basics/place_changes",
        "runtime/slot_sharing",
    ] {
        for entry in std::fs::read_dir(root.join(dir)).expect("program dir exists") {
            let path = entry.expect("entry").path();
            let exit = path.with_extension("exit");
            let case = format!("{dir}/{}", path.file_name().unwrap().to_string_lossy());
            if path.extension().is_some_and(|e| e == "la") && exit.exists() && !known(&case) {
                let src = std::fs::read_to_string(&path).expect("program is UTF-8");
                let expected: i32 = std::fs::read_to_string(&exit)
                    .expect(".exit")
                    .trim()
                    .parse()
                    .expect("integer");
                // `run` asserts -O0 and -O2 agree; a trap shows as 128 + signal, as in `lughac run`.
                let status = run(&src);
                let code = status.code().or(signal(&status).map(|s| 128 + s));
                assert_eq!(code, Some(expected), "{}", path.display());
                checked += 1;
            }
        }
    }
    assert!(checked >= 25, "only {checked} run programs found");
}

/// Whether `case` is expected to fail on this system: on Windows, a case
/// in `tests/windows/known.txt`.
fn known(case: &str) -> bool {
    cfg!(windows)
        && std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/windows/known.txt"
        ))
        .expect("known.txt")
        .lines()
        .any(|line| line.split(" — ").next() == Some(case))
}

#[test]
fn let_initialiser_reads_the_outer_binding() {
    assert_eq!(exit_code("let x: i32 = 2; let x = x + 1; x"), Some(3));
}

// Unix only: Windows has no system `cc`; its runtime is compiled by zig in
// every build.
#[cfg(unix)]
#[test]
fn runtime_compiles_without_warnings() {
    let dir = TempDir::new();
    let source = dir.0.join("lugha_rt.c");
    std::fs::write(
        &source,
        lugha::link::runtime_source(lugha::link::System::host()).as_bytes(),
    )
    .expect("temp dir is writable");
    let out = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-c"])
        .arg(&source)
        .arg("-o")
        .arg(dir.0.join("lugha_rt.o"))
        .output()
        .expect("cc runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Struct, enum, `Option`, tuple and function results through every kind of
/// call return through a hidden pointer: the program's
/// exit code is a checksum of them all, the same at -O0 and -O2.
#[test]
fn aggregate_results_survive_every_kind_of_call() {
    let src = "struct P { x: i64, y: i64 }
enum E { A(i64), B(P), C }
interface Make { fun make(self, n: i64): P; }
struct M { k: i64 }
impl Make for M { fun make(self, n: i64): P = P { x: n * self.k, y: 1 }; }
impl P {
    fun flip(self): P = P { x: self.y, y: self.x };
}
impl Add for P {
    fun add(self, o: P): P = P { x: self.x + o.x, y: self.y + o.y };
}
fun direct(n: i64): P = P { x: n, y: n + 1 };
fun e(n: i64): E = if n > 0 { E.B(direct(n)) } else { E.C };
fun o(n: i64): Option<P> = if n > 2 { Some(direct(n)) } else { None };
fun t(n: i64): (P, i64) = (direct(n), n);
fun adder(k: i64): fun(i64): P = fun(n: i64): P = P { x: n + k, y: 0 };
fun through(m: Make, n: i64): P = m.make(n);
fun early(n: i64): P {
    if n == 0 { return P { x: 100, y: 0 }; }
    direct(n).flip()
}
fun main(): i32 {
    let a = direct(1);
    let b = a.flip();
    let c = a + b;
    let d = match e(2) { .B(p) => p.x, .A(n) => n, .C => 0 };
    let f = match o(3) { .Some(p) => p.y, .None => 0 };
    let (g, h) = t(4);
    let add5 = adder(5);
    let i = add5(1);
    let j = through(M { k: 3 }, 2);
    let k = early(0);
    let l = early(7);
    let sum = a.x + b.x + c.x + c.y + d + f + g.x + h + i.x + j.x + k.x + l.x;
    sum.truncate<i32>()
}
";
    // 1 + 2 + 3 + 3 + 2 + 4 + 4 + 4 + 6 + 6 + 100 + 8
    assert_eq!(run(src).code(), Some(143));
}

/// Struct values split into fields: joins from `if`
/// and `match`, a loop carrying a struct, nested structs, enum payloads,
/// and struct, function and interface values passed as arguments, all
/// agreeing at -O0 and -O2.
#[test]
fn split_struct_values_behave_as_whole_ones() {
    let src = "struct In { a: i64, b: bool } with Eq
struct Out { i: In, n: i64 } with Eq
enum Shape { Dot, Box(i64, i64), Ring(In) }
interface Area { fun area(self): i64; }
struct Sq { s: i64 }
impl Area for Sq { fun area(self): i64 = self.s * self.s; }
fun pick(c: bool, x: Out, y: Out): Out = if c { x } else { y };
fun size(s: Shape): i64 = match s { .Dot => 1, .Box(w, h) => w * h, .Ring(i) => if i.b { i.a } else { 0 } };
fun twice(f: fun(i64): i64, n: i64): i64 = f(f(n));
fun area_of(a: Area): i64 = a.area();
fun same(p: Out, q: Out): bool = p == q;
fun main(): i32 {
    let x = Out { i: In { a: 2, b: true }, n: 3 };
    let y = Out { i: In { a: 5, b: false }, n: 7 };
    let mut acc = Out { i: In { a: 0, b: false }, n: 0 };
    for k in 0..4 {
        let p = pick(k % 2 == 0, x, y);
        acc = Out { i: In { a: acc.i.a + p.i.a, b: p.i.b }, n: acc.n + p.n };
    }
    let shapes = [Shape.Dot, Shape.Box(3, 4), Shape.Ring(In { a: 9, b: true })];
    let mut total = 0;
    for s of shapes { total += size(s); }
    let add3 = fun(n: i64): i64 = n + 3;
    let eq = if same(x, x) && !same(x, y) { 1 } else { 0 };
    let r = acc.i.a + acc.n + total + twice(add3, 1) + area_of(Sq { s: 4 }) + eq;
    r.truncate<i32>()
}
";
    // acc: a = 2+5+2+5 = 14, n = 3+7+3+7 = 20; total = 1 + 12 + 9 = 22;
    // twice = 7; area = 16; eq = 1.
    assert_eq!(run(src).code(), Some(14 + 20 + 22 + 7 + 16 + 1));
}

#[test]
fn optimised_frames_share_their_slots() {
    // 1500 levels of the 12-arm match fit the stack only if -O2 shares the
    // arms' slots too: without sharing, each `walk` frame is ~26 KB and the
    // recursion overflows 8 MB.
    let src = include_str!("programs/runtime/small_frames/deep_match.la")
        .replace("build(400)", "build(1500)");
    assert_eq!(build_and_run(&src, OptLevel::O2).code(), Some(0));
}
