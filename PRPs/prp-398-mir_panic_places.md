## FEATURE: the MIR's own panics name their places: integer overflow, division by zero, a shift out of range, a conversion out of range, an index out of bounds, a negative array length and a slice out of bounds, in `--via=mir` builds; and the sweep compares every case's stderr.

This becomes milestone 382.

## OBJECTIVE
`--via=mir` builds 472 suite programs that print and exit as the default build does. But a panic the MIR's own code raises says `at file:1:1`, where the default build names the operator, the `[` or the method that panicked. The sweep compares stderr only for the concurrency cases for this reason, and still exempts two of them.

```lugha
fun main(console: Console) {
    let xs = [1, 2, 3];
    let i: i32 = -1;
    console.println(xs[1] + 1);
    console.println(xs[i]);
}
```

```
$ lughac run --via=mir places.la
3
panic: index out of bounds: the length is 3 but the index is -1 at places.la:5:23
```

Today it says `the index is 4294967295 at places.la:1:1`: no place, and a narrow signed index shown unsigned (TODO).

**Measured before writing:** with the sweep comparing every case's stderr, 44 of the 472 cases differ:
- 26 are the MIR's own panics at `1:1` (overflow, division by zero, a shift, a conversion, indexes, a negative length, a slice); this PRP fixes them;
- 1 is the narrow signed index (`collections/bytes_and_indexes/index_panic.la`), fixed too;
- 7 are build warnings (`w01xx.la`), which `lughac` prints while building, not the program: the sweep leaves out a case whose expected stderr is a warning;
- 10 are `@caller_location` panics (`unwrap`, `assert`, a located function's own `panic`), which need the caller's place passed at run time: the next slice. They stay in the sweep's `NO_PLACE` list.

## CONTEXT
- **Read first:**
  - `src/mir/mod.rs` (`Projection::Index`), `src/mir/rvalue.rs` (`Binary`, `Unary`, `Cast`, `Number`, `Repeat`, `Slice`);
  - the lowering of operators, indexes, compound assignment, `[v; n]`, `slice` and the number methods (`src/mir/lower_*.rs`);
  - `src/codegen/from_mir/values.rs`, `numbers.rs`, `places.rs`, `heap.rs`, `text.rs`, which pass `0` today;
  - codegen's offsets: `arith.rs` (the operator's), `places.rs`/`heap.rs` (the `[`), `expr.rs` (a negation's start), `array.rs` (a repeat's start), `methods.rs` (a method's name).
- **Changes:** the MIR's types above get the source offset of what may panic; the lowering fills them in; `from_mir` passes them on; `tests/mir_build.rs` compares every case's stderr.
- **Spec:** no language change. The spec gets a §11 row 382, a "Changes" line, and its `--emit=mir` row unchanged (offsets aren't printed).
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none touched.

## REQUIREMENTS

### Must Do
- **Offsets where a panic starts:** an index projection carries the offset of its `[`; `Binary` (and compound assignment) the operator's; `Unary` negation its expression's start; `Repeat` its expression's start; `Slice` and the number conversions their method name's, each as the default build takes it.
- **`--via=mir` panics name those places:** integer overflow, division by zero, a shift out of range, a conversion out of range, an index out of bounds (in reads, writes, call arguments and compound assignments), a negative array length, and a slice out of bounds.
- **A narrow signed index shows signed:** `the index is -1`, as the default build widens it.
- **The sweep compares every case's stderr,** except a case whose expected stderr is a build warning, and the `@caller_location` cases listed in `NO_PLACE` (each with its reason).
- **The interpreter** runs as now; its panics' messages are unchanged.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, or what `--emit=mir` prints.
- No change to the MIR's behaviour: only offsets are added. No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Offsets on what panics, not on statements.** One MIR statement can hold several things that panic, each written elsewhere: `_11[_4][_14] = add _11[_4][_14], _13` (two `[`s and a `+=`), and call arguments read indexes after other statements (`call f(_3[_4], _5)`). So the offset lives in `Projection::Index(local, at)` and in the panicking rvalues, as codegen's helpers take one per check.
  2. **Offsets are part of a place's equality.** Two places differing only in where they were written are different source expressions. The counting passes compare places made from one expression, which share their offset.
  3. **`--emit=mir` doesn't print offsets,** as it doesn't print a field's index: the printed MIR stays readable and its tests unchanged.
  4. **Places of copies too:** codegen's copy-on-write calls take the write's place for `LUGHA_COPY_REPORT`. The MIR's writes through an index pass their `[`'s offset where it is at hand; the rest keep `0`, as nothing compares that report yet.
  5. **Warnings left out of the comparison:** they come from `lughac` before the program runs, which the sweep's build from the MIR doesn't print.
- **The index's sign:** `from_mir` widens a narrow index by its type's sign, as codegen's `widen_index` does (it zero-extends it today).

## TESTS
- [x] MIR tests: an index, an operator, a compound assignment, a negation, a repeat, a slice and a conversion carry the offsets codegen uses; printing is unchanged.
- [x] `codegen/from_mir` unit tests: an overflow's and an index's panic pass their line and column; an `i32` index is sign-extended.
- [x] Integration tests (`tests/mir_build_places.rs`), at `-O0` and `-O2`: the OBJECTIVE's program; an overflow inside a call argument; a compound assignment through two indexes, each index's panic at its own `[`; a negative length; a slice out of bounds. Each with the default build's stderr.
- [x] The sweep: every case's stderr compared, as above.

## ACCEPTANCE
- [x] The sweep builds 472 programs, all matching on stdout, exit code, counting and stderr (warnings and `NO_PLACE`'s 10 cases aside), at `-O0` and `-O2`.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_places --test mir_build_shields --test mir_build_system --test mir_build_actors --test mir_build_channels --test mir_build_counted --test mir --test comments --test emit_mir` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the default build's IR is unchanged (nothing outside the MIR's paths changed: see below).
- [x] The spec's §11 row 382 and "Changes" line; CHANGELOG; TODO (the panics' places and the signed index off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record.

## CHANGES DURING THE BUILD
- **Measured:** 472 programs build, all matching at `-O0` and `-O2` on stdout, exit code, counting and now stderr, every case's but the build's warnings and `NO_PLACE`'s 10. They allocate 5,995,148 objects against codegen's 6,006,499, and copy 24,433 shared arrays against codegen's 24,465.
- **Loops' own counters and comparisons** (`for` over a range or an array, `for … of mut`, a map's slots, `match` tests, derived methods) carry offset `0`: they can't panic, so they have no place to name.
- **A conversion's place** is the method name's, as for `slice`; `f64.from_bits` never panics and carries `0`.
- **Kept under 500 lines:** `lower_expr.rs` would have passed the limit, so `module_at` moved to `lower.rs`; `lower_methods.rs` names its rvalue builders' type `Make`, as clippy asks.
- **The default build's IR** wasn't diffed: nothing outside `src/mir/` and `src/codegen/from_mir/` changed, and codegen's `widen_index` is used as it is.

## NEXT, NOT IN THIS PRP
- `@caller_location` in the MIR (10 cases; then `NO_PLACE` goes), `Weak` (5 programs), then extern C and `Held`.
