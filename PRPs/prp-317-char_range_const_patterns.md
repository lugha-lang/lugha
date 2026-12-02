## FEATURE: `match` tests characters, ranges and constants: `'a'`, `'0'..='9'`, `== NEWLINE`; a milestone of v18

**Status:** approved 2026-12-02. Asked for by the user (2026-12-02): `match ch { … }` can't be written without guards today, and a constant's name in a pattern silently binds.

## OBJECTIVE
A lexer's inner loop is written as a `match`, with no guards:

```lugha
const NEWLINE: char = '\n';
const TAB: char = '\t';

fun kind(ch: char): string = match ch {
    == NEWLINE => "newline",
    == TAB | ' ' => "space",
    '0'..='9' => "digit",
    'a'..='z' | 'A'..='Z' | '_' => "letter",
    _ => "other",
};

fun status(code: i64): string = match code {
    200..=299 => "ok",
    300..400 => "redirect",
    404 => "not found",
    400..=499 => "client error",
    _ => "server error",
};
```

And the mistake that compiles today is refused:

```
error[E0468]: `LIMIT` is a constant, so this pattern would match anything
  = help: to test against it, write `== LIMIT`; to bind a new name, rename it
```

## CONTEXT
- **Read first:** the spec's section 3 (the `alternative` grammar), section 4's "`match`" (exhaustiveness, unreachable arms, bindings), "Conditional patterns", "Constants" (section 6: computed before `main`, never while compiling); `src/parser/pattern.rs`, `src/check/patterns.rs` (`single`, `binding`, `Ctor`), `src/check/usefulness.rs`, `src/check/or_patterns.rs`, `src/codegen/patterns.rs` (`is_flat`, `match_chain`), `src/codegen/equality.rs` (`equal`), `src/check/consts.rs`.
- **Changes:** the lexer (`..=`), the AST (`PatternKind::Char`, `Range`, `Const`), the parser, the checker (typing, E0468 for constants, usefulness over intervals), codegen (char cases in the flat switch; range and constant tests in the chain), the formatter, `--emit=ast`, `docs/errors/` (E0468 widened, two new pages), the spec, CHANGELOG, `skill/concepts/04-match-and-patterns.md`, the VS Code grammar if it needs `..=`.
- **Decisions:** IMP-02 / OPN-09 (a bare name in a pattern is always a binding) stand: a constant gets its own spelling, `== NAME`, rather than a bare name that tests. Decision 212 (nothing evaluated while compiling) shapes the exhaustiveness rules below. No open decision applies.

## REQUIREMENTS

### Must Do
- **Character literals as patterns:** `'a'`, `'\n'`, `'\u{e9}'`, anywhere a pattern goes (top level, payloads, tuples, or-patterns, conditional patterns). A `char` match needs `_` or a binding, as integers and strings do.
- **Range patterns** on integers and characters, both bounds literal: `a..=b` (inclusive) and `a..b` (half-open, as in loops). Negative bounds are fine: `-9..=-1`.
- **Constant patterns:** `== NAME` or `== m.NAME`, where the name is a constant. It matches when the value `==` the constant. Allowed at any depth: `.Some(== LIMIT)`, `(== NEWLINE, _)`.
- **A bare name that names a constant in scope is E0468** in the patterns that test: `match` arms, `if let`, `while let`, `let … else`. Help points to `== NAME`.
- **Exhaustiveness:** unchanged in effect. Integers and characters are never covered without `_` or a binding, even by ranges that span the type. A `== NAME` arm counts as a guarded arm: it never makes a match complete.
- **Unreachable arms (W0102):** a literal or range already covered by earlier unguarded literals and ranges together is W0102 (`'e'` after `'a'..='z'`; `5..=7` after `0..=5 | 6..=9`). A `== NAME` arm is W0102 only after `_` or a binding.
- **Errors:**
  - a range whose bounds give no value (`9..=0`, `5..5`): **E0516**;
  - a range or `char` pattern on a value of another type, or bounds of two types (`'a'..=9`): E0403;
  - a bound out of the type's range (`0..=300` on a `u8`): the existing out-of-range error;
  - `==` followed by anything but a constant (a local, a function, a literal): **E0517**, with help: a guard compares with anything;
  - a constant of another type than the slot: E0403; a type without `==`: E0404.
- **Docs:** section 3's grammar, section 4's "`match`", §11 row, "Changes since v16", CHANGELOG, the error pages, the skill's match page.

### Must NOT Do
- **`..=` in loops** (`for i in 0..=n`): the user's call, a later change.
- **Open-ended ranges** (`5..`, `..=9`): ranges have both bounds.
- **Constants as range bounds** (`0..=MAX`): the checker can't know their values (decision 212), so it couldn't check emptiness or W0102.
- **Locals after `==`:** a pattern compares against what the program declared as fixed; a local is a guard's job (`c if c == stop`).
- **`name @ pattern`:** when the scrutinee is a name, it is already the binding; a later change if programs need it.
- **Struct patterns and `f64` literal patterns:** out of this PRP (the second stays an open question in section 12).
- **Exhaustive integer ranges:** no match on `u8` is complete without `_`; the spec's rule stays.

## DESIGN
- **Lexer:** `DotDotEq`, `..=`; `1..=9` lexes as `1` `..=` `9`, as `1..9` does today.
- **AST:** `PatternKind::Char(char)`, `PatternKind::Range { lo, hi, inclusive }` with `lo`/`hi` as literal bounds (integer with sign, or char), `PatternKind::Const(Path)`. Sexp forms `(char 'a')`, `(..= 0 9)`, `(.. 0 9)`, `(== NAME)`.
- **Checker:** a char literal is `Ctor::Int` over its scalar value, typed as `char`, so duplicates and coverage reuse the integer code. Literals and ranges become intervals (`Ctor::Range(lo, hi)`, a literal being a one-value interval); usefulness splits the intervals of a column into disjoint pieces before specialising, the standard way, and keeps the type's signature open so `_` stays useful. `== NAME` checks as a guarded arm: it produces `Pat::Wild` for typing bindings in its arm and is left out of the coverage rows, as guarded arms are. E0468 for constants: `binding` also asks whether the name resolves to a constant, only for patterns that test.
- **Codegen:** char literals join the flat `switch` (`i32` cases). A range is `lo <= v && v <= hi` (or `< hi`), signed or unsigned by the type; `is_flat` is false for range and constant arms. `== NAME` reads the constant and calls `equal`, as `==` does.
- **Diagnostics:** E0516 "this range matches nothing" (label: `9 is above 0`); E0517 "only a constant may follow `==` in a pattern". E0468's page gains the constant case. Codes are the next unused; checked again before code, as other sessions may claim them.
- **Breaking:** a program binding a constant's name in a testing pattern stops compiling. Every such program was already wrong (the arm matched everything).
- **Decisions made in discovery (mine, for review):**
  1. **`== NAME`, not `^NAME`:** `==` already means equality, and `^` is exclusive or.
  2. **Both `..` and `..=` in patterns:** `..` means half-open, as in loops; `..=` is what characters need. Loops stay as they are (the user's call).
  3. **Only literal bounds and only constants after `==`:** the checker must know range bounds to report E0516 and W0102; constants are fixed for the run, locals aren't.
  4. **Integer and char matches stay open:** `_` is always needed, so no rule of the spec changes, and W0102 never fires on a `_` that the rules require.
  5. **E0468 widened, not a new code:** its meaning is "a bare name that would match anything instead of testing", which is exactly this.
  6. **Only testing patterns get the constant error:** plain `let`, `for` and parameters may still shadow a constant, as the spec allows.
  7. **No `@` bindings** in this PRP.

## TESTS
- [ ] `src/lexer`: `1..=9`, `'a'..='z'`.
- [ ] `src/parser/pattern.rs`: each new form, nested and in or-patterns; `==` without a name is E0201.
- [ ] `src/check/patterns.rs`: char, range and constant patterns type; E0516 (inclusive and half-open), E0517, E0403 (mixed bounds, char on `i64`), E0404, out of range on `u8`; E0468 for a constant in a `match`, `if let` and `let … else`, but not in a plain `let`.
- [ ] `src/check/usefulness.rs`: W0102 for a literal inside an earlier range and a range covered by two earlier ones; none for partial overlap; `_` after `0..=255` on `u8` isn't W0102 and is required.
- [ ] `tests/programs/patterns/chars_ranges_consts/`: the objective's program and its stdout; a range at the edges of `i64` and `u64`; `if let '0'..='9' = ch`; `.Some(== LIMIT)`; a `string` constant; rejected programs with their `.stderr`.
- [ ] `tests/explain.rs` covers the new pages; the formatter keeps each form as written.

## ACCEPTANCE
- [ ] The objective's program prints what it says; the `LIMIT` mistake is E0468.
- [ ] `cargo test --lib`, `--test programs`, `--test explain` and the formatter's tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec, CHANGELOG, error pages and the skill updated.
