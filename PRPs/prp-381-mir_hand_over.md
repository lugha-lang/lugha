## FEATURE: The experimental MIR counts as compiled code does: a function keeping a parameter takes over its caller's holder, and a `match` arm that leaves the matched local alone borrows its bindings.

This becomes milestone 365.

## OBJECTIVE
The MIR's counting pass follows the spec's holder rules (section 7, "Holders") with two exceptions, both left for later when counting first landed:
- **Arguments are always borrowed.** Compiled code compiles a function that keeps a parameter twice. A direct call reaches the second, owning instance, and hands over an argument the caller is done with instead of copying it. In the MIR the callee copies, so `bag = insert(bag, k)` in a loop copies the whole array on every call. `runtime/handing_over/hand_over.la` makes 100,000 such calls: compiled, it takes a moment; interpreted, it stops as too long.
- **A pattern binding always retains.** Compiled code lets an arm that never mentions the matched local borrow its bindings, with no retain and no release.

Programs can't observe counts, so nothing a program prints changes. What changes is what the interpreter does, and so how far the MIR is from codegen before MIR→LLVM. With this PRP, `insert` gets a second body:

```lugha
struct Bag { items: i64[] }

fun insert(b: Bag, k: i64): Bag {
    let mut out = b;
    out.items.push(k);
    out
}

fun main(console: Console) {
    let mut bag = Bag { items: [] };
    for k in 0..100000 {
        bag = insert(bag, k);
    }
    console.println(bag.items.len);
}
```

`--emit=mir` prints `insert` as now, and also `insert.$own`, whose `b` is owned: `let mut out = b` moves it, with no retain. In `main`, the call reads `call own insert.$own(move _n, _k)`, and the interpreter's push finds the array unshared. `hand_over.la` then runs and matches instead of stopping as too long.

## CONTEXT
- Read first:
  - `src/codegen/owning.rs` (owning instances, `kept` slots);
  - `src/codegen/patterns.rs` (`borrowing`);
  - `src/check/checked.rs` (`keeps`, `borrowing_arms`) and `src/check/liveness/mod.rs` (the rule);
  - `src/mir/count.rs` (the counting pass: parameters borrow, bindings are owned);
  - `src/mir/verify_own.rs` (the ownership check);
  - `src/mir/lower.rs` (the instance queue);
  - `src/mir/lower_match.rs` (bindings).
- Spec section 7, "Holders": "a function keeping a parameter takes over its caller's holder when the caller is done with it. A pattern's bindings hold their values, except in a `match` arm that never mentions the matched local or parameter: it outlives the arm unchanged, so they borrow from it."
- Decisions: none open. Nothing on the build path changes.

## REQUIREMENTS

### Must Do
- **Owning instances.** For a function or method the checker lists in `keeps`, with a kept slot whose type holds counts (as codegen's `declare_owning` decides), a direct call lowers a second body, `<name>.$own`.
  - Its kept parameters are owned: the counting pass releases each after its last use and moves it on a last-use store, as it does a `let` local.
  - Its other parameters borrow, as now.
- **Calls that hand over.** A direct call of such a function uses a new callee, `Callee::Own(name, kept)`, printed `call own name.$own(…)`.
  - The counting pass gives each kept argument to the callee: an argument that is a local's last use moves (`move _n`); one the caller still needs is retained first; a fresh temporary is not released after the call.
  - Every other path still calls the ordinary body, as codegen's do: function values, tables, derive blocks, spawned calls and messages.
- **Borrowing bindings.** In an arm the checker lists in `borrowing_arms`, a binding that isn't `mut` borrows: no retain when bound, no release.
  - Storing or returning it retains, as for a parameter.
- **The ownership check knows both:** owned parameters must be released or moved exactly once on each path, and borrowed bindings never.
- **The sweep** counts `hand_over.la` as run and matching.

### Must NOT Do
- No change to codegen or the checker's analysis: the MIR follows the facts the checker already gives codegen.
- No pass removing retain/release pairs yet: that is the next PRP, measured by these counts.
- Don't hand over through function values, tables or messages, as codegen doesn't.

## DESIGN
- **Judgement calls, for review:**
  1. **Which functions keep, from the checker; which arguments hand over, from the MIR's own liveness.** Codegen decides an argument's last use in source order (`hands`). The MIR's liveness already moves on last use and is at least as precise, so the counting pass decides. A kept argument is never released twice: it either moves or is retained first.
  2. **A new callee, `Callee::Own(name, kept)`, not a flag on every call.** Only direct calls of keeping functions build it, so the many places building calls stay as they are. The printer shows it as `call own`.
  3. **Owned parameters are a list on the body (`Body::owned`),** read by the counting pass and the verifier, like `mutable`.
  4. **Borrowed bindings are marked on their `LocalDecl` (`borrowed`),** set by `lower_match` from `borrowing_arms`. This brings back the field PRP-354 planned and then left out.
  5. **A spawned call or a message never hands over,** even when its function keeps, since the value crosses to another task. Codegen sends them through the ordinary instance too.
- **Security:** none: no `unsafe`, no new dependency, nothing on the build path.

## TESTS
- [ ] `own_tests.rs`: a keeping function gets an `$own` body. A caller done with its argument moves it (`call own insert.$own(move _`), and the owning body moves `b` into `out` with no retain.
- [ ] `own_tests.rs`: a caller still needing the argument retains it before the call, and the callee's change leaves the caller's value unchanged (`hand_over.la`'s `a`/`b` case, run).
- [ ] `own_tests.rs`: the same argument twice (`[push_all(xs, 2), push_all(xs, 1)]`): the first retains, the second moves, and both results are right.
- [ ] `own_tests.rs`: a function value, a table and a spawned call of a keeping function call the ordinary body.
- [ ] `own_tests.rs`: a borrowing arm's binding has no `retain` and no `release`; a binding in an arm mentioning the matched local still retains; `mut` bindings retain.
- [ ] `own_tests.rs`: every body verifies, and each program runs with no leak.
- [ ] `tests/mir.rs`: the sweep: `hand_over.la` and `held_by_an_earlier_argument.la` run and match.

## ACCEPTANCE
- [ ] The sweep: every case that ran still matches, `hand_over.la` now runs and matches, and none leaks.
- [ ] `cargo test --lib mir` and `--test mir --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row and "Changes" line, CHANGELOG, TODO and `skill/SKILL.md`'s `milestone:` updated.

## CHANGES DURING THE BUILD
- **A binding records the local it borrows from (`LocalDecl::borrows: Option<Local>`), not a flag.** The MIR releases a local right after its last use, where codegen releases it at the end of its block. So a binding that borrows must keep its source live: the counting pass treats a read of the binding as a read of the local it borrows from.
- **Only from a named local or parameter.** An arm borrows when the checker lists it in `borrowing_arms` and the matched place is a whole named local or parameter. A temporary may be released while the arm still reads it, and an `|` pattern's bindings read from locals of their own; neither borrows.
- **`mut` bindings are found from the arm's pattern** (`mut_names`), since lowering a pattern drops the `mut`.
- **Hand-over happens only in a function's body.** The lowerer's `hands_over` is set for function bodies, owning instances included, but not for closures, constants or synthesised bodies. Owning instances then only need tracking in the main lowering loop, beside `called`. So a spawned call, whose call runs inside a closure, reaches the ordinary body.
- **`Body::owns`** answers "does this local own what it holds" for the counting pass, the unwind cleanup and the ownership check alike, which each had their own copy of the rule.
- **What a call hands over is the callee's before the call can panic.** The unwind cleanup and the ownership check let go of the moved arguments before the call's panic point, so a caller's cleanup never releases what the callee owns.
- **`count.rs` would pass 500 lines,** so the pass's hand-over and borrowing helpers are in a child file, `count_own.rs`, and the lowering side is in `lower_own.rs`.
- **Five existing tests changed.**
  - Four pinned body names that now end in `.$own`, as their calls reach owning instances: `Box<string>.with<f64>`, `flip`, `keep<string>` and `iter_map`. `keep<string>.$own` now moves `x` into `y` instead of retaining it.
  - `copying_a_whole_array_on_each_step_counts_toward_the_limit` relied on the copy hand-over removes; it now calls `insert` through a function value, which still copies.
- **The sweep:** 454 of 507 cases run and match (`hand_over.la` added), 6 too long instead of 7, 29 need the system. The sweep itself ran in about two thirds of the time, as the cases no longer copy on every call.
