//! Lugha values C holds between calls, `Held<T>`: an exported function
//! gives C a handle, later ones take it back, and C releases it with
//! `lugha_held_release`. A C program built with `cc` against the library
//! and its header drives each case, as the spec's section 8 says.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temp dir removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha_held_{}_{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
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

/// `lughac build --shared lib.la` in `dir`.
fn lughac(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(["build", "--shared", "lib.la", "-o", "libheld.so"])
        .current_dir(dir)
        .env_remove("LUGHA_CC")
        .output()
        .expect("lughac runs")
}

/// Builds `lib` and `host` (C, including `lib.h`) against it, and runs it.
fn run(lib: &str, host: &str) -> Output {
    let t = Temp::new();
    std::fs::write(t.0.join("lib.la"), lib).unwrap();
    std::fs::write(t.0.join("host.c"), host).unwrap();
    let built = lughac(&t.0);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let cc = Command::new("cc")
        .args([
            "-Wall", "-Wextra", "-Werror", "host.c", "-L.", "-lheld", "-pthread",
        ])
        .arg("-Wl,-rpath,$ORIGIN")
        .args(["-o", "host"])
        .current_dir(&t.0)
        .output()
        .expect("cc runs");
    assert!(cc.status.success(), "{}", text(&cc.stderr));
    Command::new(t.0.join("host"))
        .current_dir(&t.0)
        .output()
        .expect("the host runs")
}

const LIB: &str = r#"
struct Tally { name: string, start: i64 }
struct Other { n: i64 }

extern fun open(name: string, start: i64): Held<Tally> = Held.new(Tally { name: name, start: start });

extern fun describe(t: Held<Tally>, more: i64): string {
    let tally = t.value();
    "{tally.name}: {tally.start + more}"
}

extern fun other(): Held<Other> = Held.new(Other { n: 1 });

extern fun maybe(t: Option<Held<Tally>>): string = match t {
    .Some(h) => h.value().name,
    .None => "none",
};

extern fun first(want: bool, t: Held<Tally>): Option<Held<Tally>> = if want { Some(t) } else { None };
"#;

const HOST: &str = r#"#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "lib.h"

static LughaHeld shared;

static void *reader(void *arg) {
    (void)arg;
    for (int i = 0; i < 1000; i++) {
        char *s = describe(shared, 1);
        if (strcmp(s, "taps: 41") != 0) {
            printf("wrong: %s\n", s);
            exit(1);
        }
        free(s);
    }
    return NULL;
}

int main(void) {
    LughaHeld t = open("taps", 40);
    char *s = describe(t, 2);
    printf("%s\n", s);
    free(s);
    s = describe(t, 3);
    printf("%s\n", s);
    free(s);

    shared = t;
    pthread_t a, b;
    pthread_create(&a, NULL, reader, NULL);
    pthread_create(&b, NULL, reader, NULL);
    pthread_join(a, NULL);
    pthread_join(b, NULL);
    printf("two threads\n");

    s = maybe(0);
    printf("%s\n", s);
    free(s);
    s = maybe(t);
    printf("%s\n", s);
    free(s);
    printf("%d %d\n", first(1, t) == t, first(0, t) == 0);

    lugha_held_release(t);
    LughaHeld again = open("again", 0);
    printf("slot reused: %d, handle new: %d\n",
           (again & 0xffffffffu) == (t & 0xffffffffu), again != t);
    lugha_held_release(again);

    for (int i = 0; i < 10000; i++) {
        lugha_held_release(open("loop", i));
    }
    LughaHeld last = open("last", 0);
    printf("after 10000: slot %d\n", (int)((last & 0xffffffffu) == (t & 0xffffffffu)));
    lugha_held_release(last);
    return 0;
}
"#;

#[test]
fn c_holds_a_lugha_value_between_calls() {
    let out = run(LIB, HOST);
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert_eq!(
        text(&out.stdout),
        "taps: 42\ntaps: 43\ntwo threads\nnone\ntaps\n1 1\n\
         slot reused: 1, handle new: 1\nafter 10000: slot 1\n"
    );
}

/// A host that misuses a handle: `use` is the C statement that does.
fn misuse(statement: &str) -> Output {
    let host = format!(
        "#include <stdio.h>\n#include <stdlib.h>\n#include \"lib.h\"\n\n\
         int main(void) {{\n    LughaHeld t = open(\"taps\", 40);\n    (void)t;\n    \
         {statement}\n    printf(\"not reached\\n\");\n    return 0;\n}}\n"
    );
    run(LIB, &host)
}

const GONE: &str = "panic: this held value was released, or isn't one";

#[test]
fn a_released_handle_panics() {
    let out = misuse("lugha_held_release(t);\n    free(describe(t, 1));");
    assert_eq!(out.status.code(), Some(101), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains(GONE), "{}", text(&out.stderr));
    assert!(!text(&out.stdout).contains("not reached"));
}

#[test]
fn releasing_twice_panics() {
    let out = misuse("lugha_held_release(t);\n    lugha_held_release(t);");
    assert_eq!(out.status.code(), Some(101), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains(GONE), "{}", text(&out.stderr));
}

#[test]
fn a_made_up_handle_or_another_type_panics() {
    for statement in [
        "free(describe(t + 12345, 1));",
        "free(describe(other(), 1));",
    ] {
        let out = misuse(statement);
        assert_eq!(
            out.status.code(),
            Some(101),
            "{statement}: {}",
            text(&out.stderr)
        );
        assert!(text(&out.stderr).contains(GONE), "{}", text(&out.stderr));
    }
}

#[test]
fn the_header_names_held_values() {
    let t = Temp::new();
    std::fs::write(t.0.join("lib.la"), LIB).unwrap();
    let built = lughac(&t.0);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let header = std::fs::read_to_string(t.0.join("lib.h")).unwrap();
    for line in [
        "typedef uint64_t LughaHeld;",
        "LughaHeld open(const char *name, int64_t start);",
        "char *describe(LughaHeld t, int64_t more);",
        "char *maybe(LughaHeld t);",
        "void lugha_held_release(LughaHeld held);",
    ] {
        assert!(header.contains(line), "{line}\n{header}");
    }
}
