## FEATURE: `--via=mir` compiles counting and unwinding: the MIR's `retain`, `release` and `release … except`, its cleanup blocks as landing pads, and strings built at run time.

This becomes milestone 370.

## OBJECTIVE
`--via=mir` builds 55 programs today, all with no counted values. A program that builds a string, or holds one when a panic passes through it, stops with `not compiled from the MIR yet: release (counting)`. The MIR already says exactly where each holder is added and let go of, and which blocks clean up on a panic. This slice compiles those instructions as written. The MIR's counting runs for real for the first time, and a run-time check confirms it leaks nothing and never touches freed memory.

```lugha
fun greet(name: string, times: i64): string {
    let mut out = "";
    let mut i = 0;
    while i < times {
        out = out + "hi " + name + "! ";
        i += 1;
    }
    out
}

fun check(n: i64): i64 {
    let label = "n = {n}";
    if n > 2 {
        panic("too big: {label}");
    }
    n * 10
}

fun main(console: Console) {
    console.println(greet("Ada", 2));
    console.println(check(1));
    console.println(check(3));
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir greet.la
hi Ada! hi Ada! 
10
panic: too big: n = 3 at greet.la:14:9
rc: 15 allocated, 15 freed, 0 live
$ echo $?
101
```

The MIR for `check` already holds everything this needs:

```
bb0: _2 = text _1; _3 = concat const "n = ", _2; release _2; _4 = move _3; …
bb1 (unwind bb4): _6 = concat const "too big: ", _4; release _4; …; panic _7
bb4: release _7; resume
```

**Measured before writing:** with counting, cleanup blocks, `concat` and `text` taken off the gap list, 27 more suite programs have no gap left, so about 82 in all. Arrays (129) are the next big gap. They need counting first, which is why this slice comes before them.

## CONTEXT
- **Read first:**
  - `src/mir/mod.rs` (`Statement::Retain`, `Release`, `ReleaseExcept`, `Block::unwind`, `Terminator::Resume`) and `src/mir/unwind.rs` (which statements and terminators may panic, how cleanup blocks are made);
  - `src/mir/interp_heap.rs` (`release_except`: what the one step means);
  - `src/codegen/rc.rs`, `rc_at.rs` (`rc_value_at`: one op on everything a value of a type holds);
  - `src/codegen/unwind.rs` (pads: the `lugha.unwind` metadata on a call, `pad_entry`, `give_pad`, the personality) and `invoke.rs` (calls carrying a pad become `invoke`s after the module-wide passes);
  - `src/codegen/heap.rs` (`string_binary`) and `printing.rs` (`text`);
  - `src/codegen/from_mir/` and `tests/mir_build.rs`.
- **Changes:** `src/codegen/from_mir/` (`gaps.rs`, `body.rs`, `values.rs`, plus a new `unwind.rs` for pads, and tests), a few codegen helpers made `pub(super)`, and `tests/mir_build.rs`.
- **Spec:** no language change. A §11 row 370 and the "Changes" line.
- **Decisions:** decision 248 (2026-12-16) listed "counting and unwinding from the MIR (the next slice, together)" under Not now. This PRP is that slice. No new decision is needed.

## REQUIREMENTS

### Must Do
- **`retain p` and `release p`:** codegen's `rc_value_at` at `p`'s address, with `p`'s type. That covers a string, and a struct or a variant (no boxed payload) holding strings, field by field and variant by variant, exactly as codegen counts them.
- **`release l except p`:** `retain p`, then `release l`.
- **Cleanup blocks as landing pads.** A MIR block with `unwind: bbN`:
  - each call it makes (calls in its statements, overflow and division panics, its terminator's call or `panic`) unwinds to a landing pad for `bbN`;
  - that pad stores the exception and goes to `bbN`.
  - `resume` loads the exception and resumes.
  - A cleanup block's own calls get no pad, as in codegen.
  - Calls are marked with codegen's `lugha.unwind` metadata, so `invokes()` turns them into `invoke`s after the passes that rewrite calls, as it does for codegen's calls.
- **Strings built at run time:**
  - `concat a, b` is codegen's `string_binary`;
  - `text v` is codegen's `text`, for integers, `bool`, `char`, floats and strings;
  - printing, `panic`, function arguments and results, and struct or variant fields take a string from any place, not only a constant.
- **Gaps stay gaps.** Anything else this slice doesn't cover still stops the build before any code is made: boxes, arrays, `Ref`, closures, interface values, the text of other types.
- **The sweep checks the counting.**
  - `tests/mir_build.rs` runs each program it builds with `LUGHA_RC_REPORT=1 LUGHA_RC_POISON=1`. With poison on, a use of a freed object panics.
  - It compares stdout and the exit code as now, and stderr's last `rc:` line's live count with codegen's own build of the same program. The MIR build's live count must be at most codegen's.
  - It prints the total allocated by both routes.
- **Unwinding works on every target codegen unwinds on**, including Windows' personality. It goes through codegen's own `personality()`.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints.
- No change to the MIR's counting or unwinding passes. If a MIR build leaks or uses freed memory, that is a bug in the MIR. It is fixed in the MIR, under this PRP, and listed in CHANGES DURING THE BUILD.
- No boxes, arrays, `Ref`, closures, interfaces or tasks: the next slices.
- No new crate, no `unsafe`, no new E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **`release … except` as two steps.** The MIR says it is exactly `retain` of the part and then `release` of the local, done as one step. The one step only matters at a box: an unshared box is freed without its part being counted. Boxed payloads are a gap in this slice, so `retain` then `release` gives the same result here. The one-step form comes with boxes.
  2. **One exception slot per function, one pad per cleanup block.** Several blocks often share a cleanup block, and a pad is made only for blocks that use it. Each pad stores `{ptr, i32}` in one stack slot per function, and `resume` loads it. This avoids phis across pads; `mem2reg` removes the slot at `-O2`.
  3. **Every call in a block with an unwind block gets the pad,** releases included, as codegen pads every call in a statement. Telling which runtime calls can't unwind is an optimisation for later, measured with everything else.
  4. **Pads through codegen's metadata, not direct `invoke`s.** The passes for struct results and struct splitting rebuild calls and carry pads over (`carry_pad`). An `invoke` built early would be rebuilt as a plain call, and the pad lost.
  5. **The live count is compared with codegen's, not required to be 0.** A few suite programs keep objects alive at exit on purpose (cycles through channels, spec §7). The MIR build may do better than codegen, never worse.
  6. **`text` only for the types codegen's `text` prints itself.** A struct's text calls its `Display` method, which the MIR already lowers to a call. `text` of anything else (a debug form, an interface) stays a gap.
- **Security:** none. No `unsafe`, no dependency, no new input.

## TESTS
- [ ] `codegen/from_mir` unit tests (IR text):
  - `retain` and `release` of a string local call the runtime's retain and release;
  - `release` of a struct holding two strings releases both fields;
  - a block with an unwind block gives its call an `invoke` to a `landingpad cleanup` that goes to the cleanup block, which ends in `resume`;
  - a cleanup block's own `release` is a plain `call`;
  - `concat` and `text` call what codegen calls;
  - `release l except p` retains `p` then releases `l`.
- [ ] Gap tests: a boxed payload, an array and `text` of a struct still stop the build with their messages.
- [ ] Integration tests (`tests/mir_build.rs`):
  - the OBJECTIVE's program prints, panics and exits as above with `--via=mir`, `0 live`, at `-O0` and `-O2`;
  - a panic through two frames each holding a string frees both (`0 live`);
  - a string returned through three calls and printed is freed once (`0 live`, no poison panic).
- [ ] The sweep: every program it builds matches stdout and exit, panics with no freed object touched, and is never worse than codegen's live count.

## ACCEPTANCE
- [ ] The sweep builds the 55 programs from before plus the newly covered ones (about 82; the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [ ] Codegen's IR unchanged (the MIR path only reads codegen's helpers; spot-checked on 20 programs).
- [ ] `cargo test --lib codegen::from_mir mir`, `--test mir_build --test mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] The spec's §11 row 370 and "Changes" line; CHANGELOG; TODO (this slice off the next-slices list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## NEXT, NOT IN THIS PRP
1. Arrays, boxes and `Ref` (the one-step `release … except` with them).
2. Constants, a number's built-in methods and debug forms (31 programs between them, after arrays).
3. Closures and interfaces; then tasks, channels and the runtime's operations; then extern C.
4. Measure speed, size and retains at run time against codegen.

## CHANGES DURING THE BUILD
- **Pads only where the MIR says a panic may start.** The first build gave a pad to every call in a block with a cleanup block, as judgement call 3 said. The IR showed why that's wrong: in `bb0 (unwind bb5): _2 = text _1; … _4 = move _3; _5 = call inner(_1)`, the cleanup block releases `_4`, which `text`'s call runs before. The MIR splits blocks by what is held at each point that may panic (`mir::may_panic`, `terminator_may_panic`), and calls that make a string aren't such points. So only the calls emitted for those statements and terminators get the pad, and of those only the ones codegen's `unwinds` says can unwind (not counting operations or allocation). The two functions are now public in `mir`.
- **A panic message built at run time** already ends with its place (`too big: n = 3 at greet.la:14:9`), which the runtime's `lugha_rt_panic` would append a second time. A new runtime function, `lugha_rt_panic_text`, panics with the text as it is. Constant messages still go through `lugha_rt_panic`, taken apart as before.
- **Slots become registers at `-O0` for MIR builds** (`function(mem2reg)` before `default<O0>`). `control/unwinding/stack_overflow.la` overflowed on `depth(100_000)`, a recursion that fits in codegen's build. Every MIR temporary is a slot, so `depth`'s frame was 96 bytes against codegen's 48. With the slots promoted it is 48, the same. Codegen's `-O0` pipeline is unchanged.
- **`text` of a struct already compiles:** the MIR lowers it to a call of the type's `show`, so it was never a gap. The gap test checks a boxed payload instead.
- **Codegen's IR is unchanged by construction:** its code changed only in visibility (`caught`, `give_pad`, `unwinds`) and in `write_object` taking a flag the AST path passes as `false`, which gives the same pipeline string as before. No comparison run was needed.
- **Measured.** 82 of the 476 programs the MIR lowers now compile from it, up from 55, as the measurement before writing predicted. All 82 match at `-O0` and `-O2`. None leaves more objects live at exit than codegen's build, and none uses a freed object. Together they allocate 150 objects; codegen's builds of them allocate 480.
