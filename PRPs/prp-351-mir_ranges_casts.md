## FEATURE: The experimental MIR lowers `for` over a range and `as` between integers. This becomes milestone 335.

## OBJECTIVE
Programs counting with `for i in a..b` (or `a..=b`) and widening with `as` lower to MIR, run in its interpreter, and match the compiled program in `tests/mir.rs`.

```lugha
fun main(console: Console) {
    let last: i32 = 3;
    let mut total: i64 = 0;
    for i in 0..=last {
        total += (i * i) as i64;
    }
    console.println(total);
}
```
```
$ lughac build --emit=mir squares.la
fn main(_1: Console)
  let _2: i32  // last
  let _3: i64  // total
  let _4: i32
  let _5: i32
  let _6: bool
  let _7: i32  // i
  let _8: i32
  let _9: i64
  let _10: bool
  let _11: ()
bb0: _2 = const 3; _3 = const 0; _4 = const 0; _5 = _2; goto bb1
bb1: _6 = le _4, _5; branch _6 -> bb2, bb3
bb2: _7 = _4; _8 = mul _7, _7; _9 = cast _8 as i64; _3 = add _3, _9; goto bb4
bb3: _11 = call Console.println(_1, _3) -> bb5
bb4: _10 = eq _4, _5; branch _10 -> bb3, bb6
bb5: _0 = const (); return
bb6: _4 = add _4, const 1; goto bb1
```
(The real printout, which the printer's test pins: bb4 is the step block, `continue`'s target; bb6 adds 1.)

## CONTEXT
- Read first: `PRPs/prp-350-mir_playground.md`, `src/mir/lower_control.rs`, `src/mir/lower_expr.rs`; codegen's `for_range` (`src/codegen/control.rs`) and `cast` (`src/codegen/cast.rs`); the checker's `lossless` (`src/check/conversions.rs`).
- Changes: `src/mir/mod.rs` (a `Cast` rvalue), `src/mir/lower_control.rs` (`for` over a range), `src/mir/lower_expr.rs` (`as`), `src/mir/print.rs`, `src/mir/interp.rs`, `src/mir/verify.rs` (the cast's read), and their tests. No driver change.
- Spec: §11 row 335; the `--emit` row's list of what lowers gains `for` over a range and `as` between integers. No language change.
- Decisions: 247 (the MIR beside codegen) covers this; nothing is open.

## REQUIREMENTS

### Must Do
- `[label:] for v in start..end { body }` and `..=`: `start`, then `end`, each evaluated once into a local of the loop's integer type. The loop tests `counter < end` (`<=` for `..=`) at its head, and the body sees `v` as a fresh local copied from the counter. `continue` goes to the step block and `break` to the exit; labels work as for `while`. The step adds 1 to the counter. For `..=` it first leaves when the counter equals `end`, so `0..=255` on a `u8` never overflows, as in compiled code.
- `x as T` between integer types lowers to `_n = cast x as T`. The checker only allows casts that keep every value, so the interpreter keeps the value and changes only its type. Casts to or from floats or `char` stay `unsupported`.
- The verifier treats a cast's operand as a read.
- The interpreter's output matches the compiled program for every case that lowers. `tests/mir.rs` passes, and its count of lowered cases rises.

### Must NOT Do
- No `for … of` over arrays or iterators (needs arrays), no `char` ranges, no float casts.
- No change to codegen, the checker or any build.

## DESIGN
My calls, for review:
- **Lowered as the loop codegen builds, not rewritten into `while` in the AST**, so the MIR shows the same blocks LLVM gets: head, body, step, exit.
- **The loop's type is the one integer type among `start` and `end`**, as codegen picks it. A range of anything else is `unsupported: a range of this type`.
- **`cast` is its own rvalue (`Rvalue::Cast(Operand, IntTy)`)**, printed `cast _8 as i64`. A cast between two identical types, which the checker allows, prints as a cast too, to keep lowering faithful to the source.
- **Compiled loops pause now and then to let other tasks run. The MIR doesn't model that**, since it has no tasks yet.

Security: no external input, no `unsafe`, no new dependency.

## TESTS
- [ ] `src/mir/print.rs`: the OBJECTIVE program's printout, exactly.
- [ ] `src/mir/interp.rs`: `0..5` sums to 10; `0..=255` on a `u8` runs 256 times and stops; an empty range (`5..2`) never runs its body; `continue` and `break` in a range loop, and a labelled `continue` from an inner `while` to an outer `for`; `end` evaluated once (a call printing when it runs); `i8 as i64`, `u8 as u16`, `u32 as i64` keep values, negatives included.
- [ ] `src/mir/lower.rs`: `for x of xs` and `1.5 as i64` are `unsupported` with their spans.
- [ ] `tests/mir.rs`: unchanged, it passes with more cases lowering.

## ACCEPTANCE
- [ ] The OBJECTIVE program prints its MIR and `tests/mir.rs` passes with every lowered case matching.
- [ ] `cargo test --lib mir::` passes; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [ ] Spec (§11 row 335, the `--emit` row), CHANGELOG (Added), TODO (this step done) and `skill/SKILL.md`'s milestone (335) updated.
