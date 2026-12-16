## FEATURE: The experimental MIR hands over any counted argument a function keeps, not only array-holding ones, and copies from a closure's captures borrow.

This becomes milestone 368.

## OBJECTIVE
After `release … except` (milestone 367), the sweep's retains touch 1,413,863 objects. Two programs make most of what's left:

| program | retains | why |
|---|---|---|
| `runtime/long_chains/loop_over_list.la` | 1,000,000 | `sum(list)` borrows the list while `main` still holds it, so every cell has two holders and the walk retains each tail |
| `concurrency/scopes/many_tasks.la` | 300,002 | each of 100,000 tasks copies `tx` out of its closure's captures (`retain _1.tx; _2 = _1.tx`) |

**Handing over.** The checker decides which functions keep a parameter (store it on its last use). Then a direct call hands its argument over when the caller is done with it, through the owning instance `f.$own` (milestone 365). But the checker only counts parameters whose values may hold arrays. That limit was chosen for compiled code: handing over exists there to stop arrays being copied on write, and each owning instance is a second compiled body.

`sum` keeps its list (`let mut rest = list`), but a `List` holds no array, so `sum` gets no owning instance:

```lugha
fun sum(list: List): i64 {
    let mut total = 0;
    let mut rest = list;            // list's last use: kept
    while let .Cons(head, next) = rest {
        total += head;
        rest = next;
    }
    total
}

fun main(console: Console) {
    ...
    console.println(sum(list));     // list's last use: handed over
}
```

With any counted parameter counted, the MIR's `main` calls `call own sum.$own(move _3)`, and `sum.$own` moves `_1` into `rest`. Each cell then has one holder, and `release … except` frees each one without a count. The walk's retains go from 1,000,000 to none.

**Captures.** A copy from a closure's captures always kept its own holder (milestone 366), on the grounds that other closures share the environment. But the MIR never writes a capture: the interpreter treats such a write as a bug. And the closure's caller holds the environment for the whole call. So a copy from the environment parameter can borrow like any other unchanged source. In `many_tasks.la`, that removes one of each task's three retains. The other two put `tx` into a new environment, and those holders are needed.

All together, the sweep's retains should fall from about 1.41 million to about 0.31 million.

## CONTEXT
- **Read first:**
  - `src/check/liveness/mod.rs` and `walk.rs` (keeping, and the `deep` limit on parameters);
  - `src/check/checked.rs` (`keeps`);
  - `src/mir/lower_own.rs` and `src/mir/lower.rs` (the owning instances);
  - `src/mir/borrow.rs` (the rule excluding captures);
  - `src/mir/interp_place.rs` (writes into captures).
- **Research:** `docs/research/mir.md` §2. Lean's borrow inference, and owning what a function keeps, are among the counting-specific wins.
- **Spec section 7, "Holders":** programs can't observe counts.
- **Decisions:** none open. Codegen's handing over stays as it is: the arrays-only limit is a choice for compiled code's size, which the MIR can revisit when it compiles programs itself.

## REQUIREMENTS

### Must Do
- **Wider keeping, MIR only.** The checker's liveness walk also records, per function, which parameters it keeps whatever their type: a new `Checked::keeps_any_type`, spread through hand-ons to a fixed point as `keeps` is. `keeps`, `param_moves` and `param_hands`, which codegen reads, are exactly as before.
- **The MIR's owning instances use the wider table.** A direct call hands over a counted argument whenever the callee keeps that parameter by the wider table. The MIR's counting pass already moves or retains each such argument.
- **Copies from captures borrow.** In `borrow.rs`, a copy whose source is a capture of the body's environment parameter (`_1.tx` in a closure body) may borrow, under the same rules as other sources. The environment parameter isn't owned and is never written.
- **Measured.** The sweep's totals are recorded in this PRP, before and after.

### Must NOT Do
- No change to codegen, to `keeps`, `param_moves` or `param_hands`, or to what any program prints.
- No `except` with several parts (`let (a, b) = …` still retains one part). It saves one count per destructure, too little to show in the sweep.

## DESIGN
- **Judgement calls, for review:**
  1. **A second table, filled by the same walk.** The walk already finds each parameter's last use. It now records the store either way, and records it in codegen's tables only when the value may hold arrays. A second walk would double the checker's liveness time for every build; one walk adds a flag.
  2. **Codegen keeps its limit.** Widening it would add a second body to compiled programs for every function keeping a list or a string. Whether that's worth it is a question for when the MIR compiles programs and can measure it.
  3. **Only the environment parameter's captures borrow.** A capture read through another closure value (`f.env.x`) is a different object, held by that value.
- **Security:** none: no `unsafe`, no new dependency. The checker's change adds a table that nothing on the build path reads.

## TESTS
- [ ] `check/liveness/tests.rs`: a function storing a parameter holding no array keeps it in `keeps_any_type` but not in `keeps`. One storing an array-holding parameter keeps it in both. One handing it on to a keeping function keeps it by the fixed point.
- [ ] `own_tests.rs`: `loop_over_list`'s `sum` gets an owning instance, `main` calls `call own sum.$own(move _N)`, and the run counts no retain for the walk.
- [ ] `own_tests.rs`: a caller still using its list after the call retains it first, and the program prints right.
- [ ] `borrow_tests.rs`: a closure copying a capture (`let t = tx;`) has no `retain _1.tx`, and runs right when called many times.
- [ ] `tests/mir.rs`: the sweep still matches every case.

## ACCEPTANCE
- [ ] The sweep: the same cases run and match as before, with the totals recorded here.
- [ ] `cargo test --lib mir check::liveness` and `--test mir --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row and "Changes" line, the `--emit` row's milestones, CHANGELOG, TODO and `skill/SKILL.md`'s `milestone:` updated.

## CHANGES DURING THE BUILD
- **The wider table needed its own test of the value.** Ignoring the arrays-only rule entirely made `fun total(b: Bag): i64 = b.items.len` keep `b`, since reading a length was `b`'s last use. The arrays-only rule had hidden this: an integer never holds arrays. The walk's flag became three levels, `Holds::{Nothing, Counts, Arrays}`, from the value's type: a number, `bool`, `char` or `()` holds nothing. A struct of plain numbers still counts as holding counts. That's safe: the MIR hands over only arguments its own types count. Codegen's tables follow only `Arrays`, exactly as before.
- **Owning instances where a part is kept.** `fun first(l: Line): string { let mut w = l.words[0]; … }` now gets `first.$own`, since `l`'s last use stores a string read from it. It owns `l` and releases it, which the caller would otherwise do: no count more or less.
- **Measured.** In the sweep's runs, retains touched 313,961 objects, down from 1,413,863 (−78%), and releases 2,740,613, down from 2,840,514. Over the 465 test programs whose MIR printed both times, `retain`s went from 2,215 to 2,185 and `release`s from 24,370 to 24,104; mentions of owning instances (`.$own(`) from 659 to 1,375. All 454 cases that run still match.
- **Tests changed as intended:** the capture copy in `borrow_tests.rs` now borrows, `except_tests.rs`'s second walk of a list is handed over (100 retains instead of 200), and `closures_tests.rs`'s pin lost its `retain _1.tag`.
