## FEATURE: `--via=mir` compiles constants, a number's built-in methods, joining arrays, and a `bool` part passed `mut`.

This becomes milestone 373.

## OBJECTIVE
`--via=mir` builds 163 suite programs. Next in TODO's order are four gaps, all small given what codegen already has:
- a number's built-in methods (28 programs stop there first);
- constants (12);
- joining arrays (`xs + ys`), which the last slice found;
- a `bool` part of a struct or array passed `mut`.

```lugha
const LIMITS: i64[] = [10, 200];
const NAME: string = "meter";

struct Gauge { on: bool, level: u8 }

fun toggle(mut on: bool) { on = !on; }

fun main(console: Console) {
    let mut g = Gauge { on: false, level: 250 };
    toggle(mut g.on);
    console.println("{NAME} {g.on} {LIMITS.debug()}");
    console.println("{g.level.wrapping_add(10)} {g.level.checked_add(10).debug()} {g.level.saturating_add(10)}");
    console.println("{300.truncate<u8>()} {(-5).saturate<u8>()} {2.5.round<i64>()} {(1 as u8).rotate_left(9)}");
    console.println("{0b1011.count_ones()} {(1.5).to_bits()} {(LIMITS + [3]).debug()}");
    console.println(1000.try_into<u8>().debug());
    let big = 300.7;
    console.println(big.round<u8>());
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir nums.la
meter true [10, 200]
4 None 255
44 0 3 2
3 4609434218613702656 [10, 200, 3]
None
panic: conversion out of range at nums.la:1:1
rc: … 0 live
$ echo $?
101
```

The panic's place is `1:1`, as for every operator's panic from the MIR today. That's TODO's panic-place item, not this PRP.

**Measured before writing:** with these four taken off the gap list, 23 more suite programs have no gap left, so about 186 in all. What's next behind them: function values (31), `HashKey` (12, maps), then interfaces (92), scopes (65) and channels (32).

## CONTEXT
- **Read first:**
  - `src/mir/rvalue.rs`: `Rvalue::Number(NumberOp, Ty, operands)`, `NumberOp`, `Conversion`, `Rvalue::Global(key)`;
  - `src/mir/lower_consts.rs`: a constant is a body `$const.<key>`, computed before `main` in the checker's order; a read is `global key`, giving the reader its own holder;
  - `src/mir/interp_numbers.rs` and `interp_eval.rs`: what each does;
  - codegen's `consts.rs` (globals, `lugha_const_init`, frozen values), `int_methods.rs`, `int_checked.rs`, `conversions.rs`, `float_ops.rs`, `cast.rs`, `array.rs`;
  - `src/codegen/from_mir/`.
- **Changes:**
  - `src/codegen/from_mir/`: `gaps.rs`, `mod.rs` (constants), `values.rs`, a new `numbers.rs`, tests;
  - codegen's number helpers: the parts that work on values, not syntax, made `pub(super)` and split from the parts reading the syntax tree, with codegen's output unchanged;
  - `tests/mir_build_counted.rs`.
- **Spec:** no language change. The spec gets a §11 row 373, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Constants:**
  - each `$const.<key>` body is compiled as a function returning the value;
  - a global per constant, filled by `lugha_const_init` in the checker's order and frozen as codegen freezes them, so every task reads it without counting contention;
  - `main`'s entry already calls `lugha_const_init`;
  - `Rvalue::Global(key)` loads the global and gives the reader a holder, as the MIR says. A retain of a frozen object changes nothing, as in codegen.
- **A number's built-in methods**, each through codegen's own code for it:
  - `Convert` (`try_into`, `truncate`, `saturate`, `round`, `floor`, `ceil`);
  - `Wrapping`, `Checked` and `Saturating` with `+`, `-`, `*` (and `checked_div`);
  - `Rotate`, `CountOnes`, `LeadingZeros`, `TrailingZeros`;
  - `ToBits`, `FromBits`;
  - `Float(name, ty)`: `$float.sqrt(x)` and kin, `from_f64`.
  
  A rounding that doesn't fit panics with codegen's message, `conversion out of range`. Its call has a landing pad when the MIR says it may panic.
- **Joining arrays:** `Concat` whose result is an array builds a new array of both arrays' elements, each held once more, as the MIR's interpreter does. The two arrays are read, not consumed, as for strings. Strings keep `lugha_rt_str_concat`.
- **A `bool` part passed `mut`:** the gap goes. Codegen passes the same address, and a 1-bit value loads and stores as the byte a `bool` part is held in. An `Option` of a C handle can't reach this path, because extern C is a gap.
- **The sweep** builds, runs and compares as now, with its counting and copy checks.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints. Splitting a codegen helper keeps its IR byte for byte, which codegen's own unit tests show.
- No change to the MIR. A difference is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **Reuse codegen's number code by splitting it, not copying it.** Codegen's helpers take syntax-tree expressions only to read their operands. Each gets a value-level half the MIR path calls too, so the two routes can't drift apart. Codegen's IR stays the same.
  2. **Join arrays in the MIR path, not through the prelude's `$concat`.** `$concat` is an instance codegen compiles from the syntax tree, and a MIR build has no such instance. The join is a new array, a copy of each array's elements and a retain of each element: a few lines with `new_array`, `count_loop` and the counting the MIR path already has.
  3. **Constants are frozen, as codegen's are.** The MIR's interpreter keeps them counted, but compiled code is shared between tasks, and codegen's freezing is what keeps a constant safe to read on every worker thread.
- **Security:** none. No `unsafe`, no dependency, no new input.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a constant is a global filled by `lugha_const_init`, and a read loads it;
  - `wrapping_add`, `checked_add`, `saturating_mul`, `rotate_left` and `count_ones` use the intrinsics codegen uses;
  - `round<u8>()` panics with `conversion out of range`;
  - `xs + ys` on arrays makes a new array;
  - a `bool` field passed `mut` compiles.
- [x] Integration tests (`tests/mir_build_counted.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 101, `0 live`;
  - a constant array of strings read by many functions: `0 live`, no use after free;
  - `LIMITS + [3]` leaves `LIMITS` unchanged.
- [x] Codegen's own unit tests for the helpers that were split pass unchanged.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 186 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen::`, `mir::`; `--test mir_build --test mir_build_counted --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 373, "Changes" line and `--via` row; CHANGELOG; TODO (this slice off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Codegen's helpers split:** `integer_method` into `integer_values`, `int_checked_method` into `int_checked_values`, `conversion` into `conversion_of`, `float_call` into `float_values`. Each syntax-tree half reads its operands and calls the value half, in the same order as before. Codegen's 243 unit tests pass unchanged.
- **Measured:** 186 programs build, as estimated, all matching. They allocate 5,004,092 objects against codegen's 5,006,699, and copy 67 shared arrays against codegen's 84.
- **A test fixed:** the last slice's `a_mut_parameter_is_the_callers_place` checked its store too loosely (an `||` that always held); it now checks `store i64 %value, ptr %0`.

## NEXT, NOT IN THIS PRP
1. Function values and closures (31 programs); then interfaces (92).
2. Maps' runtime operations (`HashKey` and kin).
3. `Weak`, once the MIR counts it.
4. Scopes, tasks, channels and the runtime's operations; then extern C.
5. Panic places for operators, indexes, repeats and conversions; then measure against codegen.
