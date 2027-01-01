## FEATURE: A `for … of` loop over a parameter, on its last use, keeps it: the function takes a caller's temporary iterator or array without copying it (milestone 398)

## OBJECTIVE

`[1, 2, 3].iter().sum()` no longer copies the iterator. Today `iter_sum` and the other prelude helpers looping over an `Iter` parameter step a copy of it. The caller passed a temporary it is done with, but the function never owns its parameter, so the first `next` copies the iterator (and the array inside) before writing to it.

```lugha
fun main(console: Console) {
    let mut total = 0;
    for i in 0..1000 {
        total += [1, 2, i].iter().sum();
    }
    console.println(total);
}
```

```
$ LUGHA_COPY_REPORT=1 lughac run sum.la
502500
lugha: copies made by writes to shared values: 0, 0 items
```

Today the last line reads `1000, 1000 items`. What a program prints doesn't change: a caller that still uses its iterator after the call shares it first, and the function steps its own copy, as now.

## CONTEXT

- **Files to read first:**
  - `src/check/liveness/walk.rs`: `StmtKind::For`, `store`, `result`;
  - `src/check/liveness/mod.rs`: `dead_after`, `spread`, `keeps_any_type`;
  - `src/mir/lower_own.rs`: `direct`, which picks the owning instance;
  - `src/mir/lower_iterators.rs`: `for_of` and `for_of_iterator`, which store the iterated value in the loop's own local.
- **Files this changes:**
  - `src/check/liveness/walk.rs`, about 6 lines;
  - tests: `src/check/liveness/tests.rs`, `src/mir/own_tests.rs`, `src/mir/iterators_tests.rs`, `src/mir/interfaces_tests.rs`, `tests/copy_report.rs`;
  - a new suite case, `tests/programs/runtime/handing_over/iterated.la`, with its `.stdout`.
- **Spec:**
  - §4, "Array copies" (line 758), already says this: a function *keeps* a parameter when it "stores it, on its last use, into a local…". The loop's hidden copy is such a local, so today's code copies where the spec says a kept parameter moves.
  - §5, "for over an iterator" (line 1174), says the hidden copy is "moved instead when `e` is a local's last use". It becomes "a local's or a parameter's last use (section 4's kept parameters)". That is the only spec text that changes.
  - §11 gets row 398.
- **Decisions:** milestone 149 (handing over arguments) and 365 (handing over in the MIR) built owning instances. This PRP only feeds them one more kind of store. No decision is open, and none is needed: the language doesn't change.
- **TODO:** the item "Hand an iterator over instead of copying its box" under "MIR, next steps". It also says codegen's owning instances kept only array-holding values. That limit went with the old route: the MIR's owning instances follow `keeps_any_type`, which covers interface values too.

## REQUIREMENTS

### Must Do

- **Liveness:** in `for x of e` (not `for x of mut e`), `e` is evaluated once before the loop and stored in the loop's own local. The checker records it as a store, outside the loop: on a parameter's last use, `kept_any_type` marks that parameter, and on a local's last use the value moves, both as a `let` does.
- **The MIR:** nothing new. A function keeping its parameter gets its owning instance as today, and direct calls that pass a temporary, or a local's last use, reach it.
- **Tests:** below.
- **Records:** spec §5's wording and §11 row 398; CHANGELOG (Changed: fewer copies); the TODO item goes; the skill only if it says a loop over a parameter copies (checked, changed only if so); `milestone:` in `skill/SKILL.md` set to 398.

### Must NOT Do

- **Change what a program does.** Output, exit codes, panics and leak counts stay the same; only copy reports and allocation counts fall.
- **Change `for x of mut e`:** it works on `e`'s place and stores nothing.
- **Change the MIR's form or its counting pass,** beyond which calls now go to an owning instance.
- **Delete the liveness tables nobody reads now.** With the old route gone, `moves`, `hands`, `keeps`, `param_moves` and `param_hands` are read only by their own tests (the MIR reads `keeps_any_type`, `borrowing_arms` and its own liveness). Deleting them is a chore of its own, added to TODO.
- **Add a crate.**

## DESIGN

Judgement calls, for review:

1. **Arrays too, not only iterators.** `for x of xs` over an array parameter stores `xs` in a local the same way (`for_of`'s `items`), so the one rule covers both. An array is never written inside such a loop, so this saves a retain and release per call, not a copy; it needs no separate case.
2. **The iterated value counts as stored before the loop starts,** which is where the MIR evaluates it. Today it is walked inside the loop, where nothing can be a parameter's last use (`dead_after` refuses parameters inside loops), and that is the whole bug. The ranges' bounds stay walked inside the loop, as now.
3. **A loop inside another loop, or inside a closure, keeps nothing.** `dead_after` already refuses both, and this PRP leaves that alone.

**Measured with a prototype** (the change above, about 6 lines; reverted until approval):

- Across the 526 suite programs with a `.stdout`, run with `LUGHA_COPY_REPORT=1`: copies go from 26,879 to 26,716 (163 fewer) in 24 programs, for example `iterators/helpers/more.la` from 38 to 0 and `iterators/iter_sum/sums.la` from 13 to 0. Every program's stdout stays the same.
- The 24 changed programs under `LUGHA_RC_REPORT=1 LUGHA_RC_POISON=1`: still 0 objects live at exit, with fewer allocated (`iterators/helpers/more.la` 183 → 145).
- A caller still using its iterator after the call (`let it = [1, 2, 3].iter(); it.sum(); it.sum(); twice(it)`) prints the same as before, with 0 live at exit.
- `-O2` executables: `iterators/helpers/more.la` 267,080 → 262,960 bytes; `bench/programs/wordfreq` unchanged.
- Unit tests: 1,816 of 1,818 pass. The 2 that fail pin body names that now become owning instances (`fun total(_1: Iter<i64>)` in `iterators_tests.rs`, `fun total<Shape>(_1: Shape[])` in `interfaces_tests.rs`); each gets its new name.

No new diagnostics, runtime or ABI changes, and nothing needing a security review.

## TESTS

- [ ] `src/check/liveness/tests.rs`:
  - a function whose last use of a parameter is `for x of p` keeps it in `keeps_any_type`, for an `Iter` and for an array;
  - `for x of p` followed by another use of `p` keeps nothing;
  - `for x of p` inside a `while` keeps nothing;
  - `for x of mut p` keeps nothing.
- [ ] `src/mir/own_tests.rs`: `[1, 2].iter().sum()` calls `call own $prelude.iter_sum<i64>.$own(…)`, and a caller using its iterator afterwards retains it first.
- [ ] `src/mir/iterators_tests.rs` and `interfaces_tests.rs`: the two pinned names updated.
- [ ] `tests/copy_report.rs`: summing a fresh array's iterator in a loop reports no copies.
- [ ] `tests/programs/runtime/handing_over/iterated.la`: helpers over temporaries and over iterators still used afterwards, looping twice over one parameter, an array parameter; its `.stdout` checks that every caller's iterator is unchanged.

## ACCEPTANCE

- [ ] The objective's program reports 0 copies; `tests/programs/iterators/` cases report none where their copies came from looping over a parameter.
- [ ] The suite's output is unchanged, and `tests/mir_build.rs`'s leak and `-O0`/`-O2` checks pass.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; spec, CHANGELOG and skill updated where they change.

## RECORD

- **Built as planned,** in one code commit: the iterated value of `for x of e` is walked as a store before the loop (`src/check/liveness/walk.rs`); nothing in the MIR changed.
- **One test expectation was wrong at first:** looping twice over a parameter keeps it, since the second loop is its last use (the first shares, the second takes over). The liveness test says so; the "read afterwards" case reads the parameter after its loop instead.
- **Tests that pinned old names:** besides the two unit tests the prototype found, `tests/lazy_std.rs`'s `every_sum_is_one_generic_helper` looked for `iter_sum<T>`; callers now reach `iter_sum<T>.$own`. Found by the branch's CI, fixed in its own commit.
- **Local:** `cargo test --lib` 1,821 passed; `copy_report`, `lazy_std` and `comments` passed; fmt and clippy clean. The new suite case reports one copy, the first of `twice`'s two loops, and 0 objects live at exit.
- **CI:** green on the branch (run 53211608839), after the `lazy_std` fix.
