//! Functions C calls by name compiled from the experimental MIR
//! (`--via=mir`) at `-O0` and `-O2`: a shared library and its header,
//! called by a C host built with `cc`, prints and exits as the default
//! build's does; values held for C, scopes C opens, capabilities an export
//! is given, an executable whose C calls its export, a WebAssembly module
//! and a library Java loads all build from the MIR.

#![cfg(unix)]

#[path = "common/cli.rs"]
mod cli;
#[path = "common/cross.rs"]
mod cross;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// `lughac` with `args` in `dir`, the C compiler its own.
fn lughac(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(args)
        .current_dir(dir)
        .env_remove("LUGHA_CC")
        .output()
        .expect("lughac starts")
}

/// `lib` built as `libwords.so` (from the MIR when `mir`) at `level`,
/// and `host` (C, including `lib.h`) against it, run: what it printed,
/// its stderr and code.
fn hosted(lib: &str, host: &str, mir: bool, level: &str) -> (String, String, Option<i32>) {
    let dir = TempDir::with(&[("lib.la", lib.as_bytes()), ("host.c", host.as_bytes())]);
    let mut args = vec!["build", "--shared", level, "lib.la", "-o", "libwords.so"];
    if mir {
        args.insert(1, "--via=mir");
    }
    let built = lughac(&dir.0, &args);
    assert_eq!(built.status.code(), Some(0), "{}", text(&built.stderr));
    let cc = Command::new("cc")
        .args(["-Wall", "-Werror", "host.c", "-L.", "-lwords", "-pthread"])
        .args(["-Wl,-rpath,$ORIGIN", "-o", "host"])
        .current_dir(&dir.0)
        .output()
        .expect("cc runs");
    assert!(cc.status.success(), "{}", text(&cc.stderr));
    let out = Command::new(dir.0.join("host"))
        .current_dir(&dir.0)
        .output()
        .expect("the host runs");
    (text(&out.stdout), text(&out.stderr), out.status.code())
}

/// `lib` and `host` from the MIR and by default, at `-O0` and `-O2`:
/// both print `out` and exit with `code`, and their panics, if any, say
/// the same.
fn hosts_as_compiled(lib: &str, host: &str, (out, code): (&str, i32)) {
    let panic = |stderr: &str| {
        (stderr.lines())
            .find(|l| l.contains("panic"))
            .map(str::to_string)
    };
    for level in ["-O0", "-O2"] {
        let mir = hosted(lib, host, true, level);
        let default = hosted(lib, host, false, level);
        assert_eq!(
            (mir.0.as_str(), mir.2),
            (out, Some(code)),
            "{level}: {}",
            mir.1
        );
        assert_eq!((&mir.0, mir.2), (&default.0, default.2), "{level}");
        assert_eq!(panic(&mir.1), panic(&default.1), "{level}");
    }
}

const LIB: &str = r#"
struct Tally { name: string, n: i64 }
const BASE: i64 = 100;
extern fun twice(x: c_long): c_long { x * 2 }
extern fun greet(name: Option<string>): string = "hello, {name.unwrap_or("you")}";
extern fun open(name: string, start: i64): Held<Tally> = Held.new(Tally { name: name, n: start });
extern fun add(t: Held<Tally>, by: i64): i64 { BASE + t.value().n + by }
extern fun named(t: Held<Tally>): string = t.value().name;
"#;

const HOST: &str = r#"#include <stdio.h>
#include <stdlib.h>
#include "lib.h"
int main(void) {
    printf("%ld\n", twice(21));
    char *a = greet("Ada");
    char *b = greet(NULL);
    printf("%s|%s\n", a, b);
    free(a);
    free(b);
    LughaHeld t = open("taps", 40);
    printf("%lld\n", (long long)add(t, 2));
    char *n = named(t);
    printf("%s\n", n);
    free(n);
    lugha_held_release(t);
    fflush(stdout);
    add(t, 1);
    return 0;
}
"#;

#[test]
fn a_library_of_integers_strings_and_held_values_from_the_mir() {
    hosts_as_compiled(LIB, HOST, ("42\nhello, Ada|hello, you\n142\ntaps\n", 101));
}

const WAITS: &str = r#"
import std.task;

fun square(n: i64): i64 {
    task.sleep(2);
    n * n
}

extern fun squares(a: i64, b: i64): i64 {
    let total = scope s {
        let x = s.spawn(square(a));
        let y = s.spawn(square(b));
        x.join().unwrap() + y.join().unwrap()
    };
    total.unwrap()
}

extern fun save(fs: Fs, folder: string, text: string): bool {
    match fs.dir(folder) {
        .Ok(d) => d.write_file("note.txt", text).is_ok(),
        .Err(_) => false,
    }
}
"#;

const WAITS_HOST: &str = r#"#include <pthread.h>
#include <stdio.h>
#include "lib.h"
static void *calls(void *arg) {
    long long n = (long long)(long)arg;
    for (int i = 0; i < 20; i++) {
        if (squares(n, 2) != n * n + 4) return (void *)1;
    }
    return NULL;
}
int main(void) {
    pthread_t t[4];
    for (long i = 0; i < 4; i++) pthread_create(&t[i], NULL, calls, (void *)i);
    int bad = 0;
    for (int i = 0; i < 4; i++) {
        void *r;
        pthread_join(t[i], &r);
        bad += r != NULL;
    }
    printf("%d %lld\n", bad, (long long)squares(3, 4));
    printf("%d %d\n", save(".", "hello"), save("./missing", "hello"));
    FILE *f = fopen("note.txt", "r");
    char line[16] = {0};
    if (f == NULL || fgets(line, sizeof line, f) == NULL) return 3;
    printf("%s\n", line);
    return 0;
}
"#;

#[test]
fn an_export_waits_spawns_and_is_given_its_capabilities_from_the_mir() {
    hosts_as_compiled(WAITS, WAITS_HOST, ("0 25\n1 0\nhello\n", 0));
}

const SCOPES: &str = r#"
fun boom(why: string) { panic(why); }
extern fun crash(s: Scope, why: string) { s.spawn(boom(why)); }
fun refuse(what: string): Result<(), Stopped> = Err(Stopped.Panicked(what));
extern fun fail(s: Scope, what: string) { s.spawn(refuse(what)); }
fun mark(seen: Sender<i64>) { seen.send(1); }
extern fun late(s: Scope): Held<Receiver<i64>> {
    let (tx, rx) = Chan<i64>.new(1);
    s.spawn(mark(tx));
    Held.new(rx)
}
extern fun got(r: Held<Receiver<i64>>): i64 = r.value().recv().unwrap_or(0);
"#;

const SCOPES_HOST: &str = r#"#include <stdio.h>
#include <stdlib.h>
#include "lib.h"
static void closed(LughaScope s) {
    char *why = lugha_scope_close(s);
    printf("closed: %s\n", why ? why : "ok");
    free(why);
}
int main(void) {
    LughaScope s = lugha_scope_open();
    LughaHeld r = late(s);
    printf("%lld\n", (long long)got(r));
    lugha_held_release(r);
    closed(s);
    LughaScope e = lugha_scope_open();
    fail(e, "no");
    closed(e);
    LughaScope c = lugha_scope_open();
    crash(c, "kaboom");
    closed(c);
    return 0;
}
"#;

#[test]
fn a_scope_c_opens_keeps_its_tasks_failures_from_the_mir() {
    hosts_as_compiled(
        SCOPES,
        SCOPES_HOST,
        (
            "1\nclosed: ok\nclosed: task `refuse` failed: panicked: no\nclosed: task `boom` panicked: kaboom at lib.la:2:25\n",
            0,
        ),
    );
}

#[test]
fn an_executables_c_calls_its_export_from_the_mir() {
    let main = "extern fun twice(x: i64): i64 { x * 2 }\n\
                extern fun call_twice(x: i64): i64;\n\
                fun main(console: Console) { console.println(call_twice(21)); }\n";
    let side = "long twice(long);\nlong call_twice(long x) { return twice(x) + 1; }\n";
    let dir = TempDir::with(&[
        ("main.la", main.as_bytes()),
        ("side.c", side.as_bytes()),
        ("lugha.toml", b"[link]\nc = [\"side.c\"]\n"),
    ]);
    let home = dir.0.to_str().expect("a UTF-8 temp path");
    for level in ["-O0", "-O2"] {
        let built = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .args(["build", "--via=mir", level, "main.la", "-o", "prog"])
            .current_dir(&dir.0)
            .env("HOME", home)
            .output()
            .expect("lughac starts");
        assert_eq!(built.status.code(), Some(0), "{}", text(&built.stderr));
        let out = Command::new(dir.0.join("prog"))
            .output()
            .expect("the program runs");
        assert_eq!(
            (text(&out.stdout).as_str(), out.status.code()),
            ("43\n", Some(0))
        );
    }
}

#[test]
fn a_webassembly_module_builds_from_the_mir() {
    if !cross::ready("a_webassembly_module_builds_from_the_mir", &["zig"]) {
        return;
    }
    let lib = "extern fun sum_to(n: i64): i64 {\n    let mut t = 0;\n    for i in 1..n + 1 { t += i; }\n    t\n}\n";
    let dir = TempDir::with(&[("lib.la", lib.as_bytes())]);
    let target = "--target=wasm32-unknown-unknown";
    let built = lughac(
        &dir.0,
        &["build", "--via=mir", "--shared", target, "lib.la"],
    );
    assert_eq!(built.status.code(), Some(0), "{}", text(&built.stderr));
    let module = dir.0.join("lib.wasm");
    assert!(module.exists(), "the module is written");
    if !cross::ready(
        "a_webassembly_module_builds_from_the_mir (running)",
        &["wasmtime"],
    ) {
        return;
    }
    let out = Command::new("wasmtime")
        .args(["run", "--invoke", "sum_to"])
        .arg(&module)
        .arg("10")
        .output()
        .expect("wasmtime runs");
    assert_eq!(text(&out.stdout).trim(), "55", "{}", text(&out.stderr));
}

#[test]
fn a_library_java_loads_builds_from_the_mir_with_the_same_glue() {
    let lib = "extern fun add(a: i64, b: i64): i64 = a + b;\nextern fun greet(name: string): string = \"hi {name}\";\n";
    let glue = |mir: bool| {
        let dir = TempDir::with(&[("lib.la", lib.as_bytes())]);
        let mut args = vec!["build", "--shared", "--jni", "com.example.Words", "lib.la"];
        if mir {
            args.insert(1, "--via=mir");
        }
        let built = lughac(&dir.0, &args);
        assert_eq!(built.status.code(), Some(0), "{}", text(&built.stderr));
        let name = if cfg!(target_os = "macos") {
            "liblib.dylib"
        } else {
            "liblib.so"
        };
        assert!(dir.0.join(name).exists(), "the library is written");
        std::fs::read_to_string(dir.0.join("com/example/Words.kt")).expect("the class is written")
    };
    assert_eq!(glue(true), glue(false));
}
