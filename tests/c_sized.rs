//! C's own integer types (`c_long`, `c_size`, …) at every boundary, on
//! targets whose widths differ: 64-bit Linux (`long` and `size_t` 8
//! bytes), 32-bit ARM (both 4), Windows (`long` 4, `size_t` 8) and
//! WebAssembly (both 4). One program with a C file of its own passes them
//! as arguments and results, through `out`, `ptr` and `mut`, in extern
//! struct fields, to and from callbacks, and into a function C calls by
//! name; it prints the same on each. A value C's type can't hold there
//! panics. Without zig, qemu-arm or wasmtime those runs print a note and
//! pass, unless `LUGHA_CROSS_TESTS=required`; without Wine the Windows
//! build is only built, as in `tests/windows.rs`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "common/cross.rs"]
mod cross;

/// An empty temporary folder, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-c-sized-{}-{n}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir is writable");
        Temp(dir)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).expect("temp dir is writable");
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn lughac(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(args)
        .current_dir(cwd)
        .env_remove("LUGHA_CC")
        .output()
        .expect("lughac runs")
}

const C_FILE: &str = r#"#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef struct { long a; size_t n; int32_t tag; } Mixed;

void measure(const char *s, size_t *out, long *io) {
    *out = strlen(s);
    *io *= 2;
}

long read_long(const long *p) { return *p + 1; }

Mixed bump(Mixed m) {
    m.a -= 1;
    m.n += 10;
    m.tag += 100;
    return m;
}

long each_size(long (*cb)(size_t)) { return cb((size_t)41) + 1; }

void halve(long *io) { *io /= 2; }

long twice(size_t n);
long call_twice(void) { return twice((size_t)21) - 50; }

long negate_through(long (*cb)(long)) { return cb(-5); }

int widths(void) { return (int)(sizeof(long) * 10 + sizeof(size_t)); }
"#;

const PROGRAM: &str = "extern struct Mixed { a: c_long, n: c_size, tag: i32 }

extern fun measure(s: string, out n: c_size, mut io: c_long);
extern fun read_long(ptr p: c_long): c_long;
extern fun bump(m: Mixed): Mixed;
extern fun each_size(cb: direct fun(c_size): c_long): c_long;
extern fun halve(mut io: c_long);
extern fun call_twice(): c_long;
extern fun negate_through(cb: direct fun(c_long): c_long): c_long;
extern fun widths(): i32;

extern fun twice(n: c_size): c_long = n * 2;

fun main(console: Console) {
    let mut n = 0;
    let mut io = -21;
    measure(\"lugha\", out n, mut io);
    console.println(\"{n} {io} {read_long(ptr 41)}\");
    let mut m = bump(Mixed { a: -1, n: 5, tag: 1 });
    m.a = m.a - 10;
    console.println(\"{m.a} {m.n} {m.tag}\");
    let mut h = -7;
    halve(mut h);
    console.println(\"{each_size(fun(k: i64): i64 = k * 2)} {h} {call_twice()}\");
    console.println(negate_through(fun(x: i64): i64 = x * 3));
    console.println(widths());
}
";

/// What the program prints but its last line, C's widths there.
const EXPECTED: &str = "5 -42 42\n-12 15 101\n83 -3 -8\n-15\n";

fn package() -> Temp {
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"sized\"\n\n[link]\nc = [\"sized.c\"]\n",
    );
    t.write("sized.c", C_FILE);
    t.write("main.la", PROGRAM);
    t
}

/// Builds the package for `target` into `exe`, which must succeed.
fn build(t: &Temp, target: &str, exe: &str) {
    let out = lughac(&t.0, &["build", "main.la", "--target", target, "-o", exe]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{target}: {}",
        text(&out.stderr)
    );
}

#[test]
fn every_boundary_is_right_on_this_machine() {
    let t = package();
    let out = lughac(&t.0, &["run", "main.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let long = if cfg!(windows) { 4 } else { 8 };
    assert_eq!(text(&out.stdout), format!("{EXPECTED}{}\n", long * 10 + 8));
}

#[test]
fn every_boundary_is_right_on_32_bit_arm() {
    if !cross::ready("c_sized on 32-bit ARM", &["zig", "qemu-arm"]) {
        return;
    }
    let t = package();
    build(&t, "armv7-unknown-linux-musleabihf", "arm");
    let out = Command::new("qemu-arm")
        .arg(t.0.join("arm"))
        .output()
        .expect("qemu-arm runs");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), format!("{EXPECTED}44\n"));
}

#[test]
fn every_boundary_is_right_on_windows() {
    if !cross::ready("c_sized on Windows", &["zig"]) {
        return;
    }
    let t = package();
    build(&t, "x86_64-pc-windows-gnu", "win.exe");
    // Built either way; run where Wine is, as tests/windows.rs does.
    let Ok(out) = Command::new("wine")
        .arg(t.0.join("win.exe"))
        .env("WINEDEBUG", "-all")
        .output()
    else {
        eprintln!("c_sized on Windows: built, not run: no wine");
        return;
    };
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // `long` is 4 bytes there, `size_t` 8.
    assert_eq!(text(&out.stdout), format!("{EXPECTED}48\n"));
}

const NARROW: &str = "extern fun labs(x: c_long): c_long;

fun main(console: Console) {
    console.println(labs(-2_000_000_000));
    console.println(labs(3_000_000_000));
}
";

#[test]
fn a_value_c_s_long_cannot_hold_panics_where_it_is_32_bits() {
    if !cross::ready("c_sized narrowing", &["zig", "qemu-arm"]) {
        return;
    }
    let t = Temp::new();
    t.write("main.la", NARROW);
    build(&t, "armv7-unknown-linux-musleabihf", "arm");
    let out = Command::new("qemu-arm")
        .arg(t.0.join("arm"))
        .output()
        .expect("qemu-arm runs");
    assert_eq!(out.status.code(), Some(101));
    assert_eq!(text(&out.stdout), "2000000000\n");
    assert!(
        text(&out.stderr)
            .contains("panic: 3000000000 doesn't fit C's long (32 bits) here at main.la:5:26"),
        "{}",
        text(&out.stderr)
    );
    // 64-bit Linux's `long` holds it.
    let native = lughac(&t.0, &["run", "main.la"]);
    if !cfg!(windows) {
        assert_eq!(text(&native.stdout), "2000000000\n3000000000\n");
    }
}

#[test]
fn a_wasm_module_takes_and_gives_32_bit_values() {
    if !cross::ready("c_sized as a wasm module", &["zig", "wasmtime"]) {
        return;
    }
    let t = Temp::new();
    t.write(
        "main.la",
        "extern fun labs(x: c_long): c_long;\nextern fun strlen(s: string): c_size;\n\n\
         extern fun twice(n: c_size): c_long = labs(-n * 2) + strlen(\"lugha\");\n",
    );
    let out = lughac(
        &t.0,
        &[
            "build",
            "--shared",
            "--target",
            "wasm32-unknown-unknown",
            "main.la",
            "-o",
            "m.wasm",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let run = |arg: &str| {
        Command::new("wasmtime")
            .args(["run", "--invoke", "twice"])
            .arg(t.0.join("m.wasm"))
            .arg(arg)
            .output()
            .expect("wasmtime runs")
    };
    let ok = run("21");
    assert_eq!(text(&ok.stdout).trim(), "47", "{}", text(&ok.stderr));
    // 3 000 000 000 doesn't fit C's 32-bit `long`: the call traps.
    assert!(!run("1500000000").status.success());
}

#[test]
fn the_header_names_c_s_own_types() {
    let t = Temp::new();
    t.write(
        "main.la",
        "extern fun twice(n: c_size, m: c_ssize): c_long = n + m;\n",
    );
    let out = lughac(&t.0, &["build", "--shared", "main.la", "-o", "libmain.so"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let header = std::fs::read_to_string(t.0.join("main.h")).expect("the header is written");
    assert!(header.contains("#include <stddef.h>"), "{header}");
    assert!(
        header.contains("long twice(size_t n, ptrdiff_t m);"),
        "{header}"
    );
}

const VIEWS_C: &str = r#"#include <stddef.h>
#include <stdint.h>
static size_t sizes[3] = { 7, 8, 9 };
static long longs[2] = { -5, 6 };
static uintptr_t pointers[1] = { 42 };
size_t *sizes_at(void) { return sizes; }
long *longs_at(void) { return longs; }
uintptr_t *pointers_at(void) { return pointers; }
long longs_sum(void) { return longs[0] + longs[1]; }
long through(long (*cb)(const size_t *, size_t)) {
    size_t xs[2] = { 3, 4 };
    return cb(xs, 2);
}
long after(long (*cb)(const uint32_t *, size_t, uint32_t)) {
    uint32_t xs[3] = { 1, 2, 3 };
    return cb(xs, 3, 100);
}
"#;

const VIEWS: &str = "extern fun sizes_at(): CPtr;
extern fun longs_at(): CPtr;
extern fun pointers_at(): CPtr;
extern fun longs_sum(): c_long;
extern fun through(cb: direct fun(View<c_size>): c_long): c_long;
extern fun after(cb: direct fun(View<u32>, u32): c_long): c_long;

fun main(console: Console) {
    console.println(sizes_at().view(3, fun(v: View<c_size>): i64 = v[0] + v[1] + v[2]));
    console.println(sizes_at().view(3, fun(v: View<c_size>): i64[] = v.to_array()).debug());
    longs_at().view(2, fun(v: MutView<c_long>) { v[0] = v[0] * 10; v[1] += 1; });
    console.println(longs_sum());
    longs_at().view(2, fun(v: MutView<c_long>) { v.copy_from([1, 2]); });
    console.println(longs_sum());
    console.println(pointers_at().view(1, fun(v: View<c_uintptr>): u64 = v[0]));
    console.println(through(fun(v: View<c_size>): i64 { let mut t = 0; for x of v { t += x; } t }));
    console.println(after(fun(v: View<u32>, k: u32): i64 = (v[0] + v[1] + v[2]) as i64 + v.len * (k as i64)));
    longs_at().view(2, fun(v: MutView<c_long>) { v[0] = 3_000_000_000; });
    console.println(longs_sum());
}
";

/// What the views program prints before its last write, on every target:
/// `after`'s line checks a view's count (C's `size_t`) and the parameter
/// after it arrive whole.
const VIEWS_EXPECTED: &str = "24\n[7, 8, 9]\n-43\n3\n42\n7\n306\n";

fn views_package() -> Temp {
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"views\"\n\n[link]\nc = [\"views.c\"]\n",
    );
    t.write("views.c", VIEWS_C);
    t.write("main.la", VIEWS);
    t
}

#[test]
fn a_view_of_c_s_integers_has_their_width_here() {
    let t = views_package();
    let out = lughac(&t.0, &["run", "main.la"]);
    if cfg!(windows) {
        return;
    }
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), format!("{VIEWS_EXPECTED}3000000002\n"));
}

#[test]
fn a_view_of_c_s_integers_has_their_width_on_32_bit_arm() {
    if !cross::ready("c_sized views on 32-bit ARM", &["zig", "qemu-arm"]) {
        return;
    }
    let t = views_package();
    build(&t, "armv7-unknown-linux-musleabihf", "arm");
    let out = Command::new("qemu-arm")
        .arg(t.0.join("arm"))
        .output()
        .expect("qemu-arm runs");
    assert_eq!(out.status.code(), Some(101), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), VIEWS_EXPECTED);
    assert!(
        text(&out.stderr).contains("doesn't fit C's long (32 bits)"),
        "{}",
        text(&out.stderr)
    );
}

/// A library whose header asserts both C integer widths and a struct.
const LIBRARY: &str = "public extern struct Span { public start: c_size, public end: c_long }

extern fun span_len(s: Span): c_long { s.end - s.start }
";

const HOST: &str =
    "#include \"lib.h\"\nint main(void) { Span s = {1, 3}; return (int)span_len(s); }\n";

/// zig compiling `host.c` in `t` for zig's `target`, against the header there.
fn compile_host(t: &Temp, target: &str) -> Output {
    Command::new("zig")
        .args(["cc", "-target", target, "-std=c11", "-c", "host.c", "-o"])
        .arg(t.0.join("host.o"))
        .current_dir(&t.0)
        .output()
        .expect("zig runs")
}

#[test]
fn a_header_holds_on_its_own_target_and_nowhere_else() {
    if !cross::ready("c_sized headers", &["zig"]) {
        return;
    }
    for (target, zig) in [
        ("armv7-unknown-linux-gnueabihf", "arm-linux-gnueabihf"),
        ("x86_64-pc-windows-gnu", "x86_64-windows-gnu"),
        ("x86_64-unknown-linux-gnu", "x86_64-linux-gnu"),
    ] {
        let t = Temp::new();
        t.write("lib.la", LIBRARY);
        t.write("host.c", HOST);
        let out = lughac(&t.0, &["build", "--shared", "lib.la", "--target", target]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{target}: {}",
            text(&out.stderr)
        );
        let header = std::fs::read_to_string(t.0.join("lib.h")).expect("a header");
        assert!(header.contains("LUGHA_LAYOUT(sizeof(Span)"), "{header}");
        let own = compile_host(&t, zig);
        assert!(own.status.success(), "{target}: {}", text(&own.stderr));
        // Compiled for another target, the header stops C's build.
        let other = if target.starts_with("armv7") {
            "x86_64-linux-gnu"
        } else {
            "arm-linux-gnueabihf"
        };
        let refused = compile_host(&t, other);
        assert!(!refused.status.success(), "{target} on {other}");
        let said = text(&refused.stderr);
        assert!(
            said.contains(&format!("lib.h was written for {target}: ")),
            "{said}"
        );
    }
}

#[test]
fn a_header_compiles_as_cpp_too() {
    // C++ hosts are optional: CI's runners all have one, most machines too.
    if Command::new("c++").arg("--version").output().is_err() {
        eprintln!("c_sized C++ header: skipped: no c++");
        return;
    }
    let t = Temp::new();
    t.write("lib.la", LIBRARY);
    t.write("host.cpp", HOST);
    let out = lughac(&t.0, &["build", "--shared", "lib.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // C++11's `static_assert`, and C++98's no assertions at all.
    for standard in ["-std=c++11", "-std=c++98"] {
        let out = Command::new("c++")
            .args([standard, "-fsyntax-only", "host.cpp"])
            .current_dir(&t.0)
            .output()
            .expect("c++ runs");
        assert!(out.status.success(), "{standard}: {}", text(&out.stderr));
    }
}
