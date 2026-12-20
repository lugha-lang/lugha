## FEATURE: `Weak` references in `--via=mir` builds: `Weak.new(r)`, `w.get()` and a `Weak`'s debug form, counted as the default build counts them; and the MIR's compiled loops give the cycle collector its turns in a program without tasks, as the default build's do.

This becomes milestone 384.

## OBJECTIVE
`--via=mir` builds 472 of the 477 suite programs the MIR lowers. The other 5 use `Weak`, the last construct the MIR lowers but doesn't compile (`not compiled from the MIR yet: a value of type weak reference`, exit 2).

```lugha
fun main(console: Console) {
    let kept = Ref.new("kept");
    let w = Weak.new(kept);
    match w.get() {
        .Some(b) => console.println("{b.get()} {b.is(kept)}"),
        .None => console.println("gone"),
    }
    console.println(w.debug());
    console.println(w.get().is_some());
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir weak.la
kept true
Weak(…)
false
rc: … 0 live
```

**Measured before writing,** with a temporary patch (reverted): all 477 lowered programs compile from the MIR and match the default build on stdout, exit code, counting and stderr. One of the five, `types/weak_refs/collected.la`, matched only after the second part below. Without it, its 3,000 cycles weren't freed before the program asked about them: compiled MIR code without tasks had no scheduling point for the collector to run at. Two tests that used `Weak` as their example of a gap need another example.

## CONTEXT
- **Read first:**
  - `src/codegen/weak.rs` and `runtime/memory/weak.c`: a `Weak` is a pointer to its box's weak cell, a counted one-word object that the box empties when it is freed. In a program that uses `Weak`, every `Ref` box has one more word, for its cell.
  - `src/codegen/cycles.rs` and `lower_setup.rs`: the default build counts down to scheduling points in a program that may make cycle-prone boxes, even without tasks, because the collector runs there.
  - `src/mir/count.rs` (`holds_counts`), `src/mir/lower_tasks.rs` (`tick`), and `src/codegen/from_mir/values.rs`, `types.rs`, `debug.rs`, `gaps.rs`.
- **Changes:**
  - The MIR counts a `Weak`.
  - `from_mir` compiles `WeakNew` and `WeakGet` through codegen's runtime calls, split into value-taking halves so the default build's IR doesn't change.
  - The MIR's `tick` follows the default build's rule.
  - `cycle_prone` and `makes_cells` move from codegen to the checker so the MIR can share them.
- **Spec:** no language change. The spec gets a §11 row 384 and a "Changes" line.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none touched.

## REQUIREMENTS

### Must Do
- **The MIR counts a `Weak`:** `holds_counts` is true for `Weak<T>`, because compiled code's `Weak` holds its cell. Retains and releases of it reach the cell; the box isn't held.
- **`Weak.new(r)` and `w.get()` with `--via=mir`:** both call the runtime as the default build does. `get` gives `Some` box (held for the caller) or `None` once the box is freed, and boxes carry their cell word exactly when the default build's do.
- **A `Weak`'s debug form** is `Weak(…)`.
- **Ticks for the collector:** the MIR places a `tick` where the default build counts down. That covers a program with tasks, as now, and a program that may make a cycle-prone box. In such a program a cycle is freed as early as in the default build, which `Weak` can observe.
- **One rule, shared:** `cycle_prone` and `makes_cells` live in `check` (`check/slots.rs`, beside `indirect_slot`), used by codegen and the MIR alike.
- **The gap tests:** the two tests that used `Weak` as their example of a gap change. The command-line test shows a `--via=mir` build stopped by what the MIR doesn't lower yet, an extern C call (exit 2). The unit test goes, unless a reachable gap is left to show.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, or the checker's behaviour (only the two functions move).
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **The MIR counts a `Weak`,** rather than the MIR's build keeping a cell of its own.
     - Compiled code's `Weak` is a counted cell, so retains and releases must reach it, or every cell leaks.
     - The interpreter's `Weak` (the box's slot and generation) holds nothing countable, so its retains and releases of one change nothing, and its live counts stay as they are.
     - The alternative, an uncounted `Weak` with cells kept elsewhere, would need a runtime change.
  2. **Ticks follow the default build's rule,** not only "uses tasks".
     - The collector runs only at scheduling points, and `Weak` makes its timing visible (`collected.la`).
     - The rule is computed once per lowered body, on first need.
     - `--emit=mir` now shows `tick` in the loops of a program that may make cycle-prone boxes. The interpreter's `tick` without tasks only counts its budget down.
  3. **The rule moves to the checker** because the MIR may not read codegen. It is a function of the checker's own output (expression types, structs and enums). The default build's IR stays the same, since the code is the same.
- **`from_mir`'s type map** gets `Ty::Weak` → `Type::Weak`, so its catch-all "a value of type …" arm, now unreachable, goes.

## TESTS
- [x] `codegen/from_mir` unit tests: `Weak.new` calls `lugha_rt_weak_new` with the box's cell slot; `get` calls `lugha_rt_weak_get`; a box carries its cell word; a `Weak`'s debug form is a constant.
- [x] MIR tests:
  - `Weak` holds counts (a `Weak` local is released);
  - a program making cycle-prone boxes ticks in its loops, and one without doesn't;
  - the interpreter's live counts are unchanged.
- [x] Integration tests (`tests/mir_build_weak.rs`), at `-O0` and `-O2` with objects counted and freed ones poisoned, each with the default build's stdout, exit code and `0 live`:
  - the OBJECTIVE's program;
  - a parent link through `Weak` in a tree;
  - a cycle freed by the collector seen through `Weak`.
- [x] The sweep: all 477 programs compile and match.

## ACCEPTANCE
- [x] The sweep builds all 477 lowered programs, all matching on stdout, exit code, counting and stderr (warnings aside), at `-O0` and `-O2`, none with a live count above the default build's.
- [x] These pass:
  - `cargo test --lib codegen:: mir:: check::`;
  - `--test mir_build --test mir_build_weak --test mir --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean;
  - the default build's IR is unchanged (diffed over the suite).
- [x] Records updated:
  - the spec's §11 row 384 and "Changes" line;
  - CHANGELOG;
  - TODO (`Weak` off the list);
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## CHANGES DURING THE BUILD
- **The objects' totals aren't compared in the new tests:** the MIR's build allocates fewer objects than the default build (5 against 10 for the OBJECTIVE's program), so `tests/mir_build_weak.rs` compares stdout and exit code with the default build's and checks both leave `0 live`, as the sweep does.
- **The unit gap test goes:** no construct the MIR lowers is left uncompiled, so `codegen/from_mir/tests` loses `weak_references_are_not_compiled_yet` and its `gap` helper. The command-line test now builds an extern C call, stopped at lowering (``unsupported in MIR: a call of `labs` ``, exit 2).
- **Measured:** all 477 lowered programs build, all matching at `-O0` and `-O2` on stdout, exit code, counting and stderr (warnings aside); with the prototype they allocated 6,007,259 objects against codegen's 6,018,622 and copied 24,444 shared arrays against 24,476. The default build's IR is byte-for-byte the same for all 649 suite programs.

## NEXT, NOT IN THIS PRP
- Extern C and `Held` (the MIR doesn't lower them yet); then measure speed, size and retains at run time against codegen.
