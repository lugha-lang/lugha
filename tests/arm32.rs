//! Linux on 32-bit ARM (ARMv7-A, hard float): programs from
//! `tests/programs/` built for `armv7-unknown-linux-musleabihf` and
//! `armv7-unknown-linux-gnueabihf` and run under `qemu-arm` match their
//! expectation files, green threads, actors, panics and counting included,
//! with 4-byte pointers; `extern struct`s cross to C by value as AAPCS's VFP
//! variant passes them, against C compiled by zig for ARM; and times past
//! 2038 work, with glibc too; C holds Lugha values (`Held<T>`) through
//! exports. Without `zig` and `qemu-arm` each test prints
//! a note and passes, as on a machine that can't build for ARM, unless
//! `LUGHA_CROSS_TESTS=required`; the glibc builds also need a 32-bit ARM
//! glibc for qemu to load (`/usr/arm-linux-gnueabihf`, Ubuntu's
//! `libc6-armhf-cross`). Under qemu the kernel's lockdown doesn't apply.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "common/c_shapes.rs"]
mod c_shapes;
#[path = "common/cross.rs"]
mod cross;
use c_shapes::{DECLS, PROGRAMS, SIDE};

const MUSL: &str = "armv7-unknown-linux-musleabihf";
const GNU: &str = "armv7-unknown-linux-gnueabihf";
/// Where Debian and Ubuntu's cross package puts the 32-bit ARM glibc.
const GNU_ROOT: &str = "/usr/arm-linux-gnueabihf";

/// A cross-section of the language: each a `tests/programs/` case stem.
const CASES: [&str; 24] = [
    "basics/expressions/arith",
    "basics/expressions/div_zero",
    "types/methods/methods",
    "collections/growable_arrays/stack_overflow",
    "patterns/equality/patterns",
    "text/input_and_interpolation/interp",
    "numbers/integer_methods/hashing",
    "text/format_specifiers/format",
    "collections/maps_and_sets/maps",
    "collections/maps_and_sets/missing_key",
    "numbers/float_bits/float_bits",
    "collections/joining/concat",
    "concurrency/green_threads/fan_out",
    "concurrency/green_threads/gc",
    "concurrency/green_threads/deadlock",
    "concurrency/actors/bank",
    "concurrency/actors/many_actors",
    "runtime/collector/spawned_alloc",
    "runtime/small_frames/arm_results",
    "runtime/small_frames/big_frame_overflow",
    "runtime/small_frames/green_big_frame_overflow",
    "runtime/slot_sharing/sequential_values",
    "interfaces/interfaces/generic_impl",
    "functions/closures/capture",
];

/// An empty temporary folder, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-arm32-{}-{n}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir is writable");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The targets this machine can build and run: musl's with zig and
/// qemu-arm, glibc's also with its C library for qemu.
fn targets(test: &str) -> Vec<&'static str> {
    if !cross::ready(test, &["zig", "qemu-arm"]) {
        return Vec::new();
    }
    if cross::ready(test, &[GNU_ROOT]) {
        vec![MUSL, GNU]
    } else {
        vec![MUSL]
    }
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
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

/// Runs `exe`, built for `target`, under qemu-arm with `envs` set.
fn qemu(target: &str, exe: &Path, envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new("qemu-arm");
    if target == GNU {
        command.args(["-L", GNU_ROOT]);
    }
    command.arg(exe).envs(envs.iter().copied());
    command.output().expect("qemu-arm runs")
}

/// The case's expectation file with `extension`, if it has one.
fn expected(stem: &str, extension: &str) -> Option<String> {
    std::fs::read_to_string(root().join(format!("tests/programs/{stem}.{extension}"))).ok()
}

/// Builds `source` for `target` into `exe`, checking it is a 32-bit ARM ELF.
fn build(cwd: &Path, source: &str, target: &str, exe: &Path, opt: &str) {
    let out = lughac(
        cwd,
        &[
            "build",
            source,
            "--target",
            target,
            opt,
            "-o",
            exe.to_str().unwrap(),
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{source} {target}: {}",
        text(&out.stderr)
    );
    let elf = std::fs::read(exe).expect("built");
    // ELF's class (32-bit is 1) and `e_machine`, little-endian at offset
    // 18: 40 is ARM.
    assert_eq!(
        (elf[4], u16::from_le_bytes([elf[18], elf[19]])),
        (1, 40),
        "{source}"
    );
}

#[test]
fn programs_run_on_32_bit_arm_as_they_do_on_x86_64() {
    let t = Temp::new();
    for target in targets("programs_run_on_arm32") {
        for stem in CASES {
            let exe = t.0.join(format!("{}-{target}", stem.replace('/', "_")));
            build(
                root(),
                &format!("tests/programs/{stem}.la"),
                target,
                &exe,
                "-O0",
            );
            let out = qemu(target, &exe, &[("LUGHA_WORKERS", "1")]);
            let code: i32 = expected(stem, "exit").map_or(0, |e| e.trim().parse().expect("a code"));
            let label = format!("{stem} ({target})");
            assert_eq!(
                out.status.code(),
                Some(code),
                "{label}: {}",
                text(&out.stderr)
            );
            if let Some(stdout) = expected(stem, "stdout") {
                assert_eq!(text(&out.stdout), stdout, "{label}");
            }
            if let Some(stderr) = expected(stem, "stderr") {
                assert_eq!(text(&out.stderr), stderr, "{label}");
            }
        }
    }
}

#[test]
fn tasks_spread_over_several_workers() {
    let t = Temp::new();
    for target in targets("several_workers_arm32") {
        let stem = "concurrency/green_threads/fan_out";
        let exe = t.0.join(format!("fan_out-{target}"));
        build(
            root(),
            &format!("tests/programs/{stem}.la"),
            target,
            &exe,
            "-O2",
        );
        let out = qemu(target, &exe, &[("LUGHA_WORKERS", "4")]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{target}: {}",
            text(&out.stderr)
        );
        assert_eq!(
            Some(text(&out.stdout)),
            expected(stem, "stdout"),
            "{target}"
        );
    }
}

#[test]
fn extern_structs_cross_to_c_by_value_on_32_bit_arm() {
    for target in targets("extern_structs_by_value_arm32") {
        for (name, main, prints) in PROGRAMS {
            let t = Temp::new();
            std::fs::write(t.0.join("main.la"), [DECLS, main].concat()).unwrap();
            std::fs::write(t.0.join("side.c"), SIDE).unwrap();
            std::fs::write(t.0.join("lugha.toml"), "[link]\nc = [\"side.c\"]\n").unwrap();
            for opt in ["-O0", "-O2"] {
                build(&t.0, "main.la", target, &t.0.join("prog"), opt);
                let out = qemu(target, &t.0.join("prog"), &[]);
                assert_eq!(
                    (out.status.code(), text(&out.stdout)),
                    (Some(0), prints.to_string()),
                    "{name} {opt} ({target}): {}",
                    text(&out.stderr)
                );
            }
        }
    }
}

#[test]
fn local_time_past_2038_works() {
    // 2100-07-01T00:00Z, past where a 32-bit `time_t` ends: New York's
    // offset then is summer time's, by the zone rule in `TZ`.
    let program = "fun main(console: Console, clock: Clock) {\n    \
                   console.println(clock.local_offset(4118083200000).debug());\n}\n";
    let t = project(program);
    for target in targets("time_past_2038_arm32") {
        build(&t.0, "main.la", target, &t.0.join("prog"), "-O0");
        let out = qemu(
            target,
            &t.0.join("prog"),
            &[("TZ", "EST5EDT,M3.2.0,M11.1.0")],
        );
        assert_eq!(
            (out.status.code(), text(&out.stdout)),
            (Some(0), "Ok(-14400)\n".to_string()),
            "{target}: {}",
            text(&out.stderr)
        );
    }
}

/// A fresh folder holding `main.la` with `program`.
fn project(program: &str) -> Temp {
    let t = Temp::new();
    std::fs::write(t.0.join("main.la"), program).unwrap();
    t
}

#[test]
fn run_and_test_start_32_bit_arm_builds_under_qemu() {
    let hello = "fun main(console: Console) {\n    console.println(\"hi\");\n}\n";
    let tests = "@test\nfun adds() {\n    assert_eq(1 + 1, 2);\n}\n\n@test\nfun wrong() {\n    assert_eq(1 + 1, 3);\n}\n";
    for target in targets("run_on_arm32") {
        let t = project(hello);
        let out = lughac(&t.0, &["run", "main.la", "--target", target]);
        assert_eq!(
            (out.status.code(), text(&out.stdout)),
            (Some(0), "hi\n".to_string()),
            "{target}: {}",
            text(&out.stderr)
        );
        let t = project(tests);
        let out = lughac(&t.0, &["test", "main.la", "--target", target]);
        let stdout = text(&out.stdout);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{target}: {stdout}{}",
            text(&out.stderr)
        );
        assert!(stdout.contains("1 passed, 1 failed"), "{target}: {stdout}");
    }
}

/// A program whose own C, on a thread of its own, holds Lugha values
/// through its exports: each handle is a `u64`, two registers on 32-bit ARM.
const HELD_MAIN: &str = "struct Tally { name: string, start: i64 }

extern fun open_tally(start: i64): Held<Tally> = Held.new(Tally { name: \"laps\", start: start });
extern fun first(t: Held<Tally>, add: i64): i64 = t.value().start + add;
extern fun maybe(t: Option<Held<Tally>>): i64 = match t {
    .Some(h) => h.value().start,
    .None => -1,
};
extern blocking fun host(): i64;

fun main(console: Console) {
    console.println(\"{host()}\");
}
";

/// The C side of [`HELD_MAIN`]: a thousand opens, reads and releases, and
/// `0` as `None`.
const HELD_SIDE: &str = "#include <stdint.h>
typedef uint64_t LughaHeld;
LughaHeld open_tally(int64_t start);
int64_t first(LughaHeld t, int64_t add);
int64_t maybe(LughaHeld t);
void lugha_held_release(LughaHeld held);

int64_t host(void) {
    int64_t sum = 0;
    for (int i = 0; i < 1000; i++) {
        LughaHeld t = open_tally(i);
        sum += first(t, 5000000000LL);
        sum += maybe(t);
        lugha_held_release(t);
    }
    return sum + maybe(0);
}
";

#[test]
fn c_holds_lugha_values_on_32_bit_arm() {
    for target in targets("held_arm32") {
        let t = project(HELD_MAIN);
        std::fs::write(t.0.join("side.c"), HELD_SIDE).unwrap();
        std::fs::write(t.0.join("lugha.toml"), "[link]\nc = [\"side.c\"]\n").unwrap();
        for opt in ["-O0", "-O2"] {
            build(&t.0, "main.la", target, &t.0.join("prog"), opt);
            let out = qemu(target, &t.0.join("prog"), &[]);
            assert_eq!(
                (out.status.code(), text(&out.stdout)),
                (Some(0), "5000000998999\n".to_string()),
                "{opt} ({target}): {}",
                text(&out.stderr)
            );
        }
    }
}

/// A program whose own C passes bytes through its exports: a count is a
/// 4-byte `size_t` on 32-bit ARM, and `LughaBytes` comes back in memory.
const BYTES_MAIN: &str = "extern fun sum(data: u8[]): i64 {
    let mut total = 0;
    for b of data {
        total += b as i64;
    }
    total
}
extern fun picture(n: i64): Option<u8[]> = if n == 0 { Some([137, 80]) } else { None };
extern blocking fun host(): i64;

fun main(console: Console) {
    console.println(\"{host()}\");
}
";

/// The C side of [`BYTES_MAIN`]: sums, a picture and `None`.
const BYTES_SIDE: &str = "#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
typedef struct LughaBytes { uint8_t *data; size_t len; } LughaBytes;
int64_t sum(const uint8_t *data, size_t data_len);
LughaBytes picture(int64_t n);

int64_t host(void) {
    uint8_t in[3] = {1, 2, 255};
    LughaBytes p = picture(0);
    LughaBytes none = picture(1);
    int64_t r = sum(in, 3) * 1000 + (int64_t)p.len * 10 + p.data[0] % 10;
    free(p.data);
    return r + (none.data == NULL && none.len == 0 ? 100000 : 0);
}
";

#[test]
fn bytes_cross_exports_on_32_bit_arm() {
    for target in targets("bytes_arm32") {
        let t = project(BYTES_MAIN);
        std::fs::write(t.0.join("side.c"), BYTES_SIDE).unwrap();
        std::fs::write(t.0.join("lugha.toml"), "[link]\nc = [\"side.c\"]\n").unwrap();
        for opt in ["-O0", "-O2"] {
            build(&t.0, "main.la", target, &t.0.join("prog"), opt);
            let out = qemu(target, &t.0.join("prog"), &[]);
            assert_eq!(
                (out.status.code(), text(&out.stdout)),
                (Some(0), "358027\n".to_string()),
                "{opt} ({target}): {}",
                text(&out.stderr)
            );
        }
    }
}
