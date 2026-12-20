//! C calls compiled from the experimental MIR (`--via=mir`) at `-O0`
//! and `-O2`: C's strings, integers, handles and structs, pointer
//! parameters, arrays, callbacks and `blocking` calls cross as in the
//! default build, with the same objects left live (none) and the same
//! exit when C ends the program. A package's own C file takes part
//! through a build with `-o`.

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
    runs_as_compiled(OBJECTIVE, "6\n42\nSuccess\ntrue\ntrue true\n");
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
        assert_eq!((mir.0.as_str(), mir.2), ("", Some(139)), "{}", mir.1);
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
    runs_as_compiled(LIBC_REST, "142857142857 1\n0.75 6\n0\n");
}

const LIBC_REST: &str = "extern struct LDiv { quot: c_long, rem: c_long }
extern fun ldiv(a: c_long, b: c_long): LDiv;
extern fun frexp(x: f64, out exp: i32): f64;
extern blocking fun usleep(us: u32): i32;

fun main(console: Console) {
    let d = ldiv(1000000000000, 7);
    console.println(\"{d.quot} {d.rem}\");
    let mut e: i32 = 0;
    let m = frexp(48.0, out e);
    console.println(\"{m} {e}\");
    console.println(usleep(1000));
}
";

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
";

const SIDE: &str = "#include <stddef.h>
#include <stdbool.h>
typedef struct W W;
typedef struct { long n; W *w; } Slot;
typedef struct { double x, y; } Pt;
static int a = 3, b = 4;
W *make(int which) { return (W *)(which ? &b : &a); }
long peek(W *w) { return *(int *)w; }
Pt mid(Pt p, Pt q) { Pt r = {(p.x + q.x) / 2, (p.y + q.y) / 2}; return r; }
void fill(Slot *s, int some) { s->n = 5; s->w = some ? make(1) : NULL; }
void get(long *n, bool *ok, W **w) { *n = 7; *ok = true; *w = make(0); }
void bump(long *n, const double *by) { *n += (long)*by; }
long sum(const long *xs, long n) { long k = 0; for (long i = 0; i < n; i++) k += xs[i]; return k; }
void twice_all(long *xs, long n) { for (long i = 0; i < n; i++) xs[i] *= 2; }
typedef long (*fn)(long, void *);
long apply(long n, fn f, void *user) { return f(n, user); }
long apply_rt(long n, fn f, void *user) { return f(n, user); }
long apply_plain(long n, long (*f)(long)) { return f(n); }
typedef void (*cb)(long, void *);
static cb kept; static void *kept_user; static void (*kept_free)(void *);
void on_event(cb f, void *user, void (*free_fn)(void *)) { kept = f; kept_user = user; kept_free = free_fn; }
void fire(long n) { if (kept) kept(n, kept_user); }
void forget(void) { if (kept_free) kept_free(kept_user); kept = 0; kept_free = 0; }
";
