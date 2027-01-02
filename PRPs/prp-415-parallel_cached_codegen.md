## FEATURE: A `-O0` build compiles its code in parallel units, one per module, and reuses each unit's object while its code is unchanged (milestone 399)

## OBJECTIVE

Editing one module and building again takes a few seconds, not eleven. Today every build turns the whole program into one LLVM module and compiles it on one thread, prelude and std included, even when one line changed.

Measured with an optimised `lughac` (this branch's `LUGHA_TIME=1`) on a 37,000-line package of 269 files, building `cmd/studio` on a 4-core machine with 7 GB:

```
                 -O0        -O2
load and parse   0.05 s     0.05 s
check            0.25 s     0.25 s
lower to MIR     0.45 s     0.44 s
build LLVM IR    2.71 s     2.69 s
LLVM passes      1.63 s    28.53 s
machine code     5.26 s    24.97 s
C and link       0.13 s     0.12 s
total           10.95 s    57.53 s     peak memory 0.5 GB
```

After this PRP, at `-O0` (the unit count and the times are illustrative):

```
$ lughac build cmd/studio/main.la          # first build: 4 units at a time
$ echo '// note' >> packages/llm/client.la
$ LUGHA_TIME=1 lughac build cmd/studio/main.la
lughac: load and parse        46.0 ms
lughac: parse prelude          4.8 ms
lughac: check                253.7 ms
lughac: lower to MIR         450.6 ms
lughac: build LLVM IR        …  ms  (41 units)
lughac: LLVM passes          …  ms  (1 of 41 units; 40 reused)
lughac: machine code         …  ms  (1 of 41 units)
lughac: C and link           …  ms
```

Targets, on that machine and package:
- **A first build:** at most 5.5 s at `-O0`, down from 10.95 s, since building the IR, passes and machine code run on every core.
- **Building again after editing one module:** at most 2.5 s, down from 10.95 s. Only the edited unit runs LLVM's passes and machine code. Every unit still builds its IR, because the IR is what decides whether a unit changed.
- **`-O2`:** unchanged, one module as today. See the calls below.

What a program does is unchanged: every suite program prints, exits and reports as before, with no more objects left live.

## CONTEXT

- **Files to read first:**
  - `src/codegen/program.rs` `lower`: the whole program into one module, the order of its declarations;
  - `src/codegen/emit.rs` `emit_object_from_mir`, `write_object`: passes, stack checks, slot sharing, the object;
  - `src/driver/linking.rs` `build_with`: one `prog.o` handed to `link::link_with`, which already takes a list;
  - `src/codegen/program.rs` `declare`: the linkage rule (a library's functions, the prelude's and std's internal; a program's own external);
  - `src/codegen/interfaces.rs` `type_id`: `lugha_type_<T>`, a byte whose address identifies a type to type patterns;
  - `src/codegen/consts.rs`, `program.rs` `const_init`: constants' globals and their initialiser;
  - `src/link/object_cache.rs`: the C object cache, atomic installs by rename, "the cache never fails a build";
  - `src/driver/target_dir.rs`, `freshness.rs`: a package's `target/<profile>/` and the whole-build fingerprint;
  - `src/timing.rs`: the stage timer this builds on.
- **Files this creates:**
  - `src/codegen/units.rs`: splitting the MIR bodies into units;
  - `src/codegen/unit_link.rs`: the linkage and visibility of what crosses units;
  - `src/driver/unit_cache.rs`: reusing a unit's object;
  - tests.
- **Files this changes:** `program.rs`, `emit.rs`, `interfaces.rs`, `consts.rs`, `linking.rs`, `timing.rs`, and wherever a helper global or function is made for the whole module.
- **Spec:** nothing a Lugha program can see changes. The symbol prefixes (§8, core decision 6) stay as they are; no new prefix is needed. §11 gets row 399; CLAUDE.md's stack and commands get `LUGHA_JOBS`.
- **Decisions:** none open apply. Core decision 4 (the compiler's shape) is kept, since stages still depend only backwards: the MIR never reads codegen. The new cache is trusted as the C object cache is (`object_cache.rs`: lughac's own folder, like the git package cache).

## REQUIREMENTS

### Must Do

**Units:**
- At `-O0`, split the program's MIR bodies into units, one per module (each `.la` file), with the prelude as one unit and each std module as its own.
- Lower each unit in its own LLVM context, on up to `N` threads at once, then run its passes and write its object.
  - `N` is the machine's CPU count, or `LUGHA_JOBS=N` when set to a number from 1 up; any other value is ignored.
  - `LUGHA_JOBS=1` builds the units one after another, for machines short of memory.
- Link every unit's object with the runtime, as one object is linked today.

**What lives where:**
- **Bodies:** each body is defined in one unit, at external linkage and hidden visibility. Every unit calling it declares it. Hidden, so a `--shared` library still exports only its C entries.
- **Generic instances and owning instances (`f.$own`):** each is defined in every unit that reaches it (through other instances too), as `linkonce_odr` with hidden visibility, so the linker keeps one. A unit then depends only on the generic bodies it instantiates, not on which other units use them.
- **Helpers codegen makes on demand** (drop, copy and debug functions, function-value thunks, interface tables, actor and task entries): made in each unit that uses them, at internal linkage, as today's one module makes them.
- **Identity globals:** what is compared by address must exist once in the linked program. This covers `lugha_type_<T>` and any other global a test finds compared by address. Each is `linkonce_odr`, in a comdat on Windows.
- **Constants:** their globals and `lugha_const_init` are defined once, in the main module's unit; other units declare them.
- **C entries** (`main`, the test entry, exports, callbacks' C functions): defined in the unit of the module declaring them, and `main` in the main module's unit.
- **Per-unit passes:** the stack checks and slot sharing run on each unit as they run on the one module today.

**Reuse:**
- After lowering a unit, hash its IR text together with everything else that decides its object: `lughac`'s executable (path, size, time, as the fingerprint reads it), the target, `--cpu`, the level and the instruments.
  - If the unit's slot holds an object made from the same hash, reuse it and skip passes and machine code.
  - Otherwise compile the unit and replace the slot.
- One slot per unit, so the store stays one build's worth of objects per program and target:
  - for a package build: `target/<profile>/units/<program>/<unit>.o`, with the hash beside it;
  - for a lone file, an `-o` build or a test executable: `<cache root>/units/<hash of the main file's path, target, level>/`.
- Install each object by writing it to a temporary file and renaming it into place, so concurrent builds and a stopped build never leave a half-written object.
- A cache that can't be read or written never fails a build. The unit compiles into the build's temporary folder instead, silently, as the C object cache does.

**Reports:**
- `LUGHA_TIME=1` reports how many units each stage ran: `(41 units)` for building the IR, `(1 of 41 units; 40 reused)` for passes and machine code.
- `--emit=ir` still prints the whole program as one module, exactly as today, so the reproducible-IR test and `tests/mir_build.rs` compare the same text.

### Must NOT Do
- **Change `-O2`.** It stays one module on one thread. Splitting it loses inlining across units (the prelude's string and array helpers into a program's loops), which the benchmarks would feel. Parallel `-O2` needs ThinLTO or similar: a later PRP, measured against `bench/`.
- **Skip building a unit's IR.** Deciding that a unit is unchanged before lowering it needs a key from the MIR: every layout, signature, `keeps` entry and generic body the unit sees. That is the next PRP, once this one shows what's left. Here the IR itself is the key, so a stale object is impossible by construction.
- **Cache the checker's or the MIR's results.** Together they take 0.7 s of the 11.
- **Split `--emit=ir`.** Its output stays one module.
- **Add a crate.** Threads are `std::thread::scope`; hashing is the object cache's own `fnv1a`, taken twice with two seeds for 128 bits.
- **Touch how `cc` and `pkg-config` run on `[link]` input** (`src/link/`, security-reviewed). Only the list of objects handed to `link_with` grows.

## DESIGN

**Splitting.** `units::split(program, modules) -> Vec<Unit>`:
- Each body goes to the unit of the module whose path starts its name (`a/b.f`, `$prelude.…`, `$std.json.…`).
- Instances go to every unit that reaches them: a closure over the MIR's direct calls and function values, walking instances only.
- Units are sorted by name, so the IR and the objects come out the same on every build.

**Lowering a unit.** `program::lower` becomes `lower_unit(context, whole, unit)`:
- Computed once for the program and shared read-only across threads: `whole` holds `Checked`, the MIR, the symbol table, `Types`, and the gap check. The checker's and the MIR's data hold no `Rc` or `RefCell`.
- Each unit's `Lowerer` declares every enum, struct and constant, as today, then defines only its own bodies.
- The one-module build, for `-O2` and `--emit=ir`, is the same walk over a single unit holding everything, so there is one lowering path, not two.

**The key.** A unit's IR text is built in its context before any pass runs. Hashing it costs far less than LLVM's passes and machine code. Two units with the same IR and settings make the same object: LLVM at `-O0` is deterministic, and the reproducible-IR test already holds lughac to the same IR.

**Linkage.**
- ELF and Mach-O merge `linkonce_odr` definitions by name.
- COFF needs each in a comdat of its own name. `unit_link.rs` sets it for Windows targets.
- wasm-ld merges them as ELF does.
- A test in each of `tests/windows.rs`, `wasm.rs` and `arm.rs` links a two-module program to prove it.

**Memory.** Each context holds one unit, so peak memory stays near today's 0.5 GB on 4 threads. `LUGHA_JOBS` is there for smaller machines, in the spirit of `-j` for cargo.

**Errors.**
- A unit failing to lower or verify stops the build with today's `CodegenError`, naming the function.
- A panic on a worker thread is a lughac bug. It is caught at the join and reported as an internal error (exit 2), as a panic on the main thread is.

**Security.** No external input beyond what lughac already reads. Nothing is run. The new files are written under the package's `target/` or the cache root, both already lughac's own. No `unsafe`: inkwell's `Context` is created and dropped on the thread using it.

## CALLS I MADE (for review)

1. **`-O0` only.** Release builds keep today's code and speed (57 s here) until a ThinLTO PRP measures them against `bench/`. Debug builds are the edit, build, run loop this is for.
2. **One unit per module.** The module is what a person edits, so it's the natural unit of reuse. The prelude and std get theirs too, since they're what's reused most. Splitting a huge module further is left until a measurement shows one dominating.
3. **The IR as the key.** It is exact, so it can't go stale. It leaves the IR-building stage (2.7 s here, but parallel now) running on every build; skipping it is the next PRP's job.
4. **Instances copied into each unit as `linkonce_odr`**, not placed in the generic's home unit. This keeps a unit's object stable when an unrelated module starts using the same instance. The cost is some duplicated work across units, which the linker then drops.
5. **One slot per unit, under `target/` for packages.** Size stays bounded with no eviction policy, and `rm -rf target` clears it as people expect. Lone files and tests use the cache root, as the C objects do.
6. **`LUGHA_JOBS` as a variable, not a flag.** It's a machine's setting, not a build's, like `LUGHA_WORKERS`. It doesn't change the output, so it stays out of the fingerprint.

## TESTS

- [ ] `src/codegen/units.rs`:
  - bodies go to their module's unit;
  - an instance reached from two modules goes to both, and one reached only through another instance follows it;
  - units come out in name order.
- [ ] `tests/codegen_units.rs` (new), each a two- or three-module program built at `-O0` and run:
  - [ ] a type pattern across units: a value made in one module, matched with `is T` in another;
  - [ ] a constant defined in one module, read in another;
  - [ ] a generic instantiated the same way in two modules links once and runs;
  - [ ] an interface value made in one module, its method called in another;
  - [ ] a task spawned in one module runs a function of another;
  - [ ] a `--shared` library of two modules exports only its C entries (`nm`);
  - [ ] a second build reuses every unit (`LUGHA_TIME=1` reads `0 of N units`);
  - [ ] after editing one module, one unit recompiles;
  - [ ] a corrupt cached object (truncated) is rebuilt, not linked;
  - [ ] an unwritable slot still builds;
  - [ ] `LUGHA_JOBS=1` builds the same program; `LUGHA_JOBS=0` and `LUGHA_JOBS=x` are ignored;
  - [ ] `-O2` still makes one module (one `machine code` unit).
- [ ] `tests/windows.rs`, `tests/wasm.rs`, `tests/arm.rs`: a two-module program with a type pattern across modules builds, and runs where that file already runs its cases.
- [ ] `tests/mir_build.rs`: unchanged, now building every suite case through units at `-O0`: stdout, exit codes, panic places and objects left live must all match.
- [ ] `tests/mir_build.rs` `a_program_deriving_debug_emits_the_same_ir_every_build`: still passes (`--emit=ir` is one module).

## ACCEPTANCE

- [ ] On the 37,000-line package above, with an optimised `lughac` on the same 4-core machine:
  - a first `-O0` build at most 5.5 s;
  - a rebuild after a one-line edit to one module at most 2.5 s;
  - `-O2` within 5% of 57.5 s;
  - peak memory at most 0.8 GB.
- [ ] Every suite program builds and runs as before at `-O0` and `-O2` (`tests/mir_build.rs`, `--test programs`), and the platform suites pass on CI.
- [ ] `bench/run.py` at `-O2`: no benchmark slower than before beyond noise.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row 399 and its changes list, CHANGELOG, the skill's build-timings section (units, `LUGHA_JOBS`) and CLAUDE.md updated.
