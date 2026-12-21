## FEATURE: Exports and `--shared` libraries in `--via=mir` builds: `extern fun … { … }` that C calls, in executables and libraries; `Held<T>`; scopes C opens; `--jni` and WebAssembly modules.

This becomes milestone 388.

## OBJECTIVE
`--via=mir` builds refuse `--shared`. An executable with an exported function either stops (`a program without main`, for a library) or fails to link (`undefined reference to twice`), because the MIR lowers only what `main` reaches:

```lugha
// lib.la
struct Tally { n: i64 }
extern fun twice(x: c_long): c_long { x * 2 }
extern fun open(start: i64): Held<Tally> = Held.new(Tally { n: start });
extern fun add(h: Held<Tally>, by: i64): i64 { h.value().n + by }
```

```
$ lughac build --shared --via=mir lib.la
error: `--via=mir` builds an executable or prints its IR: not with `--shared` or `--emit=tokens|ast|mir`
```

After this PRP, `--via=mir` builds `liblib.so` and `lib.h`, and a C host calling `twice`, `open` and `add` gets what the default build's library gives.

**Measured before writing,** with a temporary patch (reverted), and a temporary switch sending every build of these test files through the MIR:
- **Now pass whole:**
  - `tests/exports.rs` (9 of 9): an export runs as a task and may wait, takes the capabilities it names, and gives strings;
  - `held` (5 of 5);
  - `c_scopes` (6 of 6), a task's failure kept as text included;
  - `export_bytes` (3 of 3);
  - `c_sized` (10 of 10, from 4): C's own integers across exports, in executables and libraries, and its cross-target runs;
  - `jni` (4 of 4) and `wasm` (7 of 7). Without `kotlinc` and `wasmtime` here, some of these only build; CI runs them whole.
- **The sweep:** 485 of 485 programs lowered still compile and match.
- **The default build:** its IR is the same for every suite program, but the two whose string constants are known to vary. Its own `held`, `c_scopes` and `export_bytes` tests pass.

## CONTEXT
- **Read first:**
  - `src/codegen/exports.rs`: each export gets a C entry, run as a task through `lugha_rt_export_run`. It converts C's arguments, makes the capabilities named, and calls the Lugha function through its function value.
  - `src/codegen/held.rs`: `$os.held_put`/`held_get` and the word a `Held` crosses as.
  - `src/codegen/scope_failures.rs`: a task's failure in a scope C opened goes to the prelude's `$keep_c_failure`.
  - `src/mir/lower.rs`: lowering starts from `main` and lowers what it reaches.
- **Changes:**
  - The MIR lowers every exported function as a root beside `main` (`main` first), and needs no `main` when there are exports.
    - An export's capabilities are made by their makers, as `main`'s are.
    - An export taking a `Scope` also lowers `$keep_c_failure`.
    - `$os.held_put` and `$os.held_get` become `Op::HeldPut` and `Op::HeldGet`.
  - Compiled code (`src/codegen/from_mir/`):
    - makes the C entries through codegen's own, calling the MIR's functions;
    - in a library, makes no `main`, and keeps its own functions internal;
    - calls `HeldPut` and `HeldGet` through codegen's halves.
  - Codegen's halves, split from what exists:
    - `c_exports_calling`, from `c_exports`;
    - `held_put_value` and `held_get_value`, from `held_call`.
  - The driver no longer refuses `--shared` with `--via=mir`, so `--jni` and `wasm32-unknown-unknown` libraries build this way too. `--emit=tokens|ast|mir` and a package's `target/` build stay refused.
- **Spec:** no language change. The spec gets a §11 row 388, a "Changes" line, and the `--via` row (which drops "Refused with `--shared`").
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none of these change:
  - which packages may run C (`ffi`);
  - which capabilities an export may take, and the checks on it (E0515 for WebAssembly);
  - the held table's checks (type, generation, release);
  - linking, the version script, `cc`/`zig` invocation;
  - lockdown.

  The MIR build calls codegen's own entries. No `unsafe`.

## REQUIREMENTS

### Must Do
- `lughac build --shared --via=mir lib.la` makes the same library and header as the default build. So do `--jni <class>` and `--target=wasm32-unknown-unknown`.
- An executable built with `--via=mir` exports its `extern fun … { … }` functions as the default build does, so C linked into it can call them.
- **An export from the MIR:**
  - runs as a task, so it may wait, spawn and use scopes;
  - is given fresh capabilities for those it names;
  - takes and gives C's own integers, strings, bytes and `Held<T>`, as the default build's do;
  - takes a scope C opened, its tasks' failures kept as text for `lugha_scope_close`;
  - runs the library's constants once, on the first call.
- `Held.new(v)` and `h.value()` work from the MIR, with the default build's panics: released, made-up, or another type's handle.
- The interpreter runs none of this. A program holding values for C needs the system, reported after any call of C or `$os`.
- `--via=mir` still refuses `--emit=tokens|ast|mir` and a package's `target/` build. Its message names only those.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, the checker's rules, the header or JNI glue, linking or the `ffi` permission.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Exported functions are roots, as `main` is.** Lowering queues them after `main`, so `main` stays the first body, and a library's first body is its first export. "A program without `main`" stays the gap only when there are no exports either.
  2. **A library's own functions are internal** when compiled from the MIR. Only its C entries are its door. A name like `…/show@Display` otherwise reaches the linker's version script, which reads `@` as a version and refuses it. The default build keeps instances internal and hides the rest with the version script; the library's exported symbols are the same either way. An executable's functions stay external, as now.
  3. **`Held`'s two calls get ops of their own,** not `Op::Os`. They are not the system's calls: they need the value's type, which the runtime's `$os` signatures don't carry. Their operands are borrowed, as every runtime op's are, so compiled code retains the value it puts in the table.
  4. **`$keep_c_failure` is lowered only when an export takes a `Scope`.** Lowering it in every program that spawns would put a `$os` call into each one, and the interpreter would refuse them all.
  5. **An export's capabilities** are made by the makers the MIR lowered. They are handed to codegen's entries through the same table codegen reads (`monos`), as the failure reporters are now.
- **File sizes:**
  - `src/codegen/from_mir/mod.rs` grows to about 330 lines;
  - `src/codegen/held.rs` to about 210;
  - `src/codegen/exports.rs` to about 240;
  - `src/mir/lower.rs` was already 497 lines, so where lowering starts (`main` and the exports, and what a root needs lowered with it) goes into a new `src/mir/lower_roots.rs` (about 70 lines), leaving `lower.rs` at 495.

## TESTS
- [ ] MIR tests:
  - a library's exports are lowered without `main`, and a program's beside it, `main` first;
  - an export's capabilities have their makers lowered;
  - `Held.new` and `h.value()` print as `rt.held_put`/`rt.held_get`;
  - an export taking a `Scope` lowers `$keep_c_failure`; a spawning program without one doesn't;
  - a program holding values for C needs the system;
  - a program with neither `main` nor exports stays unsupported.
- [ ] `codegen/from_mir` unit tests:
  - a library has a C entry per export and no `main`, its functions internal;
  - an executable's export is an entry beside `main`;
  - `Held.new` calls `lugha_rt_held_put`, `value()` `lugha_rt_held_get`.
- [ ] Integration tests (new `tests/mir_build_exports.rs`), at `-O0` and `-O2`, each matching the default build's output:
  - the OBJECTIVE's library, called from a C host built with `cc`: C's integers, a string, `Held`, and a released handle's panic;
  - an export that waits and spawns, called from four C threads;
  - an export taking `Fs`;
  - a scope C opens, a task's failure kept;
  - an executable whose C file calls its export;
  - `--target=wasm32-unknown-unknown` builds (run under `wasmtime` when installed);
  - `--jni` builds its glue (run under `java` when installed).
- [ ] `tests/mir_build.rs`: the refusal test drops `--shared`.

## ACCEPTANCE
- [ ] The sweep builds every lowered program, all matching, at `-O0` and `-O2`.
- [ ] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir_build_c --test mir_build_exports --test mir --test comments --test emit_mir`;
  - the default build's own `--test exports --test held --test c_scopes --test export_bytes --test c_sized`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean;
  - the default build's IR is unchanged (diffed over the suite).
- [ ] Records updated:
  - the spec's §11 row 388, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- Indexing through a type's own `index` (`g[0] += 1.0`), and the other programs the MIR doesn't lower.
- Then measuring the MIR's builds against codegen's: speed, size and retains.
