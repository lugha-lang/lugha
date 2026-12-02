//! Scopes C opens and closes: C opens one with `lugha_scope_open`, passes
//! it to exported functions, which start tasks and actors in it that
//! outlive their calls, and closes it with `lugha_scope_close`, which
//! cancels what still runs, waits for it, and answers the first failure.
//! A C program built with `cc` against the library and its header drives
//! each case.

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
        let dir = std::env::temp_dir().join(format!("lugha_cscope_{}_{n}", std::process::id()));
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
        .args(["build", "--shared", "lib.la", "-o", "libscopes.so"])
        .current_dir(dir)
        .env_remove("LUGHA_CC")
        .output()
        .expect("lughac runs")
}

/// Builds `LIB` and `host` (C, including `lib.h`) against it, and runs it.
fn run(host: &str) -> Output {
    let t = Temp::new();
    std::fs::write(t.0.join("lib.la"), LIB).unwrap();
    std::fs::write(t.0.join("host.c"), host).unwrap();
    let built = lughac(&t.0);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let cc = Command::new("cc")
        .args([
            "-Wall", "-Wextra", "-Werror", "host.c", "-L.", "-lscopes", "-pthread",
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
enum Ask { Add(i64), Total(Sender<i64>) }

// Runs until its scope is closed; says so on `ended` as it ends.
fun tally(asks: Receiver<Ask>, ended: Sender<i64>) {
    defer { ended.send(1); }
    let mut total = 0;
    for ask of asks {
        match ask {
            .Add(n) => { total += n; },
            .Total(reply) => reply.send(total),
        }
    }
}

struct Tally { asks: Sender<Ask>, ended: Receiver<i64> }

extern fun tally_open(s: Scope): Held<Tally> {
    let (tx, rx) = Chan<Ask>.new(0);
    let (done, ended) = Chan<i64>.new(1);
    s.spawn(tally(rx, done));
    Held.new(Tally { asks: tx, ended: ended })
}

extern fun tally_add(t: Held<Tally>, n: i64) { t.value().asks.send(Ask.Add(n)); }

extern fun tally_total(t: Held<Tally>): i64 {
    let (tx, rx) = Chan<i64>.new(0);
    t.value().asks.send(Ask.Total(tx));
    rx.recv().expect("the tally answers while its scope is open")
}

extern fun tally_ended(t: Held<Tally>): bool = if let .Ready(_) = t.value().ended.try_recv() { true } else { false };

// Its state, built inside it, holds a `Ref`: it never leaves its task.
actor Counter {
    n: Ref<i64>,
    fun new(): Self = Self { n: Ref.new(0) };
    fun add(self, k: i64) { self.n.set(self.n.get() + k); }
    fun get(self): i64 = self.n.get();
}

extern fun counter_open(s: Scope): Held<Counter> = Held.new(s.spawn(Counter.new()));
extern fun counter_add(c: Held<Counter>, k: i64) { c.value().add(k); }
extern fun counter_get(c: Held<Counter>): i64 = c.value().get();

fun boom(why: string) { panic(why); }
extern fun crash(s: Scope, why: string) { s.spawn(boom(why)); }

// A prelude error: a library's own `impl` doesn't link with GNU ld yet.
fun refuse(what: string): Result<(), Stopped> = Err(Stopped.Panicked(what));
extern fun fail(s: Scope, what: string) { s.spawn(refuse(what)); }

fun mark(seen: Sender<i64>) { seen.send(1); }
extern fun late(s: Scope): Held<Receiver<i64>> {
    let (tx, rx) = Chan<i64>.new(1);
    s.spawn(mark(tx));
    Held.new(rx)
}
extern fun marked(r: Held<Receiver<i64>>): bool = if let .Ready(_) = r.value().try_recv() { true } else { false };
"#;

const PRELUDE: &str = r#"#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "lib.h"

/* Waits up to five seconds for `t`'s task to end. */
__attribute__((unused)) static int ends(LughaHeld t) {
    for (int i = 0; i < 500; i++) {
        if (tally_ended(t)) {
            return 1;
        }
        usleep(10000);
    }
    return 0;
}

/* Prints what closing `s` answered. */
__attribute__((unused)) static void closed(LughaScope s) {
    char *why = lugha_scope_close(s);
    printf("closed: %s\n", why == NULL ? "ok" : why);
    free(why);
}
"#;

fn host(body: &str) -> String {
    format!("{PRELUDE}\n{body}")
}

#[test]
fn a_task_outlives_the_call_that_started_it() {
    let out = run(&host(
        r#"
static LughaHeld shared;

static void *adder(void *arg) {
    tally_add(shared, (int64_t)(intptr_t)arg);
    return NULL;
}

int main(void) {
    LughaScope s = lugha_scope_open();
    shared = tally_open(s);
    pthread_t a, b;
    pthread_create(&a, NULL, adder, (void *)5);
    pthread_create(&b, NULL, adder, (void *)3);
    pthread_join(a, NULL);
    pthread_join(b, NULL);
    printf("total: %lld\n", (long long)tally_total(shared));
    printf("running: %d\n", !tally_ended(shared));
    closed(s);
    printf("ended: %d\n", tally_ended(shared));
    lugha_held_release(shared);
    return 0;
}
"#,
    ));
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert_eq!(
        text(&out.stdout),
        "total: 8\nrunning: 1\nclosed: ok\nended: 1\n"
    );
}

#[test]
fn an_actor_lives_across_calls_until_its_scope_closes() {
    let out = run(&host(
        r#"
int main(void) {
    LughaScope s = lugha_scope_open();
    LughaHeld c = counter_open(s);
    counter_add(c, 2);
    counter_add(c, 40);
    printf("%lld\n", (long long)counter_get(c));
    lugha_held_release(c);
    closed(s);
    return 0;
}
"#,
    ));
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert_eq!(text(&out.stdout), "42\nclosed: ok\n");
}

#[test]
fn closing_answers_the_first_failure() {
    let out = run(&host(
        r#"
int main(void) {
    LughaScope s = lugha_scope_open();
    crash(s, "kaboom");
    closed(s);
    LughaScope e = lugha_scope_open();
    fail(e, "no");
    closed(e);
    return 0;
}
"#,
    ));
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert_eq!(
        text(&out.stdout),
        "closed: task `boom` panicked: kaboom at lib.la:47:25\nclosed: task `refuse` failed: panicked: no\n"
    );
}

#[test]
fn a_failure_cancels_the_rest_and_what_starts_after() {
    let out = run(&host(
        r#"
int main(void) {
    LughaScope s = lugha_scope_open();
    LughaScope other = lugha_scope_open();
    LughaHeld t = tally_open(s);
    LughaHeld u = tally_open(other);
    crash(s, "kaboom");
    printf("cancelled: %d\n", ends(t));
    LughaHeld seen = late(s);
    printf("other runs: %d\n", !tally_ended(u));
    closed(s);
    printf("late ran: %d\n", marked(seen));
    closed(other);
    lugha_held_release(t);
    lugha_held_release(u);
    lugha_held_release(seen);
    return 0;
}
"#,
    ));
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert_eq!(
        text(&out.stdout),
        "cancelled: 1\nother runs: 1\nclosed: task `boom` panicked: kaboom at lib.la:47:25\nlate ran: 0\nclosed: ok\n"
    );
}

const GONE: &str = "panic: this scope was closed, or isn't one";

/// A host that misuses a scope: `statement` is the C that does.
fn misuse(statement: &str) -> Output {
    run(&host(&format!(
        "int main(void) {{\n    LughaScope s = lugha_scope_open();\n    (void)s;\n    \
         {statement}\n    printf(\"not reached\\n\");\n    return 0;\n}}\n"
    )))
}

#[test]
fn a_closed_or_made_up_scope_panics() {
    for statement in [
        "free(lugha_scope_close(s));\n    tally_open(s);",
        "tally_open(s + 12345);",
        "tally_open(0);",
        "free(lugha_scope_close(s));\n    free(lugha_scope_close(s));",
    ] {
        let out = misuse(statement);
        assert_eq!(
            out.status.code(),
            Some(101),
            "{statement}: {}",
            text(&out.stderr)
        );
        assert!(
            text(&out.stderr).contains(GONE),
            "{statement}: {}",
            text(&out.stderr)
        );
        assert!(!text(&out.stdout).contains("not reached"));
    }
}

#[test]
fn the_header_names_scopes() {
    let t = Temp::new();
    std::fs::write(t.0.join("lib.la"), LIB).unwrap();
    let built = lughac(&t.0);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let header = std::fs::read_to_string(t.0.join("lib.h")).unwrap();
    for line in [
        "typedef uint64_t LughaScope;",
        "LughaHeld tally_open(LughaScope s);",
        "void crash(LughaScope s, const char *why);",
        "LughaScope lugha_scope_open(void);",
        "char *lugha_scope_close(LughaScope scope);",
    ] {
        assert!(header.contains(line), "{line}\n{header}");
    }
}
