## FEATURE: the prelude's and std's functions internal in `--via=mir` builds, as in the default build, so LLVM can inline them.

This becomes milestone 394.

## OBJECTIVE
`wordfreq` from the MIR ran 13% slower than in the default build (0.595 s against 0.525 s), even with arrays owned once per loop. Timing its stages one at a time found the gap in `string.split`: 0.18 s against 0.13 s on about 14 MB of text. `split`'s inner loop calls the prelude's `str_at` at every byte.

- **The default build** gives the prelude's and std's functions internal linkage (`src/codegen/instances.rs`, `linkage`). Only the program's module calls them, so LLVM may inline them, and it drops those left unused.
- **The MIR's build** declares every function external, except in a shared library. So `str_at` stays a call at every byte, and every prelude function reached stays in the binary.

**Measured before writing,** with a one-line patch (reverted):
- **`split`, timed alone:** 0.31 s from the MIR, against 0.31 s in the default build (0.35 s from the MIR before).
- **`wordfreq` as a whole:** 0.50 s in both builds, best of 9. The machine was busy then (load 3), so the benchmark tables below are only roughly comparable.
- **All seven benchmarks** (`bench/run.py --lang lugha,lugha-mir --runs 7`, load about 1.3 to 2.6, fastest run):

  | benchmark | default | MIR |
  |---|---|---|
  | `binarytrees` | 1.016 s | 0.903 s |
  | `chanping` | 0.428 s | 0.436 s |
  | `fannkuch` | 0.256 s | 0.247 s |
  | `fib` | 0.670 s | 0.743 s |
  | `mandelbrot` | 0.375 s | 0.400 s |
  | `nbody` | 0.764 s | 0.684 s |
  | `wordfreq` | 0.509 s | 0.571 s |

  `fib` and `mandelbrot` don't call the prelude in their hot loops. Their earlier quiet runs had the MIR level or ahead, so the variation is the machine's.
- **Sizes shrink,** since unused prelude functions are dropped:

  | program | default | MIR before | MIR after |
  |---|---|---|---|
  | `replace_empty` (the biggest gap in the suite) | 212,640 B | 227,752 B | 212,592 B |
  | `wordfreq` | 248,712 B | 246,200 B | 240,352 B |
  | `many_inserts` | 240,272 B | 241,704 B | 236,072 B |

- **The compiled sweep:** 495 of 495 programs match. One unit test needs its expected text updated: the real console's `println` is now `define internal void`.

## CONTEXT
- **Read first:**
  - `src/codegen/instances.rs` (`linkage`, using `check::lazy_key`: a key under `$prelude.` or `std.`);
  - `src/codegen/from_mir/mod.rs` (`declare`).
- **Changes:**
  - **`declare`:** a body is internal when the build is a library (as now), or when its key is the prelude's or std's (`check::lazy_key`).
  - **The comment** says why.
  - **The test** `printing_calls_through_the_console_whose_real_one_calls_the_runtime` updated to the new text.
- **Spec:** no language change. The spec gets a §11 row 394, a "Changes" line, and its `--via` row's milestones become 369–394.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none. Symbols a program exports (`extern fun … { … }`) and its own functions keep their linkage.

## REQUIREMENTS

### Must Do
- In `--via=mir` builds, the prelude's and std's function bodies have internal linkage, as in the default build.
- The program's own functions stay external, as in the default build.
- A library still makes all its own functions internal.
- Programs behave exactly as before.

### Must NOT Do
- No change to codegen, the MIR, the runtime or the default build.
- No new crate, `unsafe` or E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **The same rule as the default build** (`lazy_key`), rather than making every function internal. The program's own staying external matches the default build, which keeps them for debuggers and profilers. Changing that is a question for both builds.
  2. **No new benchmark gate.** The acceptance below checks the measured gap by hand, as PRP-409 did.

## TESTS
- [ ] `codegen/from_mir` unit test:
  - a prelude function (`$prelude/str_at`) is `define internal`;
  - the program's own function is `define` without `internal`;
  - in a `--shared` build, the program's own are internal too (as now).
- [ ] The console test's expected text updated.

## ACCEPTANCE
- [ ] The compiled sweep: 495 of 495 match.
- [ ] These pass:
  - `cargo test --lib codegen::`;
  - `--test mir_build --test mir_build_c --test mir_build_system --test mir_build_exports --test emit_mir`;
  - `cargo fmt --check` and clippy are clean.
- [ ] Checked by hand on a quiet machine: `wordfreq` from the MIR within 5% of the default build.
- [ ] Records updated:
  - the spec's §11 row 394, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO (`wordfreq` comes off the list);
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- `popover_depth`'s extra allocations;
- arrays inside arrays owned once per loop;
- a `Ref`'s debug form read in place;
- calling the real console directly.
