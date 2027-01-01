## FEATURE: The old route is removed: every build compiles from the MIR, and `--via` is gone (milestone 397)

## OBJECTIVE

lughac has one way to build a program: from the MIR. The old route, codegen working straight from the syntax tree, is deleted with its flag. Someone writing Lugha sees one change: `--via` is no longer an option.

```
$ lughac run hello.la
hello
$ lughac run --via=ast hello.la
error: unexpected argument '--via' found
$ echo $?
2
```

A construct the MIR can't compile stays an internal error with exit 2, now with no way around it but a bug report:

```
error: internal: not compiled from the MIR yet: <what>
  = note: this is a bug in lughac; please report it
```

## CONTEXT

- **Decisions.** Decision 249 made the MIR the default and kept the old route "behind `--via=ast` for one release", with deleting it "a later PRP". 0.18.45 shipped the MIR as the default on 2027-01-01, so this PRP is that later step. On approval it becomes decision 250, and 249's "Not now" points to it. Decision 248 rules out mixing the routes in one program; with one route that rule has nothing left to govern.
- **The user's call (2027-01-01):** remove the old route now. It ships in the next release, 0.18.46, the release after the one that made the MIR the default, as TODO planned.
- **Where things stand.**
  - Every CI job runs the suite through the MIR by default, on every system. The old route runs only in the nightly `old-route` job and in tests that name `--via=ast`.
  - Cutting the old route's entry (`codegen::lower::lower`, from `emit_ir_with` and `emit_object_modules`) leaves 118 dead-code warnings in the first pass, and each deletion exposes more. `src/codegen/` is 30,057 lines over 125 files, with `from_mir/` another 4,284. The MIR's codegen reuses the old `Lowerer` for layouts, counting, runtime calls, C's calling rules, tables and unwinding, so a large part of `src/codegen/` stays.
  - About 190 unit tests in 58 codegen files check the old route's IR through `codegen::test_util` (`ir`, `ir_rc`, `ir_raw`, `ir_for`, `test_ir`).
  - Seven integration test files name a route: `cli.rs`, `interface_values.rs`, `includes.rs`, `copy_report.rs`, `mir_build.rs`, `target_dir.rs` and `common/routes.rs`.
- **Also knowing about two routes:** `src/driver/cli.rs` and `cli_values.rs` (`Via`), `pipeline.rs` and `linking.rs` (`costs.mir`), the package fingerprint (the route is one of its inputs), `tests/support/runner/execute.rs` (`LUGHA_SUITE_VIA`), `.github/workflows/ci.yml` (the nightly `old-route` job), `bench/run.py` (`--lang lugha-mir`), `bench/measure/routes.py`, and `bench/README.md`.
- **Spec:**
  - section 9: the `--via` row goes; the `build`, `run` and `test` rows lose the option;
  - §11, a new row 397;
  - "Changes since v17", under **Breaking**.
  - The language itself doesn't change.
- **CLAUDE.md** changes: architecture rule 1 (one route: check → mir → codegen), the layout line, and the `--via` line in COMMANDS.

## REQUIREMENTS

### Must Do

- **`--via` goes** from `build`, `run` and `test`. The `Via` type and `Instruments::mir` go; every build lowers to the MIR and compiles it through `codegen/from_mir/`.
- **The old route's code goes:** `codegen::lower::lower` and everything only it reaches, found by deleting it and then each item the compiler reports as dead, until none are left. What the MIR's codegen uses stays, whatever file it is in.
- **The gap note** no longer names `--via=ast`; it asks for a bug report.
- **Unit tests:** `codegen::test_util` builds through the MIR. Each old-route test checking something the MIR's codegen still does (a layout, a runtime call, counting, C's calling rules) is moved to the MIR's IR, its expected text updated where the MIR spells it differently. A test of deleted code is deleted with it.
- **Integration tests:** the route loops in the seven files go, each keeping its check for the one route. `tests/mir_build.rs` loses its comparison with the old route; its checks that need no second route stay: `-O0` against `-O2`, leaks and use after free under `LUGHA_RC_POISON`, the places panics name, `--emit=ir`. `tests/common/routes.rs` goes.
- **CI:** the nightly `old-route` job goes, and the runner's `LUGHA_SUITE_VIA`.
- **Bench:** `bench/run.py`'s `lugha-mir` language and `bench/measure/routes.py` go; `bench/README.md` says so; `bench/RESULTS.md` keeps its history.
- **Package builds:** the route leaves the fingerprint. A package built by 0.18.45 builds once again, as any fingerprint change does.
- **Simulated call costs count down without tasks** (added mid-way, approved 2027-01-01). Found while moving the old route's unit tests: `LUGHA_CALL_COSTS=1` (the bench's `lugha-calls` column) did nothing in a program without tasks or boxes, since the MIR places its `tick` points only where tasks run or the cycle collector looks, and MIR lowering never saw the instrument. This was already so on 0.18.45, whose default was the MIR. `mir::lower` takes `counts_calls`: with it, every function entry and loop head ticks, as in a program that spawns; the build passes the instrument, the interpreter and `--emit=mir` pass `false`.

### Must NOT Do

- **Change what a program does.** Output, exit codes, panics, leak counts and copy reports stay as 0.18.45's default build gives them.
- **Change the MIR's form, `--emit=mir`, the interpreter or `--emit=tokens|ast|ir`** (beyond the `tick`s a build simulating call costs places).
- **Move or rename `codegen/from_mir/` or merge it into `codegen/`.** Once the old route is gone that layout could be tidied, but that is a chore of its own; this PRP only deletes.
- **Rewrite kept codegen** beyond what deleting its AST callers forces (a parameter only the old route passed may go).
- **Add a crate.**

## DESIGN

Calls I made (for review):

1. **`--via` is removed, not kept as a no-op `--via=mir`.** A flag with one value says nothing, and 0.18.45's note already told users the old route was going. Scripts passing `--via=mir` get clap's error and exit 2; this is listed under **Breaking**.
2. **Dead code is found by the compiler, not by hand.** Cut the entry, delete what `cargo build` reports dead, repeat until clean. This reaches exactly what only the old route used, whatever file it's in, and can't remove anything the MIR's codegen needs (that would not compile).
3. **Old-route unit tests are moved where they still test kept code, deleted where the code is gone.** The ones that fail after `test_util` switches route show which: one that passes, or needs only the MIR's spelling of the same IR, is kept. The rest are deleted with their code. The suite's programs already cover the behaviour end to end.
4. **`tests/mir_build.rs` keeps what needs no second route.** Its comparisons with the old route go; its own checks stay, renamed to say what they check (for example `-O0` and `-O2` agree).
5. **`codegen/from_mir/` keeps its name for now.** Renaming thousands of lines in the same change as deleting thousands more would make the diff impossible to review. A later chore can fold it in.
6. **One PRP, one branch, several commits:** the driver and flag; the dead code, in passes; the tests; CI, bench and records. Each commit builds and passes its tests.
7. **Call costs reach the MIR through `mir::lower`'s flag, seeding the lowerer's count-down cache** (`counts_down`, which was `makes_cells`), carried to closures' and wrappers' lowerers by `nested()`. A field of its own would push `src/mir/lower.rs` past 500 lines, and the cache already answers the same question.

## TESTS

- Failing first: `lughac run --via=ast` and `--via=mir` exit 2 with clap's "unexpected argument"; the gap note names no `--via` (`tests/cli.rs`, the driver's unit test of the note).
- `cargo test --lib` after `test_util` switches to the MIR, and the moved tests pass.
- The route-looping integration tests pass on one route; `tests/mir_build.rs`'s kept checks pass.
- `cargo build` and `cargo clippy --all-targets -- -D warnings` with no dead code and no `#[allow(dead_code)]` added.
- The full CI run by hand (`gh workflow run CI --ref <branch>`), since this touches the driver and most of codegen: every job green, no case added to a `known.txt`.

## ACCEPTANCE

- [ ] `--via` is gone from `build`, `run` and `test`; the old route's code is gone, with no dead code left and no `#[allow(dead_code)]` added.
- [ ] Every program's output, exit code, leaks and copies are unchanged: the suite passes on every system, and the full CI run is green.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Records updated:
  - the spec (section 9's rows, §11 row 397, "Changes since v17" under Breaking);
  - DECISIONS.md (decision 250, and 249's "Not now");
  - CHANGELOG ("Breaking": `--via` removed; "Changed": one route);
  - the skill (the `--via=ast` row goes; `milestone: "397"`);
  - CLAUDE.md (architecture rule 1, the layout line, the `--via` command line);
  - TODO.md (the old route's removal done; `codegen/from_mir/`'s folding into `codegen/` as a chore);
  - `bench/README.md`.

## RECORD

- **Built** (2027-01-01) on `remove-old-route`, in two commits, not the planned several: the driver, dead-code and test changes depend on each other, so they are one commit, and the records another.
- **Dead code:** about 11,300 lines of `src/codegen/` deleted (89 files touched, 16 deleted whole), found by `cargo build`'s dead-code reports in passes until none were left, then the fields only written; no `#[allow(dead_code)]` added.
- **Unit tests:** with `test_util` on the MIR, 1,815 of codegen's tests passed as they were. Of the 38 that failed, 35 checked the old route's own IR (its block and value names, its sharing choices, its `lugha_debug_*` helpers) and were deleted with that code; the two counting-helper tests moved to a program that shares; the call-cost test showed the gap below.
- **Scope grown (approved):** `LUGHA_CALL_COSTS=1` counted nothing without tasks on the MIR route; `mir::lower` now takes `counts_calls`.
- **Integration tests:** besides the seven files listed, the `mir_build_*` family and the five `test_*` files sharing `common/routes.rs` dropped their second route; `common/run.rs` replaces `routes.rs` with one plain run.
- **Local:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean; `cargo test --lib` 1,818 passed; the touched integration files passed (`mir_build` without its whole-suite test, left to CI).
