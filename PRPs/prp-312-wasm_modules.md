## FEATURE: WebAssembly modules for hosts that give nothing (`wasm32-unknown-unknown`, `--shared`): milestone 297

## OBJECTIVE

A Lugha library builds into a WebAssembly module that a host loads with no imports at all: no WASI, no host functions. That is how Rapidkoi runs apps, so a Rapidkoi app can be written in Lugha instead of Rust.

```lugha
// sum.la
extern fun sum_to(n: i64): i64 {
    let mut total = 0;
    for i in 1..n + 1 {
        total += i;
    }
    total
}
```

```sh
lughac build --shared --target=wasm32-unknown-unknown sum.la   # writes sum.wasm
wasmtime --invoke sum_to sum.wasm 10                           # 55
```

`sum.wasm` exports `memory` and `sum_to`, and imports nothing. A panic, such as an integer overflow in `sum_to(10_000_000_000)`, traps the call, which the host sees as an error.

For Rapidkoi, the app's package adds a small C file through `[link] c = ["glue.c"]`. The C file exports what Rapidkoi calls: `rapidkoi_version`, `alloc`, `handle(sp, sl, ep, el) -> i64` and `view`. It calls the Lugha exports and passes bytes through externs filling a `mut u8[]`. No new language feature is needed. The guest library itself (the counterpart of `rapidkoi-rust`) lives in its own repository and isn't part of this PRP.

## CONTEXT

- **Read first:**
  - `src/codegen/targets.rs` (the `Target` table; "all have the same scalar sizes");
  - `src/codegen/emit.rs` (the LP64 assertion, target initialization);
  - `src/codegen/split_leaves.rs` (`byte_size`: pointers are 8);
  - `src/link/runtime_parts.rs` (per-system parts), `src/link/shared.rs` (each system's export list), `src/link/zig.rs` and `src/link/compiler.rs`;
  - `runtime/tasks/exports.c` (how an export runs), `runtime/tasks/stacks.c` (the stack mask and the step budget), `runtime/tasks/unwind.c` (panics).
- **Who it's for:** Rapidkoi (`../rapidkoi/packages/core/src/guest/guest.la`).
  - It instantiates a guest with no host functions. Limits: one memory, one table, 256 MiB, and fuel per call.
  - A guest exports `memory`, `rapidkoi_version() -> i32`, `alloc(i32) -> i32`, `handle(i32, i32, i32, i32) -> i64` and `view(i32, i32) -> i64`.
  - Every call runs to completion, and a trap is already reported as an error.
  - Checked here against its Wasmtime (C API 49.0.3) with its own config: modules using memory64, exceptions, bulk memory and tail calls are all accepted.
- **Spec and Draft:**
  - The Draft's Part 9 step 7 plans WASI programs with one worker. This is a smaller, earlier step: modules with no host. WASI programs (`main`, `Console`, `Fs`) stay step 7, a later PRP.
  - Part 9.1 rules 1 to 3: zig builds foreign targets, the runtime stays C source, zig 0.17 or newer. zig 0.17.1 compiles and links C for wasm32 here with its bundled wasi-libc.
  - Spec §7 and §8: `extern fun` with a body, `--shared`.
  - The Draft is amended: step 7 gains this as its first part.
- **Decisions:** none open. Depends on PRP-313 (4-byte pointers, decision 232). This PRP adds decision 234 (below).

## REQUIREMENTS

### Must Do

- **A target, `wasm32-unknown-unknown`:**
  - `--target` accepts it, for `build --shared` only.
  - The output is `<name>.wasm`.
  - Its exports are exactly the `extern fun`s with bodies, the C files' own exported functions (`__attribute__((export_name))`), and `memory`.
  - **It has no imports.** A call to an extern no linked C file defines fails the link, naming the symbol, instead of becoming an import.
- **4-byte pointers come from PRP-313** (32-bit ARM Linux), which this PRP depends on: wasm32 only states its pointer size in the `Target` table.
- **Runs one call at a time:**
  - an exported call runs in place on the caller's stack, as calls from the program's own thread already do;
  - the first call sets up the runtime, with no home thread and no worker threads.
- **Panics trap:**
  - the message goes nowhere and the call ends with WebAssembly's `unreachable`;
  - `defer`s don't run (nothing outside the module could observe them);
  - codegen emits plain calls with no landing pads on this target, and stack overflow traps too.
- **Refused at build time** with a new diagnostic, pointing at the construct and naming the target: anything that needs a second task or a wait.
  - **Tasks:** `spawn`, actors.
  - **Channels:** making one, `select`.
  - **Waits:** `sleep`, deadlines and timeouts.
  - **Callbacks:** `spawned` and `realtime` ones.
  - **C calls:** `extern blocking fun`.
  - A `scope` with none of these inside builds.
- **Refused at build time, as a link error** (the existing `src/link/errors.rs` path):
  - a program with `main` (this target makes libraries);
  - `std.tls` and `std.crypto` (no OpenSSL for wasm);
  - `[link] libs` and `pkg-config` (no system libraries).
  - `[link] c` files compile for wasm32 through zig.
- **`run` and `test` refuse the target** (exit 2): there's nothing to start. Tests of an app's logic run natively.

### Must NOT Do

- **No WASI:** no `main`, no capabilities, no `wasm32-wasip1`. That's the next PRP.
- **No tasks on wasm:** no Asyncify, no stack-switching proposal. They come with WASI's cooperative threads, once stable.
- **No wasm exceptions.**
- **No memory64:** see decision 2 below.
- **No Rapidkoi-specific code in lughac,** and no guest library here.
- **No new crate.** inkwell's `target-webassembly` feature is turned on, which is the same crate.

## DESIGN

- **Linking:**
  - codegen emits `wasm32-unknown-unknown` objects;
  - zig links them as `zig cc -target wasm32-wasi -nostartfiles -Wl,--no-entry -Wl,--export=<name>… -Wl,--stack-first -Wl,-z,stack-size=<S>`, using wasi-libc only for what needs no host: `malloc` (over `memory.grow`), string functions, `snprintf`, `strtod`, `libm`;
  - `--gc-sections` drops the rest;
  - an integration test reads the module's import section and requires it to be empty, so a runtime change that reaches the OS can't slip in.
- **The runtime's wasm layer, `os/wasm/`:** one file implementing `os/layer.c`'s functions.
  - **Memory** comes from `malloc`.
  - **Threads, sockets, files, processes, clocks and signals** trap if reached (the build-time refusals keep them unreachable).
  - **`os/posix/` isn't joined.**
  - **No task switch.** wasi-libc without threads turns `__thread` into plain globals and atomics into plain loads and stores.
- **The stack check stays.** The shadow stack goes first in memory (`--stack-first`) at a power-of-two size `S`, so the stack mask and the step budget at its top work unchanged. The engine's own call stack may run out first; that's also a trap.
- **New diagnostic:** the next unused code in codegen's range (E0515 at the time of writing), with its page in `docs/errors/`. For example: "`spawn` isn't available on `wasm32-unknown-unknown`: a module there runs one call at a time".
- **Security, for review:**
  - zig runs with new link arguments (`src/link/`);
  - a new runtime OS layer (no lockdown: the host is the sandbox, and the module has no imports to misuse);
  - CI downloads a pinned `wasmtime` CLI, checked by SHA-256, to run the tests' modules.
  - No `unsafe`.

## TESTS

- [ ] `src/codegen/targets.rs`:
  - the triple, the pointer size of 4, and that `--target` parses it;
  - existing targets still state 8.
- [ ] `tests/wasm.rs` (new): skips without zig or wasmtime, and fails with `LUGHA_CROSS_TESTS=required`.
  - `sum.wasm` builds, imports nothing and exports `memory` and `sum_to`; `wasmtime --invoke sum_to sum.wasm 10` prints 55.
  - Strings, arrays, maps, structs, enums, closures, interfaces and generics inside an export give the same answers as the native build of the same file.
  - An overflow traps; deep recursion traps.
  - A `[link] c` file exporting `handle` reaches a Lugha export and passes bytes both ways (a Rapidkoi-shaped round trip).
  - Each refused construct is rejected with the new code, and a `scope` without them builds.
  - `main`, `std.tls`, `[link] libs` and `run --target=wasm32-unknown-unknown` are each refused.
  - A call to an undefined extern fails the link.
- [ ] Native targets are unchanged: `cargo test --lib`, `--test shared`.

## ACCEPTANCE

- [ ] The objective's commands work on Linux. A Rapidkoi-shaped module built from Lugha (`rapidkoi_version` and a `handle` echoing CBOR bytes) opens in `../rapidkoi`'s `./main`. That's checked by hand, since rapidkoi is read, never written, from here.
- [ ] CI runs `tests/wasm.rs` with wasmtime installed.
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Documentation updated:
  - the spec (§8 targets, §11 row);
  - the Draft's Part 9 step 7;
  - decision 234;
  - README's targets, CHANGELOG, TODO and CLAUDE.md (the Targets and STACK lines);
  - the skill's C-interop page.

## DECIDED HERE (for review)

1. **First target: modules with no host.** This is the user's choice (2026-12-01): Rapidkoi is the first user, and its guests get no imports. WASI programs follow.
2. **wasm32, not wasm64:**
   - **Why not wasm64:** it would keep lughac's 8-byte pointers and skip the audit, and Rapidkoi's Wasmtime accepts it. But wasi-libc doesn't exist for wasm64, so the runtime would need its own `malloc`, `snprintf` and `strtod`, including float formatting, which is hard to get right. wasm64 memory is also slower: every access is bounds-checked. And browsers and other hosts accept it less widely.
   - **Why wasm32:** it's what Rust's guests and every host use by default, and wasi-libc comes with zig.
   - **The cost:** lughac learns 4-byte pointers, which PRP-313 does first.
3. **Panics trap without unwinding.**
   - Wasm exceptions need LLVM's new encoding, and an unwinder zig doesn't ship for wasm.
   - A module with no host can't observe its `defer`s.
   - Rapidkoi already treats a trap as an error.
   - With WASI programs, where output is observable, unwinding comes back.
4. **Concurrency is refused at build time,** not trapped at run time, so a mistake shows in the editor.
5. **Exports are declared as elsewhere.** The C file's `export_name` covers names a host requires, so lughac knows nothing about any one host.
6. **The stack goes first in memory, at a power-of-two size,** so the stack mask works unchanged.
7. **A new decision, 234:** WebAssembly in two steps, host-less modules (this PRP) then WASI programs; wasm32; and panics as traps until WASI.

## CHANGED WHILE BUILDING (for review)

1. **A reactor, so `_initialize` is exported too.** zig links its start files whatever `-nostartfiles` says; its reactor model (`-mexec-model=reactor`) is the one that imports nothing. It adds `_initialize`, which runs C's constructors; a host may call it first, and Lugha's runtime has none. Rapidkoi looks exports up by name, so an extra one does no harm.
2. **No `--stack-first`:** zig's linker refuses the flag, and already puts the stack first, at 0, ending at `-z stack-size` (1 MiB).
3. **`scope` is refused too (E0515),** even with no task inside: its runtime is the scheduler's (waits, the clock), and a scope's only use is tasks. Recording it as an effect also makes a constant's E0445 name the scope before a `spawn` inside it.
4. **How E0515 finds things:** each export is followed through the calls it reaches, as a constant's value is (`check/hostless.rs`, beside `purity.rs`), refusing every effect (`spawn`, `scope`, `Chan.new`, printing intrinsics, any `$os` operation) and C that is `blocking` or takes `spawned`/`realtime` callbacks. It points at the export's call leading there, its help the path (`` `nap` calls `task.sleep`, which uses the operating system ``). It runs only on a program that otherwise type-checks.
5. **E0339** (new): `[link] libs` for wasm32. E0334 gets wasm's own words.
6. **The import check runs after every wasm link** (`link/wasm.rs` reads the import section): a module that would import anything is deleted and the build fails (exit 2), naming the imports. It caught the runtime's stdio and clock paths while building.
7. **C files for wasm32 compile with `-fno-stack-protector -fsanitize-trap=undefined`:** zig compiles C without `-O` in its debug mode, with a stack protector and UBSan's reports, whose support code imports randomness and printing. Undefined behaviour still traps.
8. **The runtime:** `die`, `panic_with`, `program_exit` and the unwinder trap on wasm (`LUGHA_RT_WASM`); exports run in place, the first call starting the allocator with no region (every block from `calloc`) and the stack mask from the linker's `__stack_low`/`__stack_high`; the hash key is fixed (a module has no randomness). `lugha_rt_task_fiber_main` isn't `used` there, which kept the scheduler alive. `lugha_rt.c`'s string helpers moved to `text/chars.c` to stay under 500 lines.
9. **`--jni` with wasm32 is exit 2.** `run` and `test` are too, as planned.
10. **wasmtime in CI** is v49.0.3 (the release Rapidkoi embeds), checked against the SHA-256 GitHub records for the asset. Locally, the run checks were made with Node's WebAssembly (the CLI wasn't installed here), so `tests/wasm.rs`'s wasmtime runs are first exercised in CI.
