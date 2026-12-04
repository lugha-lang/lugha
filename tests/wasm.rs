//! WebAssembly modules for a host that gives nothing
//! (`build --shared --target=wasm32-unknown-unknown`): a module imports
//! nothing and exports its `extern fun`s and `memory`; its functions give
//! the answers the native build of the same code gives; a panic traps the
//! call; C linked with `[link] c` exports what a host calls and passes bytes
//! both ways; and what needs a host is refused before linking (E0515,
//! E0334, E0339, exit 2 for `run`, a program and `--jni`). Building needs
//! zig, running the modules the `wasmtime` CLI; without them each test
//! prints a note and passes, unless `LUGHA_CROSS_TESTS=required`. The
//! refusals need neither.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "common/cross.rs"]
mod cross;

const WASM: &str = "wasm32-unknown-unknown";

/// An empty temporary folder, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-wasm-{}-{n}", std::process::id()));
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

/// Builds `main.la` in `t` into `out.wasm`, checking that it imports
/// nothing and names each of `exports`; its path.
fn module(t: &Temp, exports: &[&str]) -> PathBuf {
    let out = lughac(
        &t.0,
        &[
            "build", "--shared", "--target", WASM, "main.la", "-o", "out.wasm",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let path = t.0.join("out.wasm");
    let bytes = std::fs::read(&path).expect("the module was written");
    assert_eq!(lugha::link::wasm::imports(&bytes), Some(Vec::new()));
    for name in exports.iter().chain(&["memory"]) {
        let named = bytes.windows(name.len()).any(|w| w == name.as_bytes());
        assert!(named, "exports {name}");
    }
    path
}

/// `wasmtime run --invoke f module args`: the call's printed result, or
/// the run's output when it fails.
fn invoke(module: &Path, f: &str, args: &[&str]) -> Result<String, Output> {
    let out = Command::new("wasmtime")
        .args(["run", "--invoke", f])
        .arg(module)
        .args(args)
        .output()
        .expect("wasmtime runs");
    match out.status.success() {
        true => Ok(text(&out.stdout).trim().to_string()),
        false => Err(out),
    }
}

const SUM: &str = "extern fun sum_to(n: i64): i64 {
    let mut total = 0;
    for i in 1..n + 1 {
        total += i;
    }
    total
}

fun down(n: i64): i64 = if n == 0 { 0 } else { 1 + down(n - 1) };

extern fun depth(n: i64): i64 = down(n);
";

#[test]
fn a_module_imports_nothing_and_a_panic_traps_its_call() {
    if !cross::ready("a_module_imports_nothing", &["zig"]) {
        return;
    }
    let t = Temp::new();
    t.write("main.la", SUM);
    let wasm = module(&t, &["sum_to", "depth"]);
    if !cross::ready("a_module_imports_nothing (running)", &["wasmtime"]) {
        return;
    }
    assert_eq!(invoke(&wasm, "sum_to", &["10"]).unwrap(), "55");
    // 10^10 * (10^10 + 1) / 2 overflows `i64`, which panics.
    let overflow = invoke(&wasm, "sum_to", &["10000000000"]).unwrap_err();
    assert!(
        text(&overflow.stderr).contains("unreachable"),
        "{overflow:?}"
    );
    // Past the stack check, or the engine's own stack: a trap either way.
    assert!(invoke(&wasm, "depth", &["100000000"]).is_err());
    assert_eq!(invoke(&wasm, "depth", &["1000"]).unwrap(), "1000");
}

/// Strings, arrays, maps, structs, enums, closures, interfaces and
/// generics, folded into one number.
const FEATURES: &str = "interface Shape {
    fun area(self): f64;
}

struct Rect { w: f64, h: f64 }

impl Shape for Rect {
    fun area(self): f64 = self.w * self.h;
}

struct Circle { r: f64 }

impl Shape for Circle {
    fun area(self): f64 = 3.0 * self.r * self.r;
}

enum Op {
    Add(i64),
    Mul(i64),
    Neg,
}

fun run(op: Op, x: i64): i64 = match op {
    .Add(n) => x + n,
    .Mul(n) => x * n,
    .Neg => -x,
};

fun largest<T: Ord>(xs: T[]): Option<T> {
    let mut best: Option<T> = None;
    for x of xs {
        best = match best {
            .Some(b) if b >= x => Some(b),
            _ => Some(x),
        };
    }
    best
}

extern fun features(n: i64): i64 {
    let words = \"the quick brown fox jumps over the lazy dog\".split(\" \");
    let mut counts: Map<string, i64> = Map {};
    for w of words {
        counts.insert(w, counts.get(w).unwrap_or(0) + 1);
    }
    let text = \"{n}-{words.len}-{counts.get(\"the\").unwrap_or(0)}\";
    let shapes: Shape[] = [Rect { w: 2.0, h: 3.0 }, Circle { r: 1.0 }];
    let area = shapes.map(fun(s) = s.area()).fold(0.0, fun(a, b) = a + b);
    let scale = n + 1;
    let scaled = [1, 2, 3].map(fun(x) = x * scale);
    let ops = [Op.Add(5), Op.Mul(3), Op.Neg];
    let folded = ops.fold(n, fun(acc, op) = run(op, acc));
    let top = largest(scaled).unwrap_or(0) + largest([\"b\", \"a\"]).unwrap_or(\"\").len;
    text.len * 1000 + (area * 10.0).round<i64>() + folded + top + counts.len
}
";

#[test]
fn a_module_gives_the_answers_the_native_build_gives() {
    if !cross::ready("a_module_gives_the_native_answers", &["zig", "wasmtime"]) {
        return;
    }
    let t = Temp::new();
    t.write("main.la", FEATURES);
    let wasm = module(&t, &["features"]);
    let native = Temp::new();
    let main = "\nfun main(console: Console) {\n    console.println(features(7));\n}\n";
    native.write("main.la", &format!("{FEATURES}{main}"));
    let out = lughac(&native.0, &["run", "main.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let expected = text(&out.stdout).trim().to_string();
    assert_eq!(invoke(&wasm, "features", &["7"]).unwrap(), expected);
}

/// A host's glue in C, shaped as Rapidkoi's guests are: `alloc`, and
/// `handle` taking a request's bytes and giving back where its answer is;
/// `selftest` makes a request and checks the answer, as a host would.
const GLUE: &str = r#"#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct { int32_t a; int32_t b; } Pair;
typedef struct { double x; } One;

int64_t app_handle(int64_t len);
int64_t app_sum(Pair p);

static const uint8_t *in_buf;
static uint8_t *out_buf;
static int32_t out_len;

void glue_read(uint8_t *dst, int64_t len) { memcpy(dst, in_buf, (size_t)len); }

void glue_write(const uint8_t *src, int64_t len) {
    free(out_buf);
    out_buf = malloc((size_t)len);
    memcpy(out_buf, src, (size_t)len);
    out_len = (int32_t)len;
}

Pair glue_swap(Pair p) { return (Pair){p.b, p.a}; }
One glue_half(One o) { return (One){o.x / 2}; }

__attribute__((export_name("alloc"))) int32_t koi_alloc(int32_t n) {
    return (int32_t)(uintptr_t)malloc((size_t)n);
}

__attribute__((export_name("handle"))) int64_t handle(int32_t sp, int32_t sl, int32_t ep, int32_t el) {
    (void)sp;
    (void)sl;
    in_buf = (const uint8_t *)(uintptr_t)ep;
    app_handle(el);
    return ((int64_t)(uint32_t)(uintptr_t)out_buf << 32) | (uint32_t)out_len;
}

/* 1 when "hello" comes back reversed with its length, times 10000, plus
 * the struct round trip's answer. */
__attribute__((export_name("selftest"))) int64_t selftest(void) {
    int32_t at = koi_alloc(5);
    memcpy((void *)(uintptr_t)at, "hello", 5);
    int64_t r = handle(0, 0, at, 5);
    const uint8_t *answer = (const uint8_t *)(uintptr_t)(uint32_t)(r >> 32);
    int ok = (uint32_t)r == 6 && memcmp(answer, "olleh", 5) == 0 && answer[5] == 5;
    return ok * 10000 + app_sum((Pair){3, 4});
}
"#;

const APP: &str = "extern struct Pair { a: i32, b: i32 }
extern struct One { x: f64 }

extern fun glue_read(mut buf: u8[], len: i64);
extern fun glue_write(buf: u8[], len: i64);
extern fun glue_swap(p: Pair): Pair;
extern fun glue_half(o: One): One;

extern fun app_handle(len: i64): i64 {
    let mut buf: u8[] = [];
    for _ in 0..len {
        buf.push(0);
    }
    glue_read(mut buf, len);
    let mut out: u8[] = [];
    let mut i = len - 1;
    while i >= 0 {
        out.push(buf[i]);
        i -= 1;
    }
    out.push(len.truncate<u8>());
    glue_write(out, out.len);
    out.len
}

extern fun app_sum(p: Pair): i64 {
    let s = glue_swap(p);
    let h = glue_half(One { x: 9.0 });
    (s.a as i64) * 1000 + (s.b as i64) + h.x.round<i64>()
}
";

#[test]
fn c_glue_exports_what_a_host_calls_and_passes_bytes_both_ways() {
    if !cross::ready("c_glue_passes_bytes", &["zig"]) {
        return;
    }
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"koi\"\n\n[link]\nc = [\"glue.c\"]\n",
    );
    t.write("glue.c", GLUE);
    t.write("main.la", APP);
    let wasm = module(&t, &["app_handle", "alloc", "handle", "selftest"]);
    if !cross::ready("c_glue_passes_bytes (running)", &["wasmtime"]) {
        return;
    }
    // Swapped (4, 3) and half of 9.0, rounded: 4003 + 5.
    assert_eq!(invoke(&wasm, "selftest", &[]).unwrap(), "14008");
}

const BYTES: &str = "extern fun sum(data: u8[]): i64 {
    let mut total = 0;
    for b of data {
        total += b as i64;
    }
    total
}

extern fun picture(n: i64): Option<u8[]> = if n == 0 { Some([137, 80]) } else { None };
";

const BYTES_GLUE: &str = r#"#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

typedef struct LughaBytes { uint8_t *data; size_t len; } LughaBytes;
int64_t sum(const uint8_t *data, size_t data_len);
LughaBytes picture(int64_t n);

/* The sum of 1, 2 and 255, times 1000; the picture's length times 10 and
 * its first byte's last digit; 100000 when the other is None. */
__attribute__((export_name("bytes_selftest"))) int64_t bytes_selftest(void) {
    uint8_t in[3] = {1, 2, 255};
    LughaBytes p = picture(0);
    LughaBytes none = picture(1);
    int64_t r = sum(in, 3) * 1000 + (int64_t)p.len * 10 + p.data[0] % 10;
    free(p.data);
    return r + (none.data == NULL && none.len == 0 ? 100000 : 0);
}
"#;

#[test]
fn bytes_cross_a_module_s_exports_with_32_bit_counts() {
    if !cross::ready("bytes across wasm exports", &["zig"]) {
        return;
    }
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"koi\"\n\n[link]\nc = [\"glue.c\"]\n",
    );
    t.write("glue.c", BYTES_GLUE);
    t.write("main.la", BYTES);
    let wasm = module(&t, &["sum", "picture", "bytes_selftest"]);
    if !cross::ready("bytes across wasm exports (running)", &["wasmtime"]) {
        return;
    }
    assert_eq!(invoke(&wasm, "bytes_selftest", &[]).unwrap(), "358027");
}

#[test]
fn a_call_to_c_nothing_defines_fails_the_link_naming_it() {
    if !cross::ready("a_call_to_c_nothing_defines", &["zig"]) {
        return;
    }
    let t = Temp::new();
    let source =
        "extern fun missing_c(x: i32): i32;\n\nextern fun call_it(x: i32): i32 = missing_c(x);\n";
    t.write("main.la", source);
    let out = lughac(&t.0, &["build", "--shared", "--target", WASM, "main.la"]);
    assert_ne!(out.status.code(), Some(0));
    assert!(
        text(&out.stderr).contains("missing_c"),
        "{}",
        text(&out.stderr)
    );
    assert!(!t.0.join("main.wasm").exists());
}

/// What a module can't do, each with what E0515's help says of it.
const REFUSED: [(&str, &str); 10] = [
    (
        "fun work(n: i64): i64 = n * 2;\n\nextern fun go(n: i64): i64 {\n    let r = scope s {\n        s.spawn(work(n)).join().unwrap()\n    };\n    n\n}\n",
        "makes a scope",
    ),
    (
        "extern fun go(n: i64): i64 {\n    let (tx, rx) = Chan<i64>.new(1);\n    n\n}\n",
        "`Chan.new` makes a channel",
    ),
    (
        "import std.task;\n\nfun nap() {\n    task.sleep(5);\n}\n\nextern fun go(n: i64): i64 {\n    nap();\n    n\n}\n",
        "`nap` calls `task.sleep`, which uses the operating system",
    ),
    (
        "extern fun go(n: i64): i64 {\n    debug(n);\n    n\n}\n",
        "`debug` prints",
    ),
    (
        "extern blocking fun usleep(us: u32): i32;\n\nextern fun go(n: i64): i64 {\n    usleep(10);\n    n\n}\n",
        "`usleep` calls C that blocks",
    ),
    (
        "extern fun go(n: i64): i64 {\n    let r = scope s {\n        n + 1\n    };\n    n\n}\n",
        "`scope` makes a scope for tasks",
    ),
    (
        "extern fun now(clock: Clock): i64 = 0;\n",
        "`now` takes `Clock`, a capability",
    ),
    (
        "struct Tally { start: i64 }\n\nextern fun first(t: Held<Tally>): i64 = 1;\n",
        "`first` takes `Held<Tally>`, a held value",
    ),
    (
        "struct Tally { start: i64 }\n\nextern fun none(): Option<Held<Tally>> = None;\n",
        "`none` returns `Option<Held<Tally>>`, a held value",
    ),
    (
        "extern fun idle(s: Scope) {}\n",
        "`idle` takes `Scope`, a scope C opened",
    ),
];

#[test]
fn what_needs_a_host_is_e0515_before_anything_is_built() {
    for (source, why) in REFUSED {
        let t = Temp::new();
        t.write("main.la", source);
        let out = lughac(&t.0, &["build", "--shared", "--target", WASM, "main.la"]);
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains("error[E0515]"), "{source}\n{stderr}");
        assert!(stderr.contains(why), "{source}\n{stderr}");
        // A native library of the same code is fine.
        let check = lughac(&t.0, &["check", "main.la"]);
        assert!(!text(&check.stderr).contains("E0515"), "{source}");
    }
}

#[test]
fn programs_openssl_libraries_running_and_java_are_refused() {
    let t = Temp::new();
    t.write("main.la", "fun main() {}\n");
    let program = lughac(&t.0, &["build", "--target", WASM, "main.la"]);
    assert_eq!(program.status.code(), Some(2));
    assert!(text(&program.stderr).contains("add `--shared`"));
    let shared = lughac(&t.0, &["build", "--shared", "--target", WASM, "main.la"]);
    assert!(text(&shared.stderr).contains("E0338"));
    let run = lughac(&t.0, &["run", "--target", WASM, "main.la"]);
    assert_eq!(run.status.code(), Some(2));
    assert!(text(&run.stderr).contains("isn't a program"));
    t.write("main.la", "extern fun one(): i64 = 1;\n");
    let jni = lughac(
        &t.0,
        &[
            "build", "--shared", "--jni", "com.x.Y", "--target", WASM, "main.la",
        ],
    );
    assert_eq!(jni.status.code(), Some(2));
    t.write(
        "lugha.toml",
        "[package]\nname = \"libs\"\n\n[link]\nlibs = [\"z\"]\n",
    );
    let libs = lughac(&t.0, &["build", "--shared", "--target", WASM, "main.la"]);
    assert!(
        text(&libs.stderr).contains("E0339"),
        "{}",
        text(&libs.stderr)
    );
    t.write("lugha.toml", "[package]\nname = \"tls\"\n");
    t.write(
        "main.la",
        "import std.crypto;\n\nextern fun one(): i64 = 1;\n",
    );
    let ssl = lughac(&t.0, &["build", "--shared", "--target", WASM, "main.la"]);
    assert!(text(&ssl.stderr).contains("E0334"), "{}", text(&ssl.stderr));
}
