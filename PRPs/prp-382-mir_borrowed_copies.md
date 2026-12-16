## FEATURE: The experimental MIR drops the retain and release of a copy that only reads an unchanged source, and the interpreter reports how many retains and releases a run makes.

This becomes milestone 366.

## OBJECTIVE
After counting, the 492 test programs that lower print 4,978 `retain`s and 27,842 `release`s. Most retains feed one pattern:

```
retain _4[_6]; _8 = _4[_6]      // 1,716 times, from a field or element
retain _3; _2 = _3              // 1,442 times, from a whole local
```

That is a copy of a place into a local. When neither the copy nor the local it came from changes while the copy is alive, the copy can borrow. The source still holds the value, so the retain and the copy's later release cancel out. Match bindings already borrow this way (milestone 365), through `LocalDecl::borrows`. This PRP makes plain copies borrow too, which removes the pair.

This program:

```lugha
struct Line { words: string[] }

fun longest(l: Line): string {
    let mut best = "";
    for i in 0..l.words.len {
        let w = l.words[i];
        if w.len > best.len {
            best = w;
        }
    }
    best
}

fun main(console: Console) {
    let l = Line { words: ["a", "abc", "ab"] };
    console.println(longest(l));
}
```

In `longest`, `let w = l.words[i]` prints today as `retain _1.words[_7]; _8 = _1.words[_7]`. Each time round the loop, `w` is then either moved into `best` (`_2 = move _8`) or released (`release _8`).

`l` is a parameter that never changes, so `w` borrows. The copy then has no retain, and the path that drops `w` has no release. Only `best = w` retains, since `best` outlives `w`. With three words, two of which become `best`, the run goes from three retains and one release for `w` to two retains and no release.

To measure it, the interpreter counts the retains and releases it runs. The sweep prints the totals over every case it runs, so this PRP's effect, and any later pass's, is a number. Programs can't observe counts, so every case must still print what it did.

## CONTEXT
- Read first:
  - `src/mir/count.rs` and `src/mir/count_own.rs` (the counting pass, borrowed bindings' liveness);
  - `src/mir/lower_own.rs` (how bindings get `borrows`);
  - `src/mir/verify_own.rs` (the ownership check);
  - `src/mir/interp_heap.rs` (retain and release);
  - `src/driver/mir_run.rs`;
  - `tests/mir.rs`.
- New file: `src/mir/borrow.rs`, the analysis run before counting, with its tests in `src/mir/borrow_tests.rs`.
- Spec section 7, "Holders": "Programs can't observe counts." Borrowing from a source that outlives the copy unchanged is the rule the spec already gives `match` arms, applied to `let` copies.
- Decisions: none open. Nothing on the build path changes.

## REQUIREMENTS

### Must Do
- **Borrowed copies.** Before counting, mark a local `x` as borrowing from local `r` (`LocalDecl::borrows = Some(r)`) when all of these hold:
  - `x` is assigned once in the body, by `x = P` where `P` is a place rooted in `r`;
  - `r` is a `let` local or a parameter, not a closure's environment and not a lent `mut` parameter;
  - on every path from that assignment to `x`'s last use, nothing writes `r` or any place inside it: no assignment, `push`, `set`, `clear`, `swap` or `pop`, no `move` of `r`, and no call lending `r` as `mut`;
  - nothing writes `x`, moves it, or lends it as `mut`.

  Counting then treats `x` as it treats a borrowing binding. The copy has no retain and no release, a read of `x` keeps `r` live, and storing `x` elsewhere retains.
- **Counts.** The interpreter counts each object a `retain` or a `release` touches. `mir::run` makes the totals available, and the sweep prints them beside its other numbers. A test pins the totals for one program before and after borrowing.
- **The ownership check** accepts borrowed copies as it accepts borrowed bindings: never let go of.

### Must NOT Do
- No change to what any program prints or how it exits.
- Don't take a part out of a container being released (`retain _6.Err.0; … release _6`). That needs to know the container is unshared, which only the running program knows.
- No change to codegen.

## DESIGN
- **Judgement calls, for review:**
  1. **A separate analysis before counting, not more cases inside it.** `borrow.rs` only sets `borrows`, and the counting pass already handles that field, so the counting stays one rule.
  2. **Writes are found by walking each path forward from the copy to the copy's last use.** "Last use" comes from the same liveness the counting pass uses. A loop is fine, since a copy made inside a loop is a new assignment each time round, and the rule "assigned once" refers to the place in the code, not to runs.
  3. **Elements count as part of their array.** `x = r[i]` stays valid while `r` is unwritten, even if `i` changes afterwards, because `x` borrows the object `r` holds, not the index.
  4. **Not through a closure's environment.** Captures are fields of an object other closures may share, so a body can't see every write.
  5. **Counts are per object touched, not per statement,** since one `retain` of a struct retains every counted field. This is what codegen's calls into the runtime cost, and the next optimisation's yardstick.
  6. **Counts go into a new result, not into `Interpreted::Ran`.** That variant appears in many tests' expected values. A new `driver::interpret_counting` gives both, and the sweep uses it.
- **Security:** none: no `unsafe`, no new dependency, nothing on the build path.

## TESTS
- [ ] `borrow_tests.rs`: the OBJECTIVE's `w` borrows, and `longest` has no `retain _1.words`.
- [ ] `borrow_tests.rs`: a copy whose source is pushed to, assigned, swapped, lent `mut` or moved while the copy is alive doesn't borrow, and the program still prints right.
- [ ] `borrow_tests.rs`: a copy written afterwards (`let mut x = r.f; x = …`), or itself lent `mut`, doesn't borrow.
- [ ] `borrow_tests.rs`: a copy from a capture doesn't borrow.
- [ ] `borrow_tests.rs`: a copy whose source is written only after the copy's last use borrows.
- [ ] `borrow_tests.rs`: every body verifies, and each program runs with no leak and no use after free.
- [ ] `tests/mir.rs`: the sweep prints retain and release totals; every case still matches.
- [ ] `tests/mir.rs`: one program's retain and release counts, pinned, and lower than without borrowing.

## ACCEPTANCE
- [ ] The sweep: the same cases run and match as before; its retain and release totals are recorded in this PRP, before and after.
- [ ] `cargo test --lib mir` and `--test mir --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row and "Changes" line, CHANGELOG, TODO and `skill/SKILL.md`'s `milestone:` updated.

## CHANGES DURING THE BUILD
- **A copy never keeps its source alive longer.** `let (held, _) = Chan<string>.new(1)` made `held` borrow from the tuple, which also holds the receiving end: kept while `held` was read, the channel stayed open and `try_send` said `Full` instead of `Closed`. A source owning what it holds must now be read at least as late as the copy. This rule wasn't in the PRP.
- **No chains.** A copy of a copy, or of a local a binding borrows from, holds its own: a source must own what it holds, or be a parameter.
- **Counts:** taken from `Input::tally`, a shared cell, so `Interpreted::Ran` is unchanged, as planned.
- **Measured.** Over the 465 test programs whose MIR printed both times, `retain`s went from 4,898 to 3,860 (−21%) and `release`s from 27,233 to 24,370 (−10%). In the sweep's runs, retains touched 2,472,802 objects (from 2,480,293) and releases 2,899,452 (from 2,906,941): −0.3%, since a few long loops this doesn't reach dominate the totals. All 454 cases that run still match.
- **The pinned test** counts a run of the OBJECTIVE (2 retains, 3 releases) rather than comparing with and without borrowing, which would need a switch nothing else wants.
