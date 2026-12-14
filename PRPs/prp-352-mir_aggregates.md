## FEATURE: The experimental MIR lowers structs, enums, `Option`, tuples, arrays and patterns (`match`, `if let`, `while let`, `let … else`), still without counting. This becomes milestone 336.

## OBJECTIVE
Programs built from data, not just integers, lower to MIR, run in its interpreter, and match the compiled program in `tests/mir.rs`. Struct literals (68 cases) and arrays (60) are today's two largest gaps, and `let … else` (32) is fifth.

```lugha
enum Shape { Square(i64), Rect(i64, i64) }
struct Box { shape: Shape, count: i64 }

fun area(s: Shape): i64 = match s {
    .Square(n) => n * n,
    .Rect(w, h) => w * h,
};

fun main(console: Console) {
    let boxes = [Box { shape: Shape.Square(3), count: 2 }, Box { shape: Shape.Rect(2, 5), count: 1 }];
    let mut total = 0;
    for b of boxes { total += area(b.shape) * b.count; }
    console.println(total);
}
```
```
fn area(_1: Shape): i64
  let _2: i64  // n
  let _3: i64
  let _4: i64  // w
  let _5: i64  // h
  let _6: i64
bb0: switch variant _1 -> [Square: bb1, Rect: bb2]
bb1: _2 = _1.Square.0; _3 = mul _2, _2; _0 = _3; goto bb3
bb2: _4 = _1.Rect.0; _5 = _1.Rect.1; _6 = mul _4, _5; _0 = _6; goto bb3
bb3: return
```
(Illustrative. The printer's test pins the real printout.)

## CONTEXT
- Read first: PRP-350 and PRP-351; `src/mir/`; codegen's `construct.rs`, `array.rs`, `matching.rs`, `or_patterns.rs` and `stmt.rs` (`let … else`); the checker's `Checked.structs`, `.enums`, `.through_index` and `.collections`; `src/ast/pattern.rs`.
- Changes: `src/mir/mod.rs` (types, places), `src/mir/lower*.rs` (new files `lower_data.rs` for literals, fields and indexing, and `lower_match.rs` for patterns), `print.rs`, `verify.rs`, `interp.rs` (likely split: `interp_eval.rs`), their tests. No driver change.
- Spec: §11 row 336; the `--emit` row's list grows. No language change.
- Decisions: 247 covers it; nothing is open.

## REQUIREMENTS

### Must Do
- **Types:** the MIR's `Ty` gains structs and enums by key with their type arguments (generic types included, as the checker resolved them), `Option<T>`, tuples and arrays.
- **Places:** an assignment writes to, and an operand reads from, a *place*: a local followed by projections, `.field` (by index, printed by name), `[index]` (an index local) and `.Variant.n` (a payload, read only after a test chose the variant). `p.x = v`, `a[i] = v`, `a[i].x += 1` and `t.0` work through places.
- **Values:** struct literals (`..base` included), enum constructors (`E.V(..)`, `E.V`, `Some(x)`, `None`), tuples, array literals and `[value; count]` (a negative count panics), `.len` of an array.
- **Indexing:** reading or writing `a[i]` panics when `i` is out of bounds, as compiled code does.
- **`for v of xs`** over an array: `xs` evaluated once, then an index loop like a range's.
- **Patterns** in `match` (with guards), `if let`, `while let` and `let … else`: wildcard, binding, integer and `bool` literals, integer ranges, variants (`.V(..)` and `E.V(..)`, `Some`/`None`) nested to any depth, tuples, struct patterns (`..` included) and `|`. Each arm tests in order and goes to the next arm on failure. Bindings are copies.
- **New terminators:** `switch variant` (one target per variant tested), and `unreachable` after an exhaustive set of arms. The verifier allows `unreachable`, and the interpreter treats reaching one as a bug in lughac.
- **Value semantics** in the interpreter: assigning or passing an aggregate copies it, which is what compiled code's copy-on-write shows a program.
- **Printing** stays integers, `bool` and literals: a struct or enum is printed through `Display` or `debug`, which waits for interfaces and strings.

### Must NOT Do
- No counting (`retain`/`release`): next step.
- No strings beyond literals in print calls, no `==` on structs, enums or arrays (it goes through the prelude's `Eq`), no methods (`impl` blocks) or generic functions, no `Ref`/`Weak`, no maps or sets, no `for … of mut`, no growable arrays' `push` (prelude, generic).
- No string, `char`, constant or type patterns.
- No change to codegen, the checker or any build.

## DESIGN
My calls, for review:
- **Places with projections, as in Rust's MIR**, not loads and stores through pointers. The MIR stays a value language, and the next step can put `retain`/`release` on places.
- **Patterns lower arm by arm, each a chain of tests**, not into a decision tree. That's simpler, it matches the order arms are written in, and the result is the same. A decision tree is an optimisation for later.
- **Indexing panics inside the read or write**, as arithmetic does, instead of an explicit bounds check. When unwinding lowers, each panic site gets its edge.
- **A variant test is `switch variant`** over the variants an arm can match, with a fall-through target for the rest. `Option` is an enum with `Some` and `None` here.
- **`if let`, `while let` and `let … else` share the match lowering**, so all four get the same patterns.
- **Through-index writes** (`g[i].x = v` on a type with `index`/`set_index`) and brace collections (`Map { … }`) go through methods and stay `unsupported`.
- **Files:** the new code goes in `lower_data.rs` and `lower_match.rs`, and the interpreter splits if it passes 500 lines.

Security: no external input, no `unsafe`, no new dependency.

## CHANGES DURING THE BUILD
- **`|` between patterns that bind names** stays `unsupported`; `|` without bindings works. Alternatives binding the same names need shared locals, left for later.
- **The interpreter shares an aggregate's parts until one is written** (copy on write, `Rc::make_mut`) and **lets go of nested values with a worklist**. Copying everything made `list = List.Cons(1, list)` quadratic, and dropping a million-node list recursed past the test thread's stack (`runtime/long_chains/free_list.la`).
- **The interpreter's stack is measured in bytes**, not frames: each body gets an estimated `frame_bytes` (its locals' sizes from the checker's types, plus 32), and the stack overflows past 8 MiB, a 64-bit task's stack. Counting 200,000 frames of `big_frame_overflow.la`'s 200 KB each ran out of memory.
- **`Stop::Bug`**: reaching `unreachable`, or a projection that doesn't fit its value, is a bug in lughac, and `tests/mir.rs` fails on it as on broken MIR.
- **A safety copy is skipped** when the value sits in a temporary assigned once (a `temp` or a call's result), or when what follows only reads fields, elements or arithmetic of names.
- **Messages:** a method call reads `a method call`; a literal leaving out fields (a union's, or an empty `Map {}`) reads `` a `T` literal leaving out fields ``.
- **`tests/emit_mir.rs`'s unsupported example** became a closure, since struct literals lower now.

## TESTS
- [ ] `src/mir/print.rs`: the OBJECTIVE program's printout.
- [ ] `src/mir/interp.rs` (or its split): struct literal and field read; `..base`; field and nested element assignment (`a[i].x += 1`); copying a struct or array then changing the copy leaves the original; tuple fields; enum construction and `match` with payloads, nested variants, guards, `|`, ranges and wildcards; `Option` with `Some`/`None`; a recursive enum (a list summed by recursion); `if let`, `while let`, `let … else` taking its `else`; `for … of` over an array; `.len`; an out-of-bounds index and a negative repeat count panic (101).
- [ ] `src/mir/verify.rs`: `unreachable` is accepted; a local bound only in one arm and read after the match is rejected.
- [ ] `src/mir/lower.rs`: `==` on structs, a method call and a string pattern are `unsupported` with their spans.
- [ ] `tests/mir.rs`: passes with every lowered case matching, and more cases lowering.

## ACCEPTANCE
- [ ] The OBJECTIVE program lowers and prints `28`, as the compiled one does; `tests/mir.rs` passes.
- [ ] `cargo test --lib mir::` passes; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; every file stays at or under 500 lines; the branch's CI is green.
- [ ] Spec (§11 row 336, the `--emit` row), CHANGELOG (Added), TODO (this step done) and `skill/SKILL.md`'s milestone (336) updated.
