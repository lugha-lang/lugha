---
title: The lughac command
summary: Every lughac command and option: check, run, build, test, fmt, explain, other platforms, shared libraries and the run-time reports.
---

# The lughac command

## Overview

`lughac` is the whole toolchain: it checks, builds, runs, tests and formats
Lugha programs, explains error codes, serves editors, and prints this skill.
A command takes the program's `main.la` (or the files and folders to work
on); its exit code is 0 when all went well, 1 when the program has errors
(or, for `run`, whatever the program returned), and 2 for a wrong command
line or a problem in lughac itself.

```sh
lughac check main.la
lughac run main.la
lughac build main.la -o hello -O2
lughac test
lughac fmt
```

## Reference

### Commands

| Command | What it does |
| --- | --- |
| `lughac check main.la` | lexes, parses and type-checks, reporting every error; builds nothing |
| `lughac facts main.la` | for each function: the capabilities it takes, what it does outside the program (`uses Dir`, `calls C`, …) and what it reaches through its calls; `--json` for tools |
| `lughac api [folder] [--write \| --check]` | a package's public API, one line per `public` item; `--write` saves it as `lugha.api` beside `lugha.toml`, `--check` (for CI) fails with each change, whether it is breaking or minor, and the version it needs; a library with functions C calls also gets its C signatures and each struct's layout on every target, so a change that breaks C on 32-bit ARM only is named |
| `lughac diff v0.3.0` / `lughac diff main HEAD` | what changed in a package between two git revisions (or folders ending in `/`), one line per definition: `changed` (signature or body), `added`, `removed`, `moved`, `renamed`, with the API verdict and the effects a function gained or lost (`now uses Net: …`); renamed locals, layout and comments don't count; `--json` for tools; nothing is checked out |
| `lughac run main.la` | builds into a temporary file and runs it; the exit code is the program's |
| `lughac build main.la [-o out]` | builds an executable, named like the file without `.la` unless `-o` says |
| `lughac run` / `lughac run admin` | in a package whose `lugha.toml` lists `[programs]`: runs the first one, or the one named; `build`, `check`, `facts` and `update` take a name too. An argument ending in `.la` is always a file |
| `lughac build` in a package | writes `target/debug/<name>` (`-O2`: `target/release/<name>`; another machine's under `target/<triple>/`), never beside the sources; when nothing it reads changed, it prints `… is up to date`, and `lughac run` starts the last build without compiling. `-o` writes where it says. Delete `target/` to build afresh |
| `lughac test [paths…]` | builds and runs every `@test` function, each in its own process |
| `lughac fmt [paths…]` | formats `.la` files in place, in the one style; `--check` writes nothing and exits 1 if a file would change |
| `lughac explain E0401` | prints the code's page: what it means, an example and the fix; without a code, lists every code |
| `lughac skill [page]` | prints this skill: the overview, or one page; `--list`, `--search text`, `--export dir` |
| `lughac skill --install` | writes this skill where Claude Code reads it, `~/.claude/skills/lugha/`, replacing an older copy; `--project` writes `./.claude/skills/lugha/` instead |
| `lughac init [dir]` | starts a program in a folder (`--lib` a library, `--name N`); never overwrites a file |
| `lughac update main.la` | fetches each git package's newest matching tag and rewrites `lugha.lock` |
| `lughac lsp` | the language server, on standard input and output, for editors |

### Options for check, run and build

| Option | What it does |
| --- | --- |
| `--diagnostics=json` | one JSON object per error on stderr, with a `"rendered"` text; for tools (also on `fmt` and `test`) |
| `-O2` | optimises; `-O0`, the default, builds faster. Overflow and bounds checks stay in both |
| `--cpu=x86-64-v3` | the x86-64 level to build for (`x86-64`, `x86-64-v2`, `-v3`, `-v4`); `native` runs only on CPUs like this one |
| `--target=TRIPLE` | builds for another platform (below) |
| `--offline` | runs no `git`: every git package must be locked and already fetched |
| `--emit=tokens`, `ast`, `ir` | `build` only: prints one stage of the compiler and stops |

### Options for test

| Option | What it does |
| --- | --- |
| `--filter T` | only tests whose `module.name` contains `T` (repeatable); `--exact` for whole names |
| `--integration` | also runs `@test(integration)` tests, which are given the real world |
| `--timeout S` | fails a test running longer than `S` seconds (10 by default) |
| `--shuffle[=SEED]` | plain tests pick ready tasks at random from `SEED`, to shake out ordering bugs; the seed is printed to repeat a failure |
| `--list` | lists the tests and where they are, running nothing |
| `--json` | one JSON object per line, for editors |

### Formatting

`lughac fmt` has no options for style: every program looks the same. A
comma list (arguments, parameters, an array, a struct literal, imports)
joins onto one line when it fits. **A comma after its last element keeps it
one element per line**, so a list that should stay tall is written with a
trailing comma:

```lugha
fun main(console: Console) {
    let sizes = [
        10,
        20,
        30,
    ];
    console.println(sizes.len);
}
```
```output
3
```

### Other platforms

The default target is the machine lughac runs on. `--target` builds for
another; a target other than this machine's needs `zig` 0.17 or newer on
`PATH` (or beside lughac), which lughac uses as its C compiler and linker.

| Target | Builds | Needs |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | Linux executables against glibc | zig for the CPU that isn't this one |
| `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` | static Linux executables, no libraries needed to run | zig |
| `armv7-unknown-linux-gnueabihf`, `armv7-unknown-linux-musleabihf` | 32-bit ARM Linux (ARMv7 with hard floats) | zig |
| `aarch64-apple-darwin` | a macOS program for Apple Silicon | zig |
| `x86_64-pc-windows-gnu`, `aarch64-pc-windows-gnu` | a Windows `.exe` | zig |
| `aarch64-linux-android`, `x86_64-linux-android`, `armv7-linux-androideabi` | an Android 10+ executable | the Android NDK (`ANDROID_NDK_HOME`) |
| `wasm32-unknown-unknown` | with `--shared` only: a WebAssembly module importing nothing | zig |

`run` and `test` take `--target` too: a Linux build for another CPU runs
under `qemu-aarch64` or `qemu-arm` when it is installed. A macOS, Windows
or Android build is copied to that system to run.

A program reaching `std.tls` or `std.crypto` for another target needs
OpenSSL built for it, named by `LUGHA_OPENSSL_<TARGET>` (the triple in
capitals, `-` as `_`).

### Libraries for other languages

| Command | What it makes |
| --- | --- |
| `lughac build --shared lib.la` | `liblib.so` (on macOS `liblib.dylib`, on Windows `lib.dll`) and `lib.h`: the `extern fun … { … }` functions C calls by name |
| `… --shared --target=wasm32-unknown-unknown` | `lib.wasm`, the same functions exported; anything needing a host (printing, tasks, files) is an error |
| `… --shared --jni com.example.Words` | also `com/example/Words.kt` and its JNI glue, for Kotlin on the JVM or Android; `--jni-lang java` for Java |

### Run-time reports

Variables read when the built program starts:

| Variable | What it reports |
| --- | --- |
| `LUGHA_COPY_REPORT=1` | at exit, each write that copied a shared array or interface value, by place, most items first |
| `LUGHA_RC_REPORT=1` | at exit, objects still alive, counted (`2` also lists where each was made) |
| `LUGHA_RC_POISON=1` | keeps freed objects as markers, so a use after free panics instead of reading garbage |
| `LUGHA_RC_CHECK=1` | panics when an object not shared between tasks reaches a second one |
| `LUGHA_WORKERS=N` | runs tasks on `N` threads (one per CPU by default); `1` gives one order of events |

```sh
LUGHA_COPY_REPORT=1 lughac run main.la
LUGHA_WORKERS=1 lughac test
```

### Build timings

`LUGHA_TIME=1` makes lughac itself print, on stderr after the command, how long each stage of the build took, then the total: loading and parsing, the prelude, checking, lowering, building and optimising the LLVM code, machine code, then compiling C and linking. A stage run for several test files is summed and counted. An up-to-date build runs no stage, so it prints nothing.

```sh
LUGHA_TIME=1 lughac build main.la
```

## Examples

A program and its test, checked, run, formatted and tested:

```lugha
fun double(x: i64): i64 = x * 2;

fun main(console: Console) {
    console.println(double(21));
}

@test
fun doubles() {
    assert_eq(double(4), 8);
}
```
```output
42
```

```sh
lughac check main.la          # no output: no errors
lughac run main.la            # 42
lughac fmt --check main.la    # exit 0: already formatted
lughac test main.la           # one test passes
```

Building the same program for a Raspberry Pi running 64-bit Linux, and
trying it here under qemu:

```sh
lughac build --target=aarch64-unknown-linux-musl main.la -o double-arm
lughac run --target=aarch64-unknown-linux-musl main.la
```

Reading errors as JSON from a script:

```sh
lughac check --diagnostics=json main.la 2> errors.json
```
