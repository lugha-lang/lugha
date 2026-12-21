## FEATURE: arrays owned once per loop in `--via=mir` builds, and a `lugha-mir` column in the benchmarks.

This becomes milestone 393.

## OBJECTIVE
Every suite program now builds from the MIR, so the next step was to measure the MIR's builds against the default build. They are level everywhere except loops that write into arrays. There, the MIR's build tests on every write whether the array is shared (copy-on-write). The default build makes the array unique once, before the loop, and skips the test inside (`src/codegen/hoist.rs`).

**Measured before writing:**
- **The benchmarks** (`bench/run.py`, `-O2`, fastest of 5):

  | benchmark | default | MIR | MIR, with this PRP's patch |
  |---|---|---|---|
  | `nbody` | 0.66 s | 1.03 s | 0.67 s |
  | `fannkuch` | 0.27 s | 0.34 s | 0.26 s |
  | `wordfreq` | 0.51 s | 0.59 s | 0.57 s |
  | `fib`, `binarytrees`, `mandelbrot`, `chanping` | level or faster | | |

  Peak memory is level: `wordfreq` uses 136 MB in the default build and 122 MB in the MIR's.
- **The cause, confirmed:** with the default build's hoisting turned off (a scratch switch, reverted), `nbody` takes 1.01 s and `fannkuch` 0.34 s, the MIR's times.
- **The whole suite** (493 programs that run without a set-up folder or environment variables, `-O2`): sizes are level (116.1 MB against 117.1 MB in all; 0.92× to 1.07× each), and so is peak memory (median 1.00×). Total run time is 3.72 s against 3.55 s; no program over 50 ms is slower beyond noise. The MIR's builds allocate 6,514,284 objects against 6,521,893.
- **With the patch** (reverted): the compiled sweep still matches 495 of 495 programs, the copies made are unchanged (24,463), and `codegen::from_mir` and `mir::` unit tests pass. In `wordfreq`, both builds now hoist 6 arrays and test about the same number of writes.

## CONTEXT
- **Read first:**
  - `src/codegen/hoist.rs` and `hoist_scan.rs`: the default build's rule, on the syntax tree.
  - `src/codegen/cow.rs`: the test itself.
  - `src/codegen/from_mir/places.rs` (`address_for`, `Mode::Write`) and `body.rs` (`define`).
  - `src/mir/reads.rs`: what each statement reads.
- **Changes:**
  - **`src/mir/hoist.rs` (new, about 280 lines):** `hoists(body, is_array) -> Vec<Hoist { before, place, blocks, at }>`.
    - **It finds loops** by their back edges (a successor that dominates its predecessor).
    - **It picks arrays** the loop writes through, reached from a local by fields alone (`bs`, `self.keys`). An array qualifies when nothing in the loop shares it again:
      - it is never copied, counted, moved, lent, replaced or passed whole;
      - neither is any value holding it.

      Its elements may be anything. Its length, `push`, `pop` and `clear` keep it unique.
    - **The loop must be entered from one block,** by a `goto` to its head.
  - **`src/mir/reads.rs`:** `rvalue_operands`, the operands an rvalue reads.
  - **The compiled build** (`from_mir/body.rs`, `places.rs`): at the end of the entering block, each hoisted array is made unique (`hoist.clone`). Inside the loop, writes through it skip the test.
  - **`bench/run.py`:** a `lugha-mir` column (`--via=mir -O2`). Like Python, it runs only when `--lang` names it. The README says how to compare the two builds.
- **Spec:** no language change. The spec gets a §11 row 393, a "Changes" line, and its `--via` row's milestones become 369–393.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none. No C, linking, runtime or `unsafe` change.

## REQUIREMENTS

### Must Do
- In `--via=mir` builds, a loop writing through an array that nothing in it shares tests the array once, before the loop, not at each write.
- Programs behave exactly as before:
  - the same output and copies;
  - nothing extra left live;
  - a write after the loop is still tested.
- `python3 bench/run.py --lang lugha,lugha-mir` compares the two builds.

### Must NOT Do
- No change to the MIR's form, its printer, its interpreter, codegen, the runtime or the default build.
- No new crate, `unsafe` or E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **An analysis the compiled build consults,** rather than a new MIR statement. The interpreter needs nothing: it makes a shared array unique at the first write, which is the same copy, made a little later. So the MIR's form, printer, verifier and passes stay as they are. The MIR still says what is hoisted, in one function that tests can call.
  2. **Loops are found on the control-flow graph,** not the syntax tree. That catches every loop form, those of the prelude's bodies (`Map`'s) included, with one rule.
  3. **Only arrays reached by fields.** The default build also hoists arrays reached through other arrays at a fixed index (`grid[i]` inside a loop over `j`). The benchmarks don't need that, and it waits until a measured program does.
  4. **A hoisted copy reports the place of the loop's first write through the array** (`LUGHA_COPY_REPORT`), as the default build reports its path's.
  5. **`lugha-mir` stays a benchmark column** for the measuring still to come. Like Python, it runs only when named, so the usual tables don't change.
- **Not in this PRP** (measured, and smaller):
  - `wordfreq`'s remaining 10%;
  - `popover_depth`, whose MIR build allocates 1,203 objects against 601;
  - a `Ref`'s debug form copying its contents out.

  TODO keeps them.
- **File sizes:**
  - `hoist.rs`: about 280 lines;
  - `reads.rs`: about 180;
  - `from_mir/body.rs`: 479 now, about 497 after. That is close to the limit, so the hoist emission may go to `places.rs` (244 lines now).

## TESTS
- [ ] `mir::hoist` unit tests:
  - a loop writing `bs[i].x` hoists `bs`;
  - a field path (`self.keys[i] = …`) hoists `self.keys`;
  - nothing is hoisted when the loop copies the array, moves it, lends it whole, replaces it, retains it, or copies its parent struct;
  - an element lent `mut`, `len`, `push` and `pop` don't stop it;
  - a loop entered from two blocks gets nothing.
- [ ] `codegen/from_mir` unit tests:
  - the loop's writes have no `cow.clone` and the entering block has a `hoist.clone`;
  - an array copied in the loop keeps its test.
- [ ] `tests/mir_build.rs`: a loop that shares its array partway, built at `-O0` and `-O2`, matches the default build (output and copies), with nothing left live.
- [ ] `tests/bench.rs` still passes.

## ACCEPTANCE
- [ ] Both sweeps pass: every lowered program compiles from the MIR and matches, and the copies stay level with the default build's.
- [ ] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir --test mir_build_c --test mir_build_system --test comments --test emit_mir --test bench`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] `nbody` and `fannkuch` from the MIR run within 5% of the default build (`bench/run.py --lang lugha,lugha-mir`). This is checked by hand, not in CI.
- [ ] Records updated:
  - the spec's §11 row 393, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record;
  - `bench/README.md`.

## NEXT, NOT IN THIS PRP
- `wordfreq`'s remaining 10%, `popover_depth`'s extra allocations, and a `Ref`'s debug form read in place.
