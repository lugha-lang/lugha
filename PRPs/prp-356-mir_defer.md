## FEATURE: The experimental MIR lowers `defer`: deferred statements run on every way out of their block, a panic included, and the counting pass's cleanup goes through them. This becomes milestone 340.

## OBJECTIVE
`defer` is the last gap in the MIR's control flow. It blocks 13 of the program cases outright. Compiled code runs a deferred statement "on every way out after the `defer` was reached: the block's end, `return`, `?` returning, `break` and `continue`", and "a panic runs every pending one as it unwinds" (spec §6, defer). The MIR should show that and have it checked.

```lugha
fun check(console: Console, n: i64): i64 {
    let label = "check " + "{n}";
    defer console.println(label);
    if n > 1 { panic("too big"); }
    n
}

fun main(console: Console) {
    for i in 0..3 {
        defer console.println("iteration {i}");
        console.println(check(console, i));
    }
}
```
prints `check 0`, `0`, `iteration 0`, `check 1`, `1`, `iteration 1`, then `check 2` and `iteration 2` while it unwinds, and exits 101. In `check`'s MIR, the block that may panic names an unwind block that prints `label`, releases it and resumes. `main`'s loop body names one that prints `iteration {i}` and resumes.

## CONTEXT
- Spec §6, defer: when a deferred statement runs, what it reads, last first and innermost first, a block's tail and a `return` value computed before the defers run, a `defer` inside a deferred block, E0455 (no `return`, `?`, `break` or `continue` out of a deferred statement), E0456.
- Spec §8, `defer`: codegen emits nothing where it is written and lowers the pending statements inline at every exit, with the names in scope at the `defer`. A landing pad runs "what a `return` there would run: the pending `defer`s and the frame's releases".
- The MIR already has unwind blocks, `resume` and cleanup made by the counting pass (milestone 339).

## REQUIREMENTS
1. **Every exit runs the pending defers inline,** last first and innermost block first, with the names in scope at the `defer`: a block's end (after its tail is computed and held apart), `return` and a failing `?` (every block, after `_0` is built), `break` and `continue` (the blocks inside the loop).
2. **A panic runs them too.** For each `defer` reached, the lowering builds an unwind chain: the deferred statement, then a jump to the chain of the `defer` before it, or `resume`. A block lowered while defers are pending names that chain as its unwind block.
3. **The counting pass joins the chain.** A place that can panic keeps alive whatever the chain reads. The pass's cleanup releases only what the chain doesn't need, then jumps to it. When there is nothing to release, the block names the chain directly.
4. **A panic while unwinding ends the run at once**, with the defers still pending not run. The interpreter already does this. Code in a chain has no unwind block of its own.
5. **A panic inside a deferred statement at a normal exit** runs the defers reached before that one, not the one panicking, and not those already run.
6. **Out of scope:** panic messages on stderr, and `defer` inside closures and tasks, which the MIR doesn't lower yet.

## DESIGN
- **Lowering** (new `src/mir/lower_defer.rs`): the lowerer keeps a list of pending defers per block, each with the names then in scope and the head of its unwind chain. `block_value` opens and closes a level. `return`, `break`, `continue` and `?` run the levels they leave. The current unwind block is set where a block is terminated; a block is split where a `defer` changes it.
- **Renumbering:** the lowerer's own pass that drops unreachable blocks goes away. `unwind::renumber` does that job before counting and again after, following unwind edges too. This keeps `lower.rs` under 500 lines.
- **Counting** (`count.rs`): liveness treats each place that can panic as a branch to the block's unwind block. Edge releases stay on ordinary edges, but a block's predecessors include unwind edges, so a release is never put where an unwind path enters.
- **Cleanup** (`unwind.rs`): one walk from `bb0` follows ordinary and unwind edges, splitting blocks as before. A split-off piece keeps the lowering's unwind chain. A cleanup block is now `release …; resume` or `release …; goto <chain>`, shared per (set, chain).

My calls, for review:
- **A panic in a deferred statement at a normal exit runs only the defers not yet run.** Compiled code differs today. In `defer boom(1); defer boom(2); defer boom(3);`, where `boom(2)` panics, it prints 3, 2, then 3 and 2 again, and the second panic ends the program. So `boom(3)` runs twice and `boom(1)` never runs. That breaks "a panic runs every pending one" once, and a closed file would be closed twice. The MIR runs 3, 2, 1, as Go and Zig do. I'll record the codegen bug in BUGS.md, to be fixed on its own branch.
- **The deferred statement is lowered again at each exit and in its chain,** as codegen does. Each copy gets its own temporaries, so the counting pass sees ordinary code.
- **Chains are linked, not copied.** The chain for the third `defer` runs it, then jumps to the second's chain. So a block with n defers has n chain heads, not n² statements.

## CHANGES DURING THE BUILD
- **Blocks in a chain still get a cleanup of plain releases** when they hold something at a place that can panic. A second panic ends the run before that cleanup matters, but the verifier's rule (nothing held where a panic may start without an unwind block) stays the same for every block.
- **`set_unwind` splits the current block** only if something was already lowered into it, so a block where a `defer` changes the unwind target ends in a `goto` to the rest.
- **Results:** 73 of 498 cases lower, up from 65, and all 73 match. `defer` no longer appears among the gaps.

## TESTS
- Interpreter: the OBJECTIVE program; `exits`-style cases for `return`, `?`, `break`, `continue` and labels; a tail held apart from a deferred change; a defer reading a string released only after it runs; a panic in a deferred statement at a normal exit runs the earlier ones once each; a panic while unwinding ends the run (exit 101, no leak check).
- Verifier: accepts what the pass makes. Rejects a cleanup that releases what the chain reads.
- Printer: the OBJECTIVE program's MIR, pinned.
- `tests/mir.rs`: cases blocked by `defer` now lower, and every lowered case matches.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown above through the interpreter, exits 101, and leaves no object live.
- Every MIR file stays at or under 500 lines.
