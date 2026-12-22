//! C calls compiled from the experimental MIR (`--via=mir`) at `-O0`
//! and `-O2`: C's strings, integers, handles and structs, pointer
//! parameters, arrays, callbacks and `blocking` calls cross, and views
//! of C's memory and unions read and write it, as in the default build, with the same objects left live (none) and the same
//! exit when C ends the program. A package's own C file takes part
//! through a build with `-o`. C's `out` argument may be an element a
//! type's own `index` gives, handed back through `set_index`.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) at `-O0` and `-O2`, counting and poisoning
/// freed objects, from the MIR and then by default: what each printed,
/// its stderr and code.
fn runs(dir: &Path, file: &str) -> Vec<[(String, String, Option<i32>); 2]> {
    let run = |via: &[&str], level: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .arg("run")
            .args(via)
            .args([level, file])
            .current_dir(dir)
            .env("LUGHA_WORKERS", "1")
            .env("LUGHA_RC_REPORT", "1")
            .env("LUGHA_RC_POISON", "1")
            .output()
            .expect("lughac starts");
        (text(&out.stdout), text(&out.stderr), out.status.code())
    };
    ["-O0", "-O2"]
        .iter()
        .map(|level| [run(&["--via=mir"], level), run(&[], level)])
        .collect()
}

/// `src` as `main.la`, from the MIR: prints `out` and exits 0 leaving
/// nothing live, as the default build does.
fn runs_as_compiled(src: &str, out: &str) {
    let dir = TempDir::with(&[("main.la", src.as_bytes())]);
    for [mir, default] in runs(&dir.0, "main.la") {
        assert_eq!(mir.0, out, "{}", mir.1);
        assert_eq!(mir.2, Some(0));
        // The MIR may make fewer objects than the default build: what
        // matters is that both free every one.
        for stderr in [&mir.1, &default.1] {
            assert!(stderr.contains(" 0 live"), "{stderr}");
        }
        assert_eq!((mir.0, mir.2), (default.0, default.2));
    }
}

#[test]
fn c_strings_integers_and_handles_cross_from_the_mir() {
    // C's own text for error 0, which each C library words its own way.
    let success = if cfg!(windows) {
        "No error"
    } else if cfg!(target_os = "macos") {
        "Undefined error: 0"
    } else {
        "Success"
    };
    runs_as_compiled(OBJECTIVE, &format!("6\n42\n{success}\ntrue\ntrue true\n"));
}

#[test]
fn a_handle_is_a_map_key_from_the_mir() {
    let src = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
               extern fun free(p: CPtr);\n\
               fun main(console: Console) {\n\
               let (p, q) = (c_malloc(8), c_malloc(8));\n\
               let mut names: Map<CPtr, string> = Map {};\n\
               names.insert(p, \"p\");\n\
               names.insert(q, \"q\");\n\
               names.insert(p, \"p again\");\n\
               console.println(\"{names.len} {names[p]} {names[q]}\");\n\
               free(p);\n\
               free(q);\n}\n";
    runs_as_compiled(src, "2 p again q\n");
}

#[test]
fn a_signal_from_c_ends_the_program_as_by_default() {
    let src = "extern fun raise(sig: i32): i32;\n\
               fun main(console: Console) {\n    raise(11);\n    console.println(\"not reached\");\n}\n";
    let dir = TempDir::with(&[("main.la", src.as_bytes())]);
    for [mir, default] in runs(&dir.0, "main.la") {
        // SIGSEGV's exit on Unix; on Windows, C's `raise` ends the program
        // with exit 3, as `abort` does.
        let code = if cfg!(windows) { 3 } else { 139 };
        assert_eq!((mir.0.as_str(), mir.2), ("", Some(code)), "{}", mir.1);
        assert_eq!((mir.0, mir.2), (default.0, default.2));
    }
}

const OBJECTIVE: &str = "extern fun strlen(s: string): c_size;
extern fun labs(x: c_long): c_long;
extern fun strerror(n: i32): string;
extern fun getenv(name: string): Option<string>;
extern \"malloc\" fun c_malloc(n: u64): CPtr;
extern fun free(p: CPtr);

fun main(console: Console) {
    console.println(strlen(\"héllo\"));
    console.println(labs(-42));
    console.println(strerror(0));
    console.println(getenv(\"NO_SUCH_VARIABLE\").is_none());
    let (p, q) = (c_malloc(16), c_malloc(16));
    console.println(\"{p == p} {p != q}\");
    free(p);
    free(q);
}
";

#[test]
fn structs_out_parameters_and_blocking_calls_cross_from_the_mir() {
    runs_as_compiled(LIBC_REST, "142857 1\n0.75 6\n0\n");
}

const LIBC_REST: &str = "extern struct LDiv { quot: c_long, rem: c_long }
extern fun ldiv(a: c_long, b: c_long): LDiv;
extern fun frexp(x: f64, out exp: i32): f64;
extern blocking fun usleep(us: u32): i32;

fun main(console: Console) {
    let d = ldiv(1000000, 7);
    console.println(\"{d.quot} {d.rem}\");
    let mut e: i32 = 0;
    let m = frexp(48.0, out e);
    console.println(\"{m} {e}\");
    console.println(usleep(1000));
}
";

#[test]
fn writes_through_a_types_own_index_from_the_mir() {
    runs_as_compiled(THROUGH_INDEX, "2.5\n0.75 [0, 6]\n");
}

const THROUGH_INDEX: &str = "struct Grid { cells: f64[] }
impl Grid {
    fun index(self, at: i64): f64 = self.cells[at];
    fun set_index(mut self, at: i64, v: f64) { self.cells[at] = v; }
}
struct Exps { es: i32[] }
impl Exps {
    fun index(self, at: i64): i32 = self.es[at];
    fun set_index(mut self, at: i64, v: i32) { self.es[at] = v; }
}
extern fun frexp(x: f64, out exp: i32): f64;

fun main(console: Console) {
    let mut g = Grid { cells: [1.5] };
    g[0] += 1.0;
    console.println(g[0]);
    let mut e = Exps { es: [0, 0] };
    let m = frexp(48.0, out e[1]);
    console.println(\"{m} {e.es.debug()}\");
}
";

#[test]
fn views_of_cs_memory_and_unions_from_the_mir() {
    let src = "extern union U { a: i32, b: f64 }
extern \"malloc\" fun c_malloc(n: u64): CPtr;
extern fun free(p: CPtr);
fun main(console: Console) {
    let mut u = U { a: 7 };
    u.b = 2.5;
    console.println(\"{u.b} {u.debug()}\");
    let p = c_malloc(32);
    p.view(4, fun(v: MutView<i64>) { for i in 0..4 { v[i] = i * 10; } v[1] += 5; });
    let total = p.view(4, fun(v: View<i64>): i64 { let mut t = 0; for x of v { t += x; } t });
    console.println(total);
    p.view(2, fun(v: MutView<i64>) { v.copy_from([5, 6]); });
    console.println(p.view(4, fun(v: View<i64>) = v.slice(1, 4).to_array()).debug());
    console.println(CPtr.null == p);
    free(p);
}
";
    runs_as_compiled(src, "2.5 <union>\n65\n[6, 20, 30]\nfalse\n");
}

/// Views that panic, each with what its message says.
const VIEW_PANICS: [(&str, &str); 5] = [
    (
        "p.view(4, fun(v: View<i64>) = v[4]);",
        "index out of bounds",
    ),
    ("CPtr.null.view(1, fun(v: View<i64>) = v.len);", "NULL CPtr"),
    ("odd.view(1, fun(v: View<i64>) = v.len);", "not aligned"),
    (
        "p.view(4, fun(v: MutView<i64>) { v.copy_from([1]); });",
        "copy_from",
    ),
    (
        "p.view(4, fun(v: View<i64>) = v.slice(2, 5).len);",
        "slice out of bounds",
    ),
];

#[test]
fn a_views_panics_match_from_the_mir() {
    let head = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
                extern fun memchr(p: CPtr, c: i32, n: u64): CPtr;\n\
                fun main(console: Console) {\n\
                let p = c_malloc(32);\n\
                p.view(32, fun(v: MutView<u8>) { for i in 0..32 { v[i] = 0; } v[1] = 7; });\n\
                let odd = memchr(p, 7, 32);\n\
                console.println(\"made\");\n";
    for (body, message) in VIEW_PANICS {
        let src = format!("{head}    {body}\n}}\n");
        let dir = TempDir::with(&[("main.la", src.as_bytes())]);
        for [mir, default] in runs(&dir.0, "main.la") {
            assert_eq!(
                (mir.0.as_str(), mir.2),
                ("made\n", Some(101)),
                "{body}: {}",
                mir.1
            );
            let panic = |stderr: &str| {
                (stderr.lines())
                    .find(|l| l.contains("panic"))
                    .map(str::to_string)
            };
            assert!(mir.1.contains(message), "{body}: {}", mir.1);
            assert_eq!(panic(&mir.1), panic(&default.1), "{body}");
            assert_eq!((mir.0, mir.2), (default.0, default.2), "{body}");
        }
    }
}

/// `main` and its C file `side` as a package, built from the MIR with
/// `-o` and run, then run by default, at `-O0` and `-O2`: both print
/// `out`, exit 0 and leave nothing live.
fn package_runs_as_compiled(main: &str, out: &str) {
    let dir = TempDir::with(&[
        ("main.la", main.as_bytes()),
        ("side.c", SIDE.as_bytes()),
        ("lugha.toml", b"[link]\nc = [\"side.c\"]\n"),
    ]);
    let home = dir.0.to_str().expect("a UTF-8 temp path");
    let env = [
        ("HOME", home),
        ("LUGHA_WORKERS", "1"),
        ("LUGHA_RC_REPORT", "1"),
        ("LUGHA_RC_POISON", "1"),
    ];
    for level in ["-O0", "-O2"] {
        let built = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .args(["build", "--via=mir", level, "main.la", "-o", "prog"])
            .current_dir(&dir.0)
            .envs(env)
            .output()
            .expect("lughac starts");
        assert_eq!(built.status.code(), Some(0), "{}", text(&built.stderr));
        let mir = Command::new(dir.0.join("prog"))
            .current_dir(&dir.0)
            .envs(env)
            .output()
            .expect("the program starts");
        let default = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .args(["run", level, "main.la"])
            .current_dir(&dir.0)
            .envs(env)
            .output()
            .expect("lughac starts");
        for run in [&mir, &default] {
            let stderr = text(&run.stderr);
            assert_eq!(
                (text(&run.stdout).as_str(), run.status.code()),
                (out, Some(0)),
                "{level}: {stderr}"
            );
            assert!(stderr.contains(" 0 live"), "{level}: {stderr}");
        }
    }
}

#[test]
fn a_packages_own_c_takes_structs_pointers_arrays_and_callbacks_from_the_mir() {
    let main = format!(
        "{EXTERNS}\
         fun square(x: i64): i64 = x * x;\n\
         fun main(console: Console) {{\n\
             let m = mid(Pt {{ x: 1.0, y: 2.0 }}, Pt {{ x: 3.0, y: 6.0 }});\n\
             console.println(\"{{m.x}} {{m.y}}\");\n\
             let mut s = Slot {{ n: 0, w: None }};\n\
             fill(out s, 1);\n\
             if let .Some(w) = s.w {{ console.println(\"{{s.n}} {{peek(w)}}\"); }}\n\
             let mut n = 0;\n\
             let mut ok = false;\n\
             let mut w: Option<W> = None;\n\
             get(out n, out ok, out w);\n\
             console.println(\"{{n}} {{ok}} {{w.is_some()}}\");\n\
             bump(mut n, ptr 2.0);\n\
             console.println(n);\n\
             let mut xs = [1, 2, 3];\n\
             let ys = xs;\n\
             twice_all(mut xs, 3);\n\
             console.println(\"{{sum(xs, 3)}} {{sum(ys, 3)}}\");\n\
             let k = 10;\n\
             console.println(apply(4, fun(x: i64): i64 = x + k));\n\
             console.println(apply_plain(5, square));\n\
             console.println(apply_rt(6, fun(x: i64): i64 = x * k));\n\
             let (tx, rx) = Chan<i64>.unbounded();\n\
             let r = scope s2 {{\n\
                 on_event(fun(v: i64) {{ tx.send(v * 10); }});\n\
                 fire(1);\n\
                 fire(2);\n\
             }};\n\
             forget();\n\
             tx.close();\n\
             let mut total = 0;\n\
             for v of rx {{ total += v; }}\n\
             console.println(\"{{r.is_ok()}} {{total}}\");\n\
         }}\n"
    );
    package_runs_as_compiled(
        &main,
        "2.0 4.0\n5 4\n7 true true\n9\n12 6\n14\n25\n60\ntrue 30\n",
    );
}

#[test]
fn option_handles_held_anywhere_match_from_the_mir() {
    let main = format!(
        "{EXTERNS}\
         struct Holder {{ label: string, w: Option<W>, nested: Option<Option<W>> }}\n\
         enum Kept {{ Empty, Full(Option<W>, i64) }}\n\
         fun total(xs: Option<W>[]): i64 {{\n\
             let mut sum = 0;\n\
             for x of xs {{ if let .Some(w) = x {{ sum += peek(w); }} }}\n\
             sum\n\
         }}\n\
         fun main(console: Console) {{\n\
             let mut xs: Option<W>[] = [Some(make(0)), None];\n\
             xs.push(Some(make(1)));\n\
             console.println(total(xs));\n\
             let h = Holder {{ label: \"h\", w: xs[0], nested: Some(xs[2]) }};\n\
             if let .Some(.Some(w)) = h.nested {{ console.println(peek(w)); }}\n\
             let k = Kept.Full(h.w, 2);\n\
             match k {{ .Full(.Some(w), n) => console.println(peek(w) * n), _ => console.println(0) }}\n\
             let r = Ref.new(xs[1]);\n\
             console.println(r.get().is_none());\n\
             r.set(xs[2]);\n\
             match r.get() {{ .Some(w) => console.println(peek(w)), .None => console.println(0) }}\n\
             match xs[0] {{ .Some(w) => console.println(peek(w)), .None => console.println(0) }}\n\
         }}\n"
    );
    package_runs_as_compiled(&main, "7\n4\n6\ntrue\n4\n3\n");
}

#[test]
fn cs_views_in_callbacks_and_unions_in_structs_from_the_mir() {
    let main = format!(
        "{EXTERNS}\
         fun main(console: Console) {{\n\
             let total = on_floats(fun(v: MutView<f32>) {{ for i in 0..v.len {{ v[i] = v[i] * 2.0; }} }}, 4);\n\
             console.println(total);\n\
             let mut t = Tagged {{ kind: 0, of: Num {{ i: 0 }} }};\n\
             tag(out t);\n\
             console.println(\"{{t.kind}} {{t.of.f}} {{t.of.debug()}}\");\n\
         }}\n"
    );
    package_runs_as_compiled(&main, "34.0\n2 1.5 <union>\n");
}

const EXTERNS: &str = "extern type W;
extern struct Slot { n: i64, w: Option<W> }
extern struct Pt { x: f64, y: f64 }
extern fun make(which: i32): W;
extern fun peek(w: W): i64;
extern fun mid(p: Pt, q: Pt): Pt;
extern fun fill(out s: Slot, some: i32);
extern fun get(out n: i64, out ok: bool, out w: Option<W>);
extern fun bump(mut n: i64, ptr by: f64);
extern fun sum(xs: i64[], n: i64): i64;
extern fun twice_all(mut xs: i64[], n: i64);
extern fun apply(n: i64, f: direct fun(i64, data): i64, user: data): i64;
extern fun apply_plain(n: i64, f: direct fun(i64): i64): i64;
extern fun apply_rt(n: i64, f: realtime fun(i64, data): i64, user: data): i64;
extern fun on_event(f: spawned fun(i64, data), user: data, free: release);
extern fun fire(n: i64);
extern fun forget();
extern union Num { i: i64, f: f64 }
extern struct Tagged { kind: u8, of: Num }
extern fun tag(out t: Tagged);
extern fun on_floats(f: realtime fun(MutView<f32>, data), u: data, n: i64): f64;
";

const SIDE: &str = "#include <stddef.h>
#include <stdbool.h>
#include <stdint.h>
typedef struct W W;
typedef struct { int64_t n; W *w; } Slot;
typedef struct { double x, y; } Pt;
static int a = 3, b = 4;
W *make(int which) { return (W *)(which ? &b : &a); }
int64_t peek(W *w) { return *(int *)w; }
Pt mid(Pt p, Pt q) { Pt r = {(p.x + q.x) / 2, (p.y + q.y) / 2}; return r; }
void fill(Slot *s, int some) { s->n = 5; s->w = some ? make(1) : NULL; }
void get(int64_t *n, bool *ok, W **w) { *n = 7; *ok = true; *w = make(0); }
void bump(int64_t *n, const double *by) { *n += (int64_t)*by; }
int64_t sum(const int64_t *xs, int64_t n) { int64_t k = 0; for (int64_t i = 0; i < n; i++) k += xs[i]; return k; }
void twice_all(int64_t *xs, int64_t n) { for (int64_t i = 0; i < n; i++) xs[i] *= 2; }
typedef int64_t (*fn)(int64_t, void *);
int64_t apply(int64_t n, fn f, void *user) { return f(n, user); }
int64_t apply_rt(int64_t n, fn f, void *user) { return f(n, user); }
int64_t apply_plain(int64_t n, int64_t (*f)(int64_t)) { return f(n); }
typedef void (*cb)(int64_t, void *);
static cb kept; static void *kept_user; static void (*kept_free)(void *);
void on_event(cb f, void *user, void (*free_fn)(void *)) { kept = f; kept_user = user; kept_free = free_fn; }
void fire(int64_t n) { if (kept) kept(n, kept_user); }
void forget(void) { if (kept_free) kept_free(kept_user); kept = 0; kept_free = 0; }
typedef union { int64_t i; double f; } Num;
typedef struct { unsigned char kind; Num of; } Tagged;
void tag(Tagged *t) { t->kind = 2; t->of.f = 1.5; }
typedef void (*vcb)(float *, size_t, void *);
double on_floats(vcb g, void *u, int64_t n) {
    float buf[8]; double t = 0;
    for (int i = 0; i < 8; i++) buf[i] = (float)i;
    g(buf, (size_t)n, u);
    for (int i = 0; i < 8; i++) t += buf[i];
    return t;
}
";
