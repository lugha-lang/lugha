## FEATURE: Every build compiles from the MIR by default; the old route stays behind `--via=ast` for one release (milestone 396)

## OBJECTIVE

Someone writing Lugha notices nothing: every command that builds a program builds it from the MIR. That covers `lughac build`, `run` and `test`, a package's build into `target/`, `--shared`, `--jni`, and every target. The output, exit codes, panics and leak counts are the ones the default build gives today.

```
$ lughac run hello.la                 # compiled from the MIR
hello
$ lughac run --via=ast hello.la       # the old route, kept as a fallback for one release
hello
$ lughac build --help
  --via <ROUTE>  what the program is compiled from [default: mir] [possible values: mir, ast]
```

If the MIR can't compile a program, lughac stops with exit 2 and an internal error, and it names `--via=ast` as the way around it:

```
error: internal: not compiled from the MIR yet: <what>
  = note: this is a bug in lughac; `--via=ast` builds the program the old way meanwhile
```

## CONTEXT

- **Decisions.** Decision 248 says "making the MIR the default route [is] a decision of its own once it covers what codegen does and is measured against it". This PRP is that decision. On approval it becomes decision 249, and 248's "Not now" points to it. Decision 247 (the MIR beside codegen) and decision 14 (codegen reads the checker's table) still hold. No open decision blocks this.
- **The user's call (2026-12-31):** flip the default and keep the old route behind `--via=ast` for one release. Nightly CI keeps comparing the two routes. Deleting the old route is a later PRP, once a release has shipped on the MIR with no regressions.
- **Where things stand.** Every suite program lowers to the MIR. `tests/mir_build.rs` builds all of them through `--via=mir` and compares each with the default build: stdout, stderr, exit code, objects still live and array copies. It passes on Linux, the Mac and Windows. Measured against the default build (milestones 393–394), the MIR's builds were level in binary size, peak memory and time across the suite and on `bench/run.py --lang lugha,lugha-mir`.
- **What only the old route does today:**
  - `lughac test` always builds through the old route: only `build` and `run` take `--via` (`src/driver/cli.rs`, `Options::instruments`).
  - A package's build into `target/` refuses `--via=mir` (`MIR_IN_PACKAGE`, `src/driver/mod.rs`).
  - `--via=mir` is refused with `--emit=tokens|ast|mir` (`src/driver/mod.rs`).
  - The cross-target suites never build through the MIR. Those are ARM64 and 32-bit ARM under qemu, musl, Windows under wine and on its own runners, Android's emulator, WebAssembly and JNI, plus the Mac's suite job.
- **Files read first:**
  - `src/driver/mod.rs`, `cli.rs`, `cli_values.rs` (`Via`), `pipeline.rs` (`ir`, `mir_program`, `mir_gap`), `freshness.rs` (the package fingerprint) and the test runner's build;
  - `src/codegen/from_mir/`;
  - `tests/mir_build*.rs`, `tests/support/runner/`;
  - `.github/workflows/ci.yml`;
  - `bench/run.py`.
- **Spec:**
  - section 9, the `build`, `run` and `test` rows and the `--via` and `--emit` rows;
  - §11, a new row 396;
  - "Changes since v17".
  - The language itself doesn't change.
- **CLAUDE.md** changes:
  - architecture rule 1 ("only `--via=mir` builds read `mir/`");
  - the `--via` line in COMMANDS.

## REQUIREMENTS

The work goes in five steps, 0 to 4. Each step merges on its own once its branch CI is green, in this order. Step 4 changes the default only once steps 0–3 hold.

### Must Do

**Step 0. The MIR compiles test programs.** Found starting step 1 (2026-12-31): the MIR's roots are `main` and a library's exports only (`src/mir/lower_roots.rs`), and the compiled route has no test entry (codegen's `c_test_main`, `src/codegen/test_main.rs`). So no `lughac test` program can be built from the MIR yet.
- When the checker lists tests (`checked.tests`), the MIR's roots are the tests in that order, not `main`. Each test's capabilities are made as `main`'s are (`root_needs`).
- `codegen/from_mir/` gets a test entry that calls the MIR's bodies, as `c_exports_calling` does for exports. It shares codegen's `c_test_main` logic (`lugha_rt_test_is`, integration tests, virtual time), so the two routes can't drift apart.
- Tests: `tests/test_runner.rs`'s programs (its `@test` cases, plain, integration, panicking, on virtual time) and `tests/programs/tooling/lughac_test/` run by both routes, with the same results and output.

**Step 1. Every build command takes `--via`.**
- `lughac test` takes `--via=mir|ast` and builds each test program by that route.
- A package's build into `target/` takes `--via`. `MIR_IN_PACKAGE` goes. The route is one of the fingerprint's inputs, so switching routes rebuilds instead of reusing the other route's output.
- `--via` no longer refuses `--emit=tokens|ast|mir`: those print the same either way, so the flag has no effect on them. `--emit=ir` prints the IR of the route chosen, as it does now.
- `--shared`, `--jni` and every `--target` build through `--via=mir` as they do through the old route.

**Step 2. Measure, and write down where the MIR's builds stand.**
- Benchmarks: `bench/run.py --lang lugha,lugha-mir --runs 5` at `-O2`. Gate: no benchmark more than 5% slower through the MIR, beyond the run-to-run spread.
- Build time: the whole suite built at `-O0` and at `-O2` by each route, timed. Gate: the MIR route no more than 10% slower in total.
- Peak memory and binary size per suite program: a script prints the MIR route's figure against the old one's. Gate: within 10% for each program, or listed below as an exception the user accepts.
- The figures go in `bench/RESULTS.md` and in the PRP's record, with each gate's verdict.

**Step 3. Every CI job passes with the MIR as the default.**
- On a branch, flip the default (step 4's code change) and start the full CI by hand: DEEP, the Mac and Windows "lughac" jobs and every cross-target job. Every job must be green, with no case added to a `known.txt` list.
- A job that fails is fixed on its own branch first, through `--via=mir`, then the run is repeated.
- The first run (52952954546) found these, each fixed on its own branch before the run is repeated:
  1. lughac overflows its stack compiling the HTTP example (`skill/examples/notes-api.la`), likely behind the `http`, `tls`, `http_stream` and skill-example failures.
  2. `debug(...)` in a dependency still prints at `-O2`.
  3. The copy report names `main.la:1:1` for every write: the MIR drops the write's place.
  4. ~~Ctrl-C~~: not a bug; the tests wait for a flushed line, which the flush fix gives.
  5. ~~The owner and poisoned-cycle checks~~: not bugs; they saw only `strings_and_arrays`' count.
  6. ~~`?` boxing~~: not a bug; the test looked for the old route's block name.
  7. `console.flush()` did nothing; a scope body's unread receiver closed its channel early. Both fixed.
  8. Symbol names break the spec's scheme (section 9): a method's `.` becomes `/` (`Stack<string>/tag<f64>`), the owning instance is `/push/$own`, a closure is `lugha_fn_main/0` (not `lugha_closure_`), and `lugha_mir_receive_` is a prefix the spec doesn't have. Fix: each MIR body records its function key and type arguments, and from_mir names it with codegen's own `symbol_of`, one rule for both routes. Behind the `modules`, `lazy_std`, `ordering` and `json` failures.
  9. `include_bytes` builds its bytes into a new array at run time, not the one immortal read-only constant: lowered to that constant.
  - Test-side fixes: the runner passes `--via` to `lughac check` (on the flip branch); the `?` test checks its property in either route's IR; `runtime/cycles/strings_and_arrays` prints a string, not a string array's debug form, whose objects the routes count differently.

**Step 4. The flip.**
- `Via`'s default becomes `Mir`, in `build`, `run` and `test`.
- `--via=ast` stays and is documented as the old route, kept for one release.
- A gap at the default route is an internal error with exit 2, adding the note that names `--via=ast`. It never falls back silently.
- `tests/mir_build.rs` keeps building every suite program both ways and comparing them. Its "default" side becomes `--via=ast`, explicitly.
- Every other suite (`--test programs`, `leaks`, `codegen`, the cross-target suites, `spec`, `explain`, `skill`) now runs through the MIR, because it is the default.
- The nightly run adds one job that runs `--test programs` and `leaks` with `--via=ast` on Linux, so the old route stays green while it ships.

### Must NOT Do

- **Delete or change the old route.** Its codegen output stays byte-for-byte the same under `--via=ast`. Deleting it is a later PRP.
- **Fall back to the old route automatically** when the MIR has a gap. A program built one way or the other without anyone being told would hide bugs.
- **Mix the routes inside one program**, as decision 248 rules out.
- **Change the language, the MIR's form, `--emit=mir`'s printout or the interpreter.**
- **Add a crate,** or an environment variable that picks the route. Instruments are environment variables; the route is a choice on the command line.

## DESIGN

- **Calls I made, for review:**
  1. **Five steps, each merged on its own.** Steps 0–2 change nothing for the default build. Step 3 proves every CI job before step 4 changes the default, so the change that flips it is small and easy to revert.
  2. **The gates.** No benchmark more than 5% slower, the suite's build time within 10%, and each program's memory and size within 10%. That's level within measuring noise, as milestones 393–394 found, with room for one-off spikes. Exceptions are listed, not hidden.
  3. **Known exception, proposed for acceptance:** `ref_cycles.la` peaks at 11.3 MB through the MIR against 8.9 MB (+27%). A `Ref`'s debug form copies its contents out, and only when a cycle is printed. It stays in TODO.md. The other open MIR speed items (arrays inside arrays owned once per loop, calling the real `Console` directly, handing iterators over) aren't gates unless step 2's numbers make them one. If they do, I stop and update this PRP.
  4. **A gap is an internal error, exit 2,** with a note naming `--via=ast`. Exit 2 is already lughac's code for its own failures, and every suite program lowers, so a gap means a bug in lughac.
  5. **No environment variable for the route.** `--via` is on every build command after step 1. Tests that need the old route pass `--via=ast`.
  6. **The route goes into a package's fingerprint**, so `target/debug/<name>` is never one route's output reused for the other.
  7. **`--emit=tokens|ast|mir` accept either route.** They print the same thing either way, and refusing them would break `lughac build --emit=ast` once the MIR is the default.
- **Diagnostics:** no new E-codes. The gap message is lughac's internal error, as it is under `--via=mir` today, with one added note.
- **Security:** nothing here changes how lughac starts programs, runs `git`, `cc` or `pkg-config`, or what lockdown allows. The route changes only which code generator writes the LLVM IR. No `unsafe`.
- **Size:** `src/driver/mod.rs` and `cli.rs` gain a few lines. If either passes 500 lines, I propose a split first.

## TESTS

- [x] `tests/cli.rs`: `--via`'s help lists `mir` as the default; `--via=ast` and `--via=mir` are both accepted by `build`, `run` and `test`; a bad value exits 2.
- [x] `tests/test_runner.rs`: a package's `@test` functions pass through `--via=mir` and through `--via=ast`; a failing test fails the same way by both routes.
- [x] `tests/target_dir.rs`: a package builds into `target/debug/<name>` through `--via=mir`; built again by the same route it is reused; switching routes rebuilds it.
- [x] `--emit=ast` and `--emit=mir` accept `--via` (a `tests/mir.rs` case).
- [x] A gap at the default route prints the internal error with the `--via=ast` note, exit 2 (`tests/mir_build_located.rs` or the driver's gap unit test, with a made-up gap as now).
- [x] `tests/mir_build.rs` compares against `--via=ast` explicitly once the default flips.
- [x] Step 3's full CI run, every job green, run id recorded.
- [x] Step 2's measurements, recorded in `bench/RESULTS.md` with each gate's verdict.

## ACCEPTANCE

- [x] `lughac build`, `run` and `test`, a package's build, `--shared`, `--jni` and every `--target` compile from the MIR by default, and from the old route with `--via=ast`.
- [x] Every CI job, DEEP and the Mac and Windows "lughac" jobs included, is green with the MIR as the default. The nightly `--via=ast` job is green too.
- [x] Step 2's gates hold, or each miss is listed as an exception the user accepted.
- [x] The old route's output under `--via=ast` is unchanged.
- [x] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] Records updated:
  - the spec (section 9's rows, §11 row 396, "Changes since v17");
  - DECISIONS.md (decision 249, and 248's "Not now");
  - CHANGELOG ("Changed": builds compile from the MIR; `--via=ast` for the old route);
  - the skill (the `--via` line; `milestone: "396"`);
  - CLAUDE.md (architecture rule 1, the `--via` command line);
  - TODO.md (the old route's removal, a release after this ships).

## RECORD

- **Step 0** (2026-12-31): the MIR compiles test programs; merged.
- **Step 2** (2026-12-31): measured at commit 012f11e (`bench/RESULTS.md`). Benchmarks: worst `nbody` +3.7% (gate 5%). Suite build time: -13.4% at `-O0`, -21.9% at `-O2` (gate +10%). Binary size: none over. Peak memory: `types/weak_refs/collected` +13% (the cycle collector's timing), accepted by the user as the one exception.
- **Step 1** (2026-12-31): `--via=mir` builds packages and passes `--emit` through; full run 52952721271 green; merged.
- **Step 3** (2027-01-01): the first full run (52952954546) found items 1–9; each real one fixed on its own branch and merged. With them, the push run 52993736996 and the full manual run 52998605222 (DEEP, the Mac and Windows "lughac" jobs, every cross target, the nightly `--via=ast` job) were green, with no case added to a `known.txt`.
- **Step 4** (2027-01-01): the default flipped; records written.
