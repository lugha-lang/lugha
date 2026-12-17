## FEATURE: `--via=mir` compiles debug forms (`x.debug()`, `debug(x)`) and `mut` parameters and arguments (`mut self` among them).

This becomes milestone 372.

## OBJECTIVE
`--via=mir` builds 127 suite programs. With arrays done, two gaps block the most programs that need nothing bigger, like interfaces or tasks: debug forms (47 programs give `not compiled from the MIR yet: debug forms` first) and `mut` (24 give `` `mut` arguments ``, and more `` `mut` parameters ``). Both are small given what codegen already has.

```lugha
struct Tally { name: string, hits: i64[], open: bool }

enum Shape { Dot, Box(i64, i64) }

fun record(mut t: Tally, n: i64) {
    t.hits.push(n);
    if n > 9 { t.open = false; }
}

fun main(console: Console) {
    let mut t = Tally { name: "a", hits: [], open: true };
    record(mut t, 3);
    record(mut t, 12);
    console.println(t.debug());
    let shapes = [Shape.Box(2, 3), Shape.Dot];
    console.println(shapes.debug());
    console.println([Some('x'), None].debug());
    record(mut t, 4 / (t.hits.len - 2));
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir tally.la
Tally { name: "a", hits: [3, 12], open: false }
[Box(2, 3), Dot]
[Some('x'), None]
panic: division by zero at tally.la:1:1
rc: … 0 live
$ echo $?
101
```

**Measured before writing:** with debug forms and `mut` taken off the gap list, 38 more suite programs have no gap left, so about 165 in all. What's next behind them: a number's built-in methods (29 programs), function values (28), constants (12), and then interfaces (92) and scopes (65).

## CONTEXT
- **Read first:**
  - `src/mir/mod.rs`: `Body::mutable` (the parameters taken `mut`, each holding "the caller's value, lent for the call", given back at the end) and `Terminator::Call::mutable` (the arguments passed `mut`);
  - `src/mir/interp.rs`: `lent` and `give_back` (written back on return and on unwind) and `interp_place.rs`'s `lend` (each array and box on the way made the caller's own first);
  - `src/mir/rvalue.rs`: `Rvalue::Debug(operand, ty, shapes)`;
  - `src/codegen/printing.rs`: `part`, the debug form of a value of any type, through generated helpers;
  - `src/codegen/declare.rs`: `arg_type`, where a `mut` parameter is a pointer to its caller's place;
  - `src/codegen/from_mir/` and `tests/mir_build.rs`.
- **Changes:** `src/codegen/from_mir/`: `gaps.rs`, `mod.rs` (declarations), `body.rs` (parameter slots, call arguments), `values.rs` (`Debug`), tests; `tests/mir_build_counted.rs`.
- **Spec:** no language change. The spec gets a §11 row 372, a "Changes" line, and the `--via` row of the CLI table.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **`debug`:** `Rvalue::Debug(v, ty, _)` is codegen's `part(v, ty)`. That gives the same text codegen gives for numbers, strings and chars (quoted), `()`, structs, tuples, enums, `Option`, arrays and `Ref`s, including a type's own `impl Debug`, which codegen's helpers call. The result is a new string, owned, as the MIR's is.
- **`mut` parameters:** a body's `mutable` parameter is declared as a pointer, as codegen declares a `mut` parameter. The callee uses that pointer as the local's slot, so it reads and writes the caller's place directly.
- **`mut` arguments:** a call's `mutable` argument passes the address of the caller's place, reached in write mode. Each array on the way is made the caller's own first, as the MIR's `lend` says.
- **Nothing to give back.** The callee writes the caller's place in place, so the place holds the parameter's last value on return and on unwind alike, as the MIR's `give_back` leaves it. No landing pad is added.
- **A place whose value is held differently inside a struct or array** stays a gap: `` a `mut` argument held as a byte ``. That is a `bool` field or element (a byte there, a 1-bit value in a local), or an `Option` of a C handle. The pointer would show the callee the wrong form.
- **Gaps stay gaps:** `mut` arguments through a function value or an interface value, a write through a boxed payload, interfaces, closures, scopes, tasks, channels, constants and a number's built-in methods.
- **The sweep** builds, runs and compares as now, with its counting and copy checks.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints.
- No change to the MIR. A MIR build that prints a different debug form or loses a `mut` write is a bug: in the MIR if the MIR is wrong, else in this path. It is fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **The callee's slot is the caller's place, not a copy given back.** The MIR describes lending as moving the value in and writing it back on return or unwind. In compiled code that would need a landing pad in every function with a `mut` parameter, just to write it back on unwind. Aliasing gives the same result: while the call runs, the caller can't look at its place, and nothing else can reach it, because the arrays on the way were made the caller's own before the call. It is also what codegen does.
  2. **`debug` ignores the MIR's `shapes`.** They are how the interpreter prints a type's fields and variants. Codegen's helpers read the same from the checker's tables, and the sweep compares the output with the compiled program's. (Reversed during the build: see CHANGES DURING THE BUILD.)
  3. **A `mut` argument held as a byte is a gap, not a copy.** Copying a `bool` field into a temporary and back would bring back the unwind problem of call 1, for a rare case. I'll count how many suite programs it stops and record that here.
- **Security:** none. No `unsafe`, no dependency, no new input.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a `mut` parameter is declared `ptr`, and the callee stores through it;
  - a `mut` argument passes the caller's slot, and an array field on the way is made the caller's own first;
  - `x.debug()` calls the same helper codegen calls;
  - a `mut` argument that is a `bool` field is a gap with its message.
- [x] Integration tests (`tests/mir_build_counted.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 101, `0 live`;
  - a `mut` call that panics midway leaves the caller's place with what the callee wrote before the panic, shown by a `defer` in the caller;
  - `mut self` on a struct holding an array shared with another variable: the other variable is unchanged.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 165 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen::from_mir mir::`, `--test mir_build --test mir_build_counted --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 372, "Changes" line and `--via` row; CHANGELOG; TODO (this slice off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Debug forms are built from the MIR's shapes, not codegen's `part`** (judgement call 2 reversed). Codegen's helpers call the derived `Debug` methods it compiles from the syntax tree, which a MIR build doesn't have: every struct printed `<union>`. `from_mir/debug.rs` builds one function per struct, enum, `Option`, array and box type from the shapes, quoting strings and chars through the runtime and cutting a box already being printed to `Ref(…)` with the runtime's stack, as codegen's do. A debug form reaching an interface, function, task or channel is a gap (`the debug form of a value of type …`).
- **Joining arrays is a gap** (`joining arrays`). The MIR's `Concat` joins arrays too, which no program reached before debug forms opened them up; `concat.la` crashed. Codegen joins arrays through the prelude's `$concat` instance, which a MIR build doesn't compile.
- **`build_from_mir` gives `Refused`** for a program every build refuses at that level: `debug(x)` at `-O2` (E0465). The sweep stops there, as it does for a program that doesn't check.
- **Measured:** 163 programs build, not about 165: the two above (concat and the E0465 refusals at `-O2`). All 163 match; they allocate 5,003,559 objects against codegen's 5,005,567, and copy 56 shared arrays against 56. Joining arrays and `a \`mut\` argument held as a byte` each stop fewer than 6 programs (neither is among the ten commonest gaps).

## NEXT, NOT IN THIS PRP
1. A number's built-in methods and constants (41 programs between them).
2. Function values and closures; then interfaces.
3. `Weak`, once the MIR counts it.
4. Scopes, tasks, channels and the runtime's operations; then extern C.
5. Panic places for operators, indexes and repeats; then measure against codegen.
