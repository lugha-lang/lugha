//! Bytes across an export: `u8[]` and `Option<u8[]>` in, as C's pointer
//! and count, and out, as `LughaBytes`, a `malloc`ed copy C frees. A C
//! program built with `cc` against the library and its header drives each
//! case, as the spec's section 8 says.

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
        let dir = std::env::temp_dir().join(format!("lugha_bytes_{}_{n}", std::process::id()));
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
        .args(["build", "--shared", "lib.la", "-o", "libbytes.so"])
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
            "-Wall", "-Wextra", "-Werror", "host.c", "-L.", "-lbytes", "-pthread",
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
extern fun sum(data: u8[]): i64 {
    let mut total = 0;
    for b of data {
        total += b as i64;
    }
    total
}

extern fun reversed(data: u8[]): u8[] {
    let mut out: u8[] = [];
    for i in 0..data.len {
        out.push(data[data.len - 1 - i]);
    }
    out
}

extern fun picture(n: i64): Option<u8[]> = if n == 0 { Some([137, 80, 78, 71]) } else if n == 1 { Some([]) } else { None };

extern fun said(data: Option<u8[]>): string = match data {
    .Some(b) => "some {b.len}",
    .None => "none",
};

extern fun big(n: i64): u8[] = [7; n];
"#;

const HOST: &str = r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "lib.h"

int main(void) {
    uint8_t in[] = {1, 2, 255};
    printf("sum %lld\n", (long long)sum(in, 3));
    printf("sum of none %lld\n", (long long)sum(NULL, 0));

    LughaBytes r = reversed(in, 3);
    printf("reversed %zu: %d %d %d\n", r.len, r.data[0], r.data[1], r.data[2]);
    free(r.data);
    printf("ours kept: %d %d %d\n", in[0], in[1], in[2]);

    LughaBytes p = picture(0);
    printf("picture %zu %02x%c%c%c\n", p.len, p.data[0], p.data[1], p.data[2], p.data[3]);
    free(p.data);
    LughaBytes e = picture(1);
    printf("empty: %d %zu\n", e.data != NULL, e.len);
    free(e.data);
    LughaBytes n = picture(2);
    printf("none: %d %zu\n", n.data == NULL, n.len);

    char *s = said(NULL, 0);
    printf("%s\n", s);
    free(s);
    s = said(in, 2);
    printf("%s\n", s);
    free(s);
    s = said(in, 0);
    printf("%s\n", s);
    free(s);

    size_t want = 4u << 20;
    LughaBytes b = big((int64_t)want);
    uint8_t *copy = malloc(want);
    memset(copy, 7, want);
    printf("big %d %d\n", b.len == want, memcmp(b.data, copy, want) == 0);
    printf("big sum %lld\n", (long long)sum(b.data, b.len));
    free(copy);
    free(b.data);
    return 0;
}
"#;

#[test]
fn bytes_cross_both_ways_copied() {
    let out = run(LIB, HOST);
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert_eq!(
        text(&out.stdout),
        "sum 258\nsum of none 0\nreversed 3: 255 2 1\nours kept: 1 2 255\n\
         picture 4 89PNG\nempty: 1 0\nnone: 1 0\nnone\nsome 2\nsome 0\n\
         big 1 1\nbig sum 29360128\n"
    );
}

#[test]
fn null_with_a_length_panics() {
    let host = r#"#include <stdio.h>
#include "lib.h"

int main(void) {
    printf("%lld\n", (long long)sum(NULL, 3));
    return 0;
}
"#;
    let out = run(LIB, host);
    assert_eq!(out.status.code(), Some(101), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("panic: bytes from C: NULL with a length"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn the_header_declares_lugha_bytes() {
    let t = Temp::new();
    std::fs::write(t.0.join("lib.la"), LIB).unwrap();
    let built = lughac(&t.0);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let header = std::fs::read_to_string(t.0.join("lib.h")).unwrap();
    assert!(
        header.contains("typedef struct LughaBytes { uint8_t *data; size_t len; } LughaBytes;"),
        "{header}"
    );
    assert!(
        header.contains("int64_t sum(const uint8_t *data, size_t data_len);"),
        "{header}"
    );
    assert!(
        header.contains("LughaBytes picture(int64_t n);"),
        "{header}"
    );
}
