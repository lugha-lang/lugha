## FEATURE: The experimental MIR unwinds: a panic leaves each frame through cleanup blocks that release what it holds, `panic(msg)` and `e?` lower, and a panicking run is checked for leaks like any other. This becomes milestone 339.

## OBJECTIVE
Today a panic in the interpreter simply stops the run, and the leak check is skipped. A compiled program does more: "a panic unwinds its task: frame by frame, each … lets go of what it holds" (spec §5, Panics). That cleanup is exactly what codegen's landing pads do, and the MIR should show it and have it checked.

```lugha
fun check(n: i64): i64 {
    if n > 2 { panic("too big"); }
    n
}

fun main(console: Console) {
    let names = ["a" + "b", "c"];
    for i in 0..5 {
        let label = names[0] + "!";
        console.println(check(i));
        console.println(label);
    }
}
```
prints `0`, `ab!`, `1`, `ab!`, `2` and `ab!`, then panics and exits 101. Its MIR (abridged):
```
bb4 (unwind bb9): _9 = concat _3[_8], const "!"; _10 = call check(_7) -> bb5
bb9: release _9; release _3; resume
fn check(_1: i64): i64
bb1: panic const "too big"
```
`bb9` is the cleanup for a panic in `check`: `label` (`_9`) and `names` (`_3`) are released before the panic goes on to `main`'s caller. The interpreter follows the same path and finds no object left live.

## CONTEXT
- Spec §5, Panics: a panic prints its message and unwinds; in `main`'s own body the program ends with 101. Spec §8, Unwinding: "the calls made directly in it that may unwind … get a landing pad if the frame then holds anything to clean up … the frame's releases — then `resume`."
- Spec §4, `?`: `e?` on an `Option` or a `Result` gives the `Some` or `Ok` payload, or returns `None`, or `Err(e)` built in the function's own `Result` type (`src/codegen/results.rs`).
- `Result` already reaches the MIR as an ordinary enum (`Ok` first, then `Err`).
- What can panic in the MIR: integer `+ - * / %` and `neg` (overflow, division by zero), an index (out of bounds), `[v; n]` (a negative count), a call (whatever the callee panics with, and a stack overflow), and `panic(msg)`.

## REQUIREMENTS
1. **Unwind edges.** Each block may name an unwind block: a panic in any of its statements or its call goes there. A block without one holds nothing that needs letting go of when it panics. A new terminator, `resume`, ends a cleanup block and passes the panic to the caller.
2. **The counting pass makes the cleanup.** At each place that can panic, what is held is the owned locals live just before it. Blocks are split so that every place that can panic within one block holds the same locals. Each distinct set gets one cleanup block (`release …; resume`), shared by every block that needs it.
3. **`panic(msg)`** lowers to a terminator, `panic <operand>`. Control leaves there, as after a `return`, and it unwinds like any panic.
4. **`e?`** on `Option` and `Result` lowers to a variant switch. The passing side reads the payload. The failing side builds the function's own `None` or `Err(payload)` in `_0` and returns, so the counting pass releases what that early return leaves, as it does for any `return`.
5. **Interpreter.** A panic in a statement, a call or a `panic` terminator jumps to the block's unwind block, or leaves the frame when there is none. `resume` leaves the frame and goes on in the caller through the unwind block of the call that failed. When `main`'s frame is left, the run ends with exit 101 and the same leak check as a normal return.
6. **Verifier.** Unwind blocks count as reached. What is held at every place in a block that can panic must be the same, and it is what the unwind block starts with. At `resume`, nothing is held. `_0` is never held there: a panicking frame returns nothing.
7. **Printer:** a block with an unwind block prints `bb4 (unwind bb9): …`. The new terminators print `resume` and `panic const "too big"`.
8. **Out of scope, and still unsupported where reached:** `defer` (the next step: deferred code on every exit, unwinding included); comparing panic messages and locations on stderr (it needs source positions in the MIR); `unwrap` and `expect`, which are method calls.

## DESIGN
- **Types:** `Block::unwind: Option<BlockId>`, `Terminator::Resume` and `Terminator::Panic(Operand)`. `successors()` includes the unwind block, so reachability, renumbering and liveness see it.
- **The counting pass** (`count.rs`) gains a step after it adds releases, in a new `src/mir/unwind.rs`. It walks each block forward, keeping what is live before each statement. At every place that can panic it computes the held set, splits the block where that set changes, and points each piece at the cleanup block for its set. A held set that is empty means no unwind block.
- **Lowering:** `panic(msg)` in `lower_expr.rs`. `e?` goes in `lower_match.rs`, next to the other variant tests.
- **The interpreter:** `Frame` remembers the unwind block of the call it waits on, and the run loop turns a `Stop::Panic` into unwinding.

My calls, for review:
- **Cleanup comes from the counting pass, not the lowering,** because it is made of releases, which only the pass knows. When `defer` arrives, the lowering will name an unwind block that runs the pending defers and then resumes, and the pass's release blocks will jump there instead of resuming.
- **Blocks split at a place that can panic only when what is held changes,** rather than making every checked operation a terminator, as Rust's MIR does with `Assert`. Most integer arithmetic holds nothing new, so blocks stay long and the printout stays readable.
- **A panicking `main` is leak-checked too.** Compiled code lets go of everything a frame holds as it unwinds, so the check catches a cleanup block that forgets something.

## CHANGES DURING THE BUILD
- **Blocks are renumbered in the order control reaches them** after the cleanup is added: ordinary edges first, unwind edges after. So a split-off block follows the block it came from, and cleanup blocks come last (`src/mir/unwind.rs::renumber`).
- **A place that can panic is decided in one place,** `unwind::may_panic`. The counting pass, the definite-assignment check and the ownership check all use it. A `retain` or `release` through an index counts, since its bounds check can fail.
- **Definite assignment follows an unwind edge** with what was assigned at the block's first place that can panic. Every later place has assigned more, and the cleanup only releases what was held at all of them.
- **The interpreter's run loop** now runs one block per step through `Run::block`, which reports how the block ended (`Next`, `Exit`, `Resume`). A `Stop::Panic` from a statement, a call, a stack overflow or `panic` starts unwinding in one place. A second panic while unwinding ends the run at once, as in compiled code.
- **Results:** 65 of 498 cases lower, up from 63, and all 65 match. Every case that panics now passes the leak check.

## TESTS
- Interpreter: a panic deep in calls releases each frame's values (no leak, exit 101); a panic in arithmetic, an index and a negative repeat inside a loop holding strings; `panic(msg)`; `?` on `Option` and `Result`, passing and failing, with values held at the early return; output printed before a panic is kept.
- Verifier: accepts the pass's cleanup. Rejects a block whose places that can panic hold different sets, a cleanup that resumes still holding something, and an unwind block that releases something not held.
- Printer: the OBJECTIVE program's MIR, pinned.
- `tests/mir.rs`: cases that panic now pass the leak check. More cases lower, since `panic` and `?` were gaps, and all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints `0`, `ab!`, `1`, `ab!`, `2` and `ab!` and exits 101 through the interpreter, with no object left live.
- Every MIR file stays at or under 500 lines.
