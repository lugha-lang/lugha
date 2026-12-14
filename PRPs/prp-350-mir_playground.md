## FEATURE: An experimental mid-level IR beside codegen, step 1: integers and control flow. This becomes milestone 334.

## OBJECTIVE
Lugha gets its own IR (a "MIR": a control-flow graph of basic blocks), built from the checked program next to today's codegen and never on the build path. Step 1 lowers integers, `bool`, `let`, `if`/`while`/`loop`, calls and `return`. Each step adds a printer, a verifier and an interpreter, so later steps (structs, counting, unwinding, then MIR→LLVM) have something to stand on.

```lugha
fun sum_to(n: i64): i64 {
    let mut i = 0;
    let mut s = 0;
    while i < n { s += i; i += 1; }
    s
}
fun main(console: Console) { console.println(sum_to(10)); }
```
```
$ lughac build --emit=mir sum.la
fn sum_to(_1: i64) -> i64
  let _2: i64  // i
  let _3: i64  // s
  let _4: bool
bb0: _2 = const 0; _3 = const 0; goto bb1
bb1: _4 = lt _2, _1; branch _4 -> bb2, bb3
bb2: _3 = add _3, _2; _2 = add _2, const 1; goto bb1
bb3: _0 = _3; return

fn main(_1: Console) -> ()
  let _2: i64
  let _3: ()
bb0: _2 = call sum_to(const 10) -> bb1
bb1: _3 = call Console.println(_1, _2) -> bb2
bb2: _0 = const (); return
```
(The real printout puts `main` first, then the functions in the order they're reached.)
A program using anything not lowered yet prints `unsupported in MIR: <construct>` at its location, with exit code 2, and nothing else changes. `tests/mir.rs` runs every `tests/programs/` case that lowers fully through the interpreter and reports something like `mir: 27 of 498 programs lower; 27 of 27 match`.

## CONTEXT
- Read first: `docs/research/mir.md` (§5 is this plan), `src/codegen/emit.rs` (codegen's input: `Unit`s plus `Checked`), `src/check/checked.rs`, `src/codegen/control.rs`, `src/codegen/arith.rs` and `src/codegen/int_checked.rs` (the overflow panics to match), `src/driver/cli_values.rs` (`Emit`), `tests/support/runner/discover.rs`.
- New files: `src/mir/mod.rs` (types), `src/mir/lower.rs` plus one file per construct (`lower_control.rs`, `lower_expr.rs`), `src/mir/verify.rs`, `src/mir/print.rs`, `src/mir/interp.rs`, each with its tests; `tests/mir.rs`. Changed files: `src/lib.rs` (`pub mod mir`), `src/driver/cli_values.rs` and `src/driver/build.rs` (`--emit=mir`), the new `src/driver/mir_run.rs` (the comparison test's entry point); no new error code (see DESIGN).
- Spec: §11 gets row 334. The CLI section's `--emit` row gains `mir`, marked experimental. No language rule changes.
- Decisions: 14 ("codegen reads the checker's types; no separate typed IR") stays true, because codegen's input doesn't change. The new decision is **247, "An experimental MIR beside codegen"**: it reads the AST and `Checked` like codegen does, feeds only `--emit=mir` and tests, and can be deleted. Nothing it depends on is open.

## REQUIREMENTS

### Must Do
- Types as in `docs/research/mir.md` §5: `Body`, `Local` (`_0` is the return value, parameters come next), `BlockId` (`bb0` is the entry), `Block`, `Statement::Assign`, `Rvalue` (`Use`, `Binary`, `Unary`), `Operand` (`Local`, `Const`), and `Terminator` (`Goto`, `Branch`, `Call`, `Return`, `Panic`). `Retain`/`Release`/`Resume` and the unwind field wait for steps 3 and 4.
- Lowering covers: integer literals of every width; `bool`; `+ - * / %` with codegen's overflow and division-by-zero panics shown as checked ops; comparisons; unary `-` and `!`; `&&`/`||` as branches; `let` and `let mut`, assignment and compound assignment; block values; `if`/`else` as a statement and as an expression; `while`; `loop` with `break` and `continue` (labels included) and `break` with a value; `return`; direct calls to non-generic top-level functions; `main`'s `Console` parameter; and `console.print`/`println` of an integer, a `bool` or a string literal. Every type comes from `Checked` and every callee from `Checked.callees`.
- Anything else stops lowering for that program with `unsupported: <construct>` and the construct's span.
- Verifier, run after every lowering (always, in `--emit=mir` and the tests): every jump names a block that exists, every block is reachable from `bb0`, and every local is assigned on every path before it is read (`_0` before `return`). That each block ends in exactly one terminator is enforced by the `Block` type itself.
- Interpreter: `mir::run(bodies, out) -> Result<i32, Stop>`, `Stop` being `Panic(message)` or `TooLong`. It interprets one block at a time, prints through `out`, matches codegen's overflow and division panics, and gives the exit code a compiled program would (`main`'s `i32` or 0; 101 for a panic). Its calls run on a frame stack kept on the heap with a depth limit, so endless recursion is a stack-overflow panic instead of crashing the test; a step limit gives up on runs too long to interpret, which the comparison counts and doesn't fail.
- `tests/mir.rs`: for each `tests/programs/` case that lowers fully (cases with arguments, input or environment variables are skipped), interpret it and compare stdout and exit code with its `.stdout` and `.exit` files. It prints how many cases lowered and matched, and the ten commonest gaps. A case that lowers but doesn't match fails the test, as does broken MIR. It reaches the front end through `lugha::driver::interpret(path)` (`src/driver/mir_run.rs`), since `mir` can't import the driver.

### Must NOT Do
- Never touch codegen, linking or what any build produces. The MIR is not on the build path.
- No MIR→LLVM yet. That's a later PRP, once steps 2–4 have proved the IR.
- No counting, panics-as-unwinding, `defer`, structs, enums, generics, strings beyond literals in print calls, floats, tasks or channels. Each comes later or stays `unsupported`.
- No new crate.

## DESIGN
My calls, for review:
- **The flag is `--emit=mir`, on `build`, beside `tokens|ast|ir`.** It's marked experimental in `--help` and in the spec's CLI row. It isn't in the skill yet, since a Lugha writer has nothing to do with it; it goes in the skill once it shows something useful, like counting.
- **`unsupported` is not a diagnostic code.** It's an internal error, `unsupported in MIR: <construct>`, with a source location and exit code 2 (changed from 1 during the build: exit 2 is the project's code for a limitation of lughac, 1 for mistakes in the program). The stage is experimental and its gaps will shrink, so it shouldn't take up stable E-codes.
- **Printing is an interpreter intrinsic.** `Console.print`/`println` of an integer, `bool` or literal is interpreted directly instead of running the prelude's `Display` path, which needs interfaces and strings (step 5). The MIR still prints it as an ordinary `call`.
- **Panics are compared by exit code only in step 1.** The message and location on stderr are compared from step 4, when panics become unwind edges.
- **The comparison test only runs the front end and the interpreter, never a compiled program.** It reads the expected `.stdout`/`.exit` files, so it stays fast (about the cost of `lughac check` per case) and needs no `cc`.
- **Each construct gets its own lowering file**, so no file goes over 500 lines as later steps add more.
- **`src/mir/` is a stage after `check` and beside `codegen`.** It never imports `codegen`, and nothing but the driver's emit path and the tests imports it.

Security: no external input beyond what `check` already reads; no `unsafe`; no new dependency; it runs no programs (the interpreter runs inside the test process, not as a child).

## TESTS
- [ ] `src/mir/lower.rs` tests: each construct above lowers to the expected printed MIR, and a struct literal gives `unsupported` with its span.
- [ ] `src/mir/verify.rs` tests: a jump to a missing block, an unreachable block, a local assigned on one path only, and a `return` before `_0` is set are each rejected; the lowered examples pass.
- [ ] `src/mir/interp.rs` tests: `sum_to`, recursion (`fib`), `break` with a value, labelled `continue`, short-circuit `&&` with a call on the right, `i8` overflow panic code, division by zero, `print` of each kind.
- [ ] `src/mir/print.rs` test: the OBJECTIVE's printout exactly.
- [ ] `tests/mir.rs`: the comparison over `tests/programs/`, needing at least one case to lower.
- [ ] `tests/emit_mir.rs` (`tests/cli.rs` is at its 500-line limit): `--emit=mir` prints the MIR with exit 0 and writes nothing; an unsupported program exits 2 naming the construct and its place.

## ACCEPTANCE
- [ ] `lughac build --emit=mir` on the OBJECTIVE's program prints its MIR; `tests/mir.rs` passes with every lowered case matching.
- [ ] No build output changes: the branch's CI is green, `--test programs` included.
- [ ] `cargo test --lib mir::` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; spec (§11 row 334, the `--emit` row, Changes since), DECISIONS.md 247, CHANGELOG (Added, experimental), TODO (step 1 done; steps 2–6 listed), CLAUDE.md's commands and layout lines updated; `skill/SKILL.md` milestone set to 334.
