## FEATURE: `for i in 0..=n` and W0109 for a conditional pattern that always matches; a milestone of v18

**Status:** approved by the user (2026-12-02). Asked for by the user (2026-12-02), from the follow-ups to character, range and constant patterns: `..=` works in patterns but not in loops, and TODO.md lists a warning for an irrefutable `if let`.

## OBJECTIVE
A loop says where it stops, both ends included, and reaches the top of a type without overflowing:

```lugha
fun main() {
    let n = 3;
    for i in 1..=n { debug(i); }              // 1 2 3
    let top: u8 = 254;
    for b in top..=255 { debug(b); }          // 254 255, no overflow panic
    for i in 5..=4 { debug(i); }              // nothing
}
```

And a conditional pattern that can't fail is pointed out, instead of passing silently:

```
warning[W0109]: this pattern always matches
 --> main.la:3:12
  |
3 |     if let (a, b) = pair { … } else { … }
  |            ^^^^^^ always matches, so the `if` is always taken
  |
  = help: a plain `let p = e;` binds the same names; drop the `if` and any `else`
```

## CONTEXT
- **Read first:** the spec's section 3 (`for_stmt`, `..=` in the tokens), section 4's "`match`" (irrefutable `let`/`for`, E0433), section 5's "Conditional patterns" and "for over a range" (the desugaring); `src/parser/stmt.rs` (`for_stmt`), `src/ast/mod.rs` (`ForIter`), `src/check/stmt.rs`, `src/check/conditional.rs`, `src/check/tuples.rs` (the E0433 check of every value matched), `src/codegen/stmt.rs` (`for_range`), `src/codegen/hoist_scan.rs`, the formatter's `for`, `src/parser/sexp/`.
- **Changes:** the AST (`ForIter::Range` gains `inclusive`), the parser, the checker (W0109), codegen (the inclusive loop), the formatter, `--emit=ast`, `docs/errors/W0109.md` and `src/explain.rs`, the spec, CHANGELOG, `skill/` (the loops page and the conditional patterns page).
- **Decisions:** M33 (DECISIONS.md) allowed an irrefutable conditional pattern "silently"; this keeps it allowed and adds a warning, so M33's entry gains a line saying so (the user listed the warning in TODO.md). No open decision applies.

## REQUIREMENTS

### Must Do
- **`for i in a..=b`**, with or without the header's parentheses: `i` runs from `a` to `b`, both included; empty when `a > b`. The rules of `a..b` hold: same integer type for both ends, each evaluated once, before the first iteration, `i` fresh and immutable each time, `break`, `continue` and labels as in any loop.
- **No overflow at the top:** `for b in 250..=255` on a `u8` and `for i in (MAX - 1)..=MAX` on `i64` run their last iteration and stop; the loop never computes `b + 1` past the end.
- **W0109** when the pattern of an `if let`, a `while let` or a `let … else` matches every value of its scrutinee's type (a binding, `_`, a tuple of them, the only variant of an enum, or-patterns covering every variant), judged as E0433 judges a plain `let`. Each form has its own help:
  - `if let`: write `let p = e;` (and drop the `else`, if any);
  - `while let`: write `loop { let p = e; … }`;
  - `let … else`: drop the `else`.
- No W0109 for a scrutinee whose type is unknown after an error.
- **Docs:** the spec (section 3's grammar, section 5's conditional patterns and range loop with its desugaring, the error table, §11 row, "Changes since v16"), CHANGELOG, the W0109 page, the skill.

### Must NOT Do
- **`name @ pattern`:** the user's call (2026-12-02): left out until a program needs it; `@` stays reserved for decorators.
- **Ranges as values** (`let r = 0..=9;`, `r.contains(x)`), steps (`step_by`), counting down, and open ends (`0..`): out of scope; a range is still part of the `for` syntax only.
- **W0109 for `match`:** a `match` whose one arm always matches is legal and common (`match t { (a, b) => … }`); W0102 already covers arms after it.
- **Errors instead of warnings:** an always-matching conditional pattern still compiles, as M33 said.

## DESIGN
- **AST:** `ForIter::Range(Expr, Expr)` becomes `ForIter::Range { start, end, inclusive: bool }`. Sexp `(for i (..= a b) …)` beside today's `(.. a b)`.
- **Parser:** after `in`, the first bound, then `..` or `..=`; anything else is E0201 expecting "`..` or `..=`".
- **Checker:** unchanged for loops but for the field. W0109: after an `if let`, `while let` or `let … else` pattern is typed, ask the E0433 helper (`tuples.rs`) whether it matches every value; if so, report W0109 at the pattern, with the form's help. The warning goes on the pattern, never on the scrutinee.
- **Codegen:** the inclusive loop is
  ```
  {
      let __end = b;
      let mut __i = a;
      if __i <= __end {
          loop {
              let i = __i;
              body               // `continue` goes to the test below
              if __i == __end { break; }
              __i += 1;
          }
      }
  }
  ```
  so the last value is reached without adding past it. Signed or unsigned comparisons by the type, as the half-open loop's are.
- **Formatter:** keeps `..=` as written.
- **Diagnostics:** W0109 "this pattern always matches", the label "always matches", the help per form. The code is the next unused one (W0108 is the last), checked again before code.
- **Breaking:** none. Programs that compiled still do; one with an always-matching `if let` now prints a warning.
- **Decisions made in discovery (mine, for review):**
  1. **One PRP for both:** each is small and both come from the same follow-up list.
  2. **The top-of-type case is defined, not a panic:** `0..=255` on a `u8` is the obvious way to visit every byte, so it must work.
  3. **A warning, not an error,** and only for the three conditional forms, each with help that says what to write instead.
  4. **W0109 reuses E0433's check,** so "always matches" means the same thing for `let (a, b) = t;` and `if let (a, b) = t`.
  5. **Ranges stay syntax of `for`,** not values: making them values is a larger design (a type, methods, `contains`) for its own PRP.

## TESTS
- [ ] `src/parser`: `for i in 1..=n`, `for (i in 0..=9)`; `for i in 0 9` is E0201 naming both.
- [ ] `src/check`: W0109 for `if let x = e`, `if let (a, _) = t`, `while let x = e`, `let x = e else { … }`, an or-pattern covering an enum; none for `if let .Some(x) = o`, `let .A = e else`, a scrutinee of an unknown type, and a `match` with one catch-all arm.
- [ ] `src/formatter`: `..=` in a loop kept as written.
- [ ] `tests/programs/control/inclusive_ranges/`: the objective's program and its stdout; `0..=255` on a `u8`, `(MAX - 1)..=MAX` on `i64` and `u64`, `5..=4`, `continue` and `break` in an inclusive loop, a label.
- [ ] `tests/programs/patterns/always_matches/`: each form's warning in `.stderr`, the program still running.
- [ ] `tests/explain.rs` covers W0109's page.

## ACCEPTANCE
- [ ] The objective's program prints what it says; the warning reads as shown.
- [ ] `cargo test --lib`, `--test programs`, `--test explain` and `--test skill` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI run is green.
- [ ] Every `pub` item documented; the spec, CHANGELOG, W0109's page, DECISIONS.md's M33 line and the skill updated.
