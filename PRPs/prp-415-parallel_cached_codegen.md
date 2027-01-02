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

## SCOPE CHANGE (approved 2027-01-02)

The first version, with the IR as each unit's key, was measured on the same package and machine:

```
                              before    units, IR key    target
first build                   10.95 s       8.9 s         5.5 s
rebuild, nothing changed      10.95 s       4.4 s         2.5 s
peak memory                    0.5 GB      0.23 GB        0.8 GB
```

What's left is building the IR. A rebuild lowers all 126 units just to learn that none changed, and each unit repeats the setup the one module did once (declaring every type, building its `Lowerer`, the passes that rewrite calling conventions): about 10 s of thread time against 2.7 s for one module.

So this PRP now also:
- **keys each unit from the MIR, before lowering it**, so an unchanged unit skips LLVM entirely and its object is reused (see "The key" below);
- **groups the prelude and std modules into a few fixed units**, so a first build pays the per-unit setup fewer times;
- **adds a check mode** that proves the MIR key never reuses a stale object.

The Must NOT item "Skip building a unit's IR" is withdrawn. The targets gain one line: **a rebuild with nothing changed at most 1.5 s.**

**Built differently from the first plan**, found while building:
- **All C entries** (`main`, the test entry, exports) are built in the main module's unit, not in their declaring module's unit. They reach bodies anywhere, and building them in one place keeps their wrappers out of every other unit.
- **A `--shared` library is built as one module at every level.** `ld` reads `@` in a hidden symbol's name (`Square.area@Shape`) as a symbol version when it writes a library's export table, and the library's own functions never cross its boundary anyway.
- **Copies are `weak_odr`, not `linkonce_odr`:** a unit may copy a body only another unit calls, and `linkonce_odr` would let LLVM drop it.
- **A plain function's owning instance (`f.$own`) lives in the function's unit**, not copied, so editing a function that takes ownership rebuilds one unit.
- **Identity globals** are `lugha_type_<T>`, `lugha_held_kind.<T>` and the derived interface tables `lugha_vt_C.R.T`; the root interface tables live in the main unit and are declared elsewhere.
- **Two builds at once** may share a unit folder, so a reused object is hard-linked (or copied) into the build's own folder before linking; kept objects are only ever installed whole by a rename.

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

**The key.** Each unit's key is taken from the MIR before the unit is lowered. If the unit's slot holds an object made under the same key, the unit is not lowered at all. The key is a 128-bit hash of three parts:

1. **Settings:** lughac's identity, the target, `--cpu`, the instruments, the unit's name, whether it is the main unit, whether comdats are on.
2. **The program-wide part**, computed once per build, for what codegen reads outside any one body:
   - every struct's and enum's layout (codegen's own tables, sorted by name);
   - the MIR's dispatch tables;
   - the constants' names and types;
   - the types an interface value may hold (`Types::shown`) and the methods taken by pointer (`Types::pointed`);
   - the extern C declarations.

   A change to any of these (a new field, a new variant, a new interface impl) rebuilds every unit. Such edits are rarer than edits to function bodies.
3. **The unit's own part:**
   - for every body the unit defines, its home bodies and each copied body it reaches through other copies, the body's full MIR in its `Debug` form, and its symbol. The `Debug` form holds every field, so no part of a body can change unseen. It includes spans, which are offsets within one file and become panic places, so an edit above a function rebuilds its unit, as it must;
   - for every body those call or take as a value that another unit defines, its symbol and its signature: parameter and result types, `mut` and owned parameters, the environment's fields.

   **The main unit's part is the whole program's MIR**, since its interface tables, constants' initialiser and C entries reach everything. An edit therefore rebuilds its own unit and the main one.

**The check mode.** With `LUGHA_UNITS_CHECK=1`, a unit whose MIR key finds a kept object is lowered anyway. Its IR hash is compared with the IR hash recorded in the slot's file name when the object was made; a mismatch stops the build with an internal error (exit 2) naming the unit. Every test in `tests/codegen_units.rs` runs with it on, over edits of each kind the key has to see. This is how a missing input is found: as a failed test, not as a program running old code.

**Grouping.** The prelude and the std modules go into a fixed number of units, each module to the unit its name hashes to. The grouping never depends on `LUGHA_JOBS` or on which modules a program loads, so a module's unit is the same from build to build. The number of groups is chosen by measuring the first build (8 is the starting guess). A program's own modules stay one unit each.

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
3. **The MIR as the key, with the IR checked in tests.** The IR key was exact but left every unit's IR building on every rebuild (4.4 s of the measured rebuild). The MIR key skips that. It is checked against the IR key by `LUGHA_UNITS_CHECK=1` in the tests, so a missing input fails a test rather than running stale code.
4. **Instances copied into each unit as `linkonce_odr`**, not placed in the generic's home unit. This keeps a unit's object stable when an unrelated module starts using the same instance. The cost is some duplicated work across units, which the linker then drops.
5. **One slot per unit, under `target/` for packages.** Size stays bounded with no eviction policy, and `rm -rf target` clears it as people expect. Lone files and tests use the cache root, as the C objects do.
6. **`LUGHA_JOBS` as a variable, not a flag.** It's a machine's setting, not a build's, like `LUGHA_WORKERS`. It doesn't change the output, so it stays out of the fingerprint.
7. **A program-wide part in the key.** Tracking exactly which layouts and tables each unit reads would let a new struct field rebuild only the units using it, but every input missed is a stale object. Hashing them for the whole program is safe by construction; such edits then rebuild everything, as today.
8. **The main unit keyed on the whole program.** Its tables and entries reach every body. Narrowing its key is possible later; until then an edit rebuilds two units: its own and the main one.
9. **`LUGHA_UNITS_CHECK` as a variable.** It's for lughac's tests and for anyone reporting a suspected stale build, so it goes in CLAUDE.md's commands and the skill's build-timings section, not in `--help`.
10. **The prelude and std grouped by a hash of the module's name**, into a fixed number of units. A program's own modules are what people edit, so they stay one unit each.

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
  - [ ] `-O2` still makes one module (one `machine code` unit);
  - [ ] with `LUGHA_UNITS_CHECK=1`, each of these edits rebuilds exactly the units it must, and the program prints what a build from scratch prints: a function body in one module; a callee's signature in another module; a struct's field; an enum's variant; a new interface impl; a constant's value; a generic's body used from two modules; a comment above a function (its unit only, for the panic places);
  - [ ] an unchanged rebuild lowers no unit (`LUGHA_TIME=1` shows no `build LLVM IR` line, or one for no units).
- [ ] `src/codegen/units.rs` / the key's module:
  - the key changes with a body's MIR, a callee's signature, each program-wide input and each setting;
  - it doesn't change when an unrelated module's body changes;
  - the prelude and std grouping gives each module the same unit whatever else is loaded.
- [ ] `tests/windows.rs`, `tests/wasm.rs`, `tests/arm.rs`: a two-module program with a type pattern across modules builds, and runs where that file already runs its cases.
- [ ] `tests/mir_build.rs`: unchanged, now building every suite case through units at `-O0`: stdout, exit codes, panic places and objects left live must all match.
- [ ] `tests/mir_build.rs` `a_program_deriving_debug_emits_the_same_ir_every_build`: still passes (`--emit=ir` is one module).

## ACCEPTANCE

- [ ] On the 37,000-line package above, with an optimised `lughac` on the same 4-core machine:
  - a first `-O0` build at most 5.5 s;
  - a rebuild after a one-line edit to one module at most 2.5 s;
  - a rebuild with nothing changed at most 1.5 s;
  - `-O2` within 5% of 57.5 s;
  - peak memory at most 0.8 GB.
- [ ] Every suite program builds and runs as before at `-O0` and `-O2` (`tests/mir_build.rs`, `--test programs`), and the platform suites pass on CI.
- [ ] `bench/run.py` at `-O2`: no benchmark slower than before beyond noise.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row 399 and its changes list, CHANGELOG, the skill's build-timings section (units, `LUGHA_JOBS`, `LUGHA_UNITS_CHECK`) and CLAUDE.md updated.

## RECORD

- **Built in two steps.** First each unit was keyed by its LLVM IR (exact, but every unit was still lowered on every build); measured on the 37,000-line package, that left a rebuild at 4.4 s, so the scope grew (approved 2027-01-02) to key units from the MIR before lowering.
- **Measured** on the same package with an optimised lughac, on this two-core, four-thread laptop:

  ```
                                 before   IR key   MIR key   target
  first build                    10.95 s   8.9 s    8.9 s    5.5 s
  rebuild, nothing changed       10.95 s   4.4 s    1.42 s   1.5 s
  rebuild, edit in a library     10.95 s   ~4.5 s   1.46-1.90 s (1 unit)   2.5 s
  rebuild, edit in main          10.95 s   ~4.5 s   1.88 s (1 unit)   2.5 s
  peak memory                    0.5 GB    0.23 GB  0.23 GB  0.8 GB
  ```

  **The first build misses its target.** One thread's work is about 18 s across the 118 units (each repeats setup the single module did once), and this machine has two cores. Its target assumed four real ones. TODO.md has the next steps.
- **What the key needed, found by building it:**
  - **Source offsets were global.** Each file's spans sat right after the previous file's, and the prelude after the last, so adding a line anywhere moved every later body's offsets. Each file, manifest and lock file now starts at a whole MiB (`modules::next_base`), in its own commit.
  - **A file's line breaks are in each of its bodies' keys**, since an edit that keeps a file's length can still move its lines. So any edit to a file rebuilds that file's unit, a comment too. Bodies named `$kind.<name>` (`$const.geo.SIDES`, `$ref.geo.area`) take their file from the name after the prefix.
  - **The checker's tables hold spans and hash sets.** The program-wide part strips spans from their text and sorts sets; `Checked::used` is a list in no fixed order, so it is sorted too.
  - **What a unit depends on is recorded, not worked out from the MIR:** the bodies its finished module defines and declares, kept beside its object in a `.deps` file. A unit can only come to need another body through a change to one of its own or to the program-wide part, both in its key. The main unit needs no special case this way; keying it on the whole program (call 8) was dropped.
- **Checked.** `LUGHA_UNITS_CHECK=1` on every build in `tests/unit_keys.rs` (ten edits of each kind) and `tests/codegen_units.rs`, and by hand over edits to the package above: no reused unit's IR ever differed from its kept object's.
- **Calls that changed in building:** call 8 (the main unit keyed on the whole program) is replaced by the recorded dependencies above; call 10's groups are 8, not measured further, since the prelude and std are 8 of the 126 modules here.
- **Not done:** the two-module tests for `tests/windows.rs`, `wasm.rs` and `arm.rs`. CI's Windows and 32-bit ARM suites build every program case through units, which covers linking there; wasm builds are `--shared` only, so always one module.
- **Also fixed on the branch:** two builds at once sharing a unit folder could delete each other's objects before linking (found by macOS CI); a reused object is now hard-linked into the build's own folder first.
- **Local:** `cargo test --lib` 1,830 passed; `codegen_units`, `unit_keys` and `stage_timer` passed; fmt and clippy clean.

