## FEATURE: The experimental MIR lets go of a value except the part just taken out of it, so walking a list unshared counts nothing per cell.

This becomes milestone 367.

## OBJECTIVE
Two test programs make 81% of the sweep's counted retains: 2,000,019 of 2,472,802. Both walk a million-cell list, and every step does this:

```
retain _3.Cons.1; _5 = _3.Cons.1; release _3      // take the tail, drop the cell
```

When nothing else holds the cell, the release frees it. Freeing it releases the tail, which takes back the retain just made. Two counts per cell, and they cancel.

This PRP fuses the three statements into one:

```
_5 = _3.Cons.1; release _3 except _3.Cons.1
```

`release R except P` means exactly `retain P; release R`, done in one step. At each box on the way from `R` to `P`:
- **If the box has one holder**, it is freed without touching the part, and nothing is counted for the part.
- **If others hold it too**, the part is retained and the box's count goes down by one, as today.

Parts held inline, such as a `Result`'s payload, need no test: the rest of the value is released, and the part is left alone.

```lugha
enum List { Nil, Cons(i64, List) }

fun main(console: Console) {
    let mut big = List.Nil;
    for i in 0..1000000 {
        big = List.Cons(i, big);
    }
    let mut total = 0;
    let mut cur = big;
    let mut more = true;
    while more {
        match cur {
            .Cons(x, rest) => {
                total += x;
                cur = rest;
            }
            .Nil => {
                more = false;
            }
        }
    }
    console.println(total);
}
```

This is from `tests/programs/types/enums/recursive.la`. `main` owns the list outright, so each cell has one holder when the walk reaches it. The walk's retains go from 1,000,000 to none, and each cell is still freed once.

The other program, `runtime/long_chains/loop_over_list.la`, gains nothing. Its `sum(list)` borrows the list, and `main` holds it until the call returns. So every cell has two holders during the walk and takes the shared path, counted as today. Letting `sum` own the list it is given is a question for the handing-over rule, not for this PRP. The sweep's retains should go from about 2.47 million to about 1.47 million.

The printed MIR has 1,704 such triples in the test programs, nearly all with the copy between, as above. 1,669 are the exact three statements.

## CONTEXT
- **Read first:**
  - `src/mir/count.rs` (where the triples come from);
  - `src/mir/borrow.rs` (the analysis run before counting);
  - `src/mir/verify_own.rs` (the ownership check);
  - `src/mir/interp_heap.rs` (release, and the counts);
  - `src/mir/interp_place.rs` (paths through boxes);
  - `src/mir/print.rs`.
- **New file:** `src/mir/except.rs`, the pass run after counting, with its tests in `src/mir/except_tests.rs`.
- **Research:** `docs/research/mir.md` §2 lists the counting-specific wins in Koka and Lean, Perceus's "drop specialisation" among them: a cell's release made conditional on its being unshared. This PRP is that idea at its smallest: one cell's part, decided where the release happens, with no reuse of the cell's memory.
- **Spec section 7, "Holders":** programs can't observe counts. Every case must print what it did.
- **Decisions:** none open. Nothing on the build path changes; codegen keeps `retain` and `release`.

## REQUIREMENTS

### Must Do
- **The statement.** Add `Statement::ReleaseExcept(R, P)`, where `P` is a place inside the local `R`. It prints as `release _3 except _3.Cons.1`. It means `retain P; release R`, and leaves `R` unset.
- **The pass, after counting.** Rewrite `retain P; S…; release R` into `S…; release R except P` when all of these hold:
  - `P` is rooted in `R`, and has no index (`R.xs[i]` stays as it is);
  - the statements `S` lie in the same block, between the two;
  - no `S` writes `R`, retains or releases anything, lends anything, or can panic.

  For the last point, an `S` may only be an assignment whose rvalue is a plain copy of a place without an index, or an aggregate or variant built from such places and constants. A panic between the two statements would unwind with the part counted for a holder it doesn't yet have.
- **The interpreter.** Run `ReleaseExcept` as described in OBJECTIVE, box by box along `P`:
  - inline steps release their siblings;
  - a box with one holder is freed and the walk goes on inside it;
  - a box with other holders retains the part's objects and takes one from the box.

  The tally counts what was actually done: objects retained under shared boxes, and objects released, a freed box included.
- **The ownership check.** It treats the statement as `retain P` followed by `release R`.

### Must NOT Do
- No reuse of a freed cell's memory for the next allocation. That's the bigger Perceus step: its own PRP, if the counts show it's worth it.
- No moving a `retain` across a block boundary, a call or a statement that can panic.
- No change to codegen or to what any program prints.

## DESIGN
- **Judgement calls, for review:**
  1. **One statement with the plain meaning `retain P; release R`.** A pass, a verifier or a future codegen can read it as the two statements it replaces, and only what runs it is cleverer. The alternative was an "unique?" test in the MIR with two branches. That would print branches for every list walk and make each pass handle a new control flow, for what is one runtime check.
  2. **After counting, as a peephole within one block.** The counting pass emits the triple, so cleaning it up just after keeps counting's one rule. Across blocks it would need to prove no path releases the part in between. The measured triples don't need that.
  3. **Statements between must not panic.** Otherwise an unwind between the copy and the release would release a part never retained. A copy, an aggregate and a variant can't panic; an index can.
  4. **Counted as done.** The tally counts the retains a shared box needs and the objects a release lets go of. An unshared walk then shows zero retains, which is the measure the sweep reports.
  5. **The name `except`.** It says what is left out of the release. `take` would suggest moving the part, but the part's copy is a separate statement, as before.
- **Security:** none: no `unsafe`, no new dependency, nothing on the build path.

## TESTS
- [ ] `except_tests.rs`: a list `main` owns, walked with `match`, prints `release _N except _N.Cons.1` and no `retain _N.Cons.1`, and the run's tally shows no retain for the walk.
- [ ] `except_tests.rs`: a list also held elsewhere (walked by a function that borrows it) runs right, and retains each cell's tail as it is walked.
- [ ] `except_tests.rs`: a `Result`'s payload taken out (`retain _2.Ok.0; _3 = _2.Ok.0; release _2`) fuses, and its run counts no retain.
- [ ] `except_tests.rs`: an index between the retain and the release, a call, or a part under an index stops the fusion.
- [ ] `except_tests.rs`: every body verifies, and each program runs with no leak and no use after free.
- [ ] `tests/mir.rs`: the sweep still matches every case; its retain and release totals are recorded here.

## ACCEPTANCE
- [ ] The sweep: the same cases run and match as before; its totals, before and after, are recorded in this PRP.
- [ ] `cargo test --lib mir` and `--test mir --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row and "Changes" line, the `--emit` row's milestones, CHANGELOG, TODO and `skill/SKILL.md`'s `milestone:` updated.

## CHANGES DURING THE BUILD
- **Measured.** In the sweep's runs, retains touched 1,413,863 objects, down from 2,472,802 (−43%, about what the OBJECTIVE expected), and releases 2,840,514, down from 2,899,452. `recursive.la` alone went from 1,000,019 retains to 16. Over the 465 test programs whose MIR printed both times, 1,645 `retain`s were fused away: 3,860 to 2,215. All 454 cases that run still match.
- **Fusion stops at an element.** A part under an index stays a `retain` and a `release`, and so does a capture, as planned. An aggregate between the two may move another local, but not the one released.
- **No pinned printout changed.** None of the existing pins held the pattern, so the new tests in `except_tests.rs` pin it, a shared list's 200 retains included.
