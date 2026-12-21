## FEATURE: Writes through a type's own `index` in `--via=mir` builds: `g[i] += v`, `g[i].x = v`, `g[i].push(x)`, `for x of mut g[i]`, `swap(g[i], y)` and `f(out g[i])`.

This becomes milestone 389.

## OBJECTIVE
A `--via=mir` build reads `g[i]` through `index` and writes `g[i] = v` through `set_index`. It stops at any other change to the element `index` gives:

```lugha
struct Grid { cells: f64[] }
impl Grid {
    fun index(self, at: i64): f64 = self.cells[at];
    fun set_index(mut self, at: i64, v: f64) { self.cells[at] = v; }
}
fun main(console: Console) {
    let mut g = Grid { cells: [1.5] };
    g[0] += 1.0;
    console.println(g[0]);
}
```

```
$ lughac run --via=mir grid.la
error: unsupported in MIR: indexing a `Grid`
```

After this PRP it prints `2.5`, as the default build does.

**Measured before writing,** with a temporary patch (reverted):
- **What the MIR doesn't lower,** over every suite program: 11 programs, of which 3 are this gap (`interfaces/read_modify_write/objective`, `nested` and `loops`). With the patch, all 3 build from the MIR and match their `.stdout` and `.exit`; `objective`'s stderr matches too.
- **The sweep** (`tests/mir_build.rs`): every lowered program still compiles and matches, these 3 now among them. The only failing test was `what_isnt_compiled_yet_stops_the_build`, whose example of a gap is this program.
- **Counting:** with `LUGHA_RC_REPORT=1`, nothing is left live in either build.
- Codegen is not touched, so the default build's IR can't change.

## CONTEXT
- **Read first:**
  - `src/codegen/through_index.rs`: codegen's rewrite. It evaluates the place's indexes once, into hidden locals, reads the element with `index` into another, runs the write on that copy, then calls `set_index` (recorded by the checker at the `[ ]`'s `write_id`, the copy at its `element_id`).
  - `src/check/read_modify_write.rs`: what the checker records. `through_index` holds the place, and `set_index`'s `mut self` receiver is a place of its own, so `o[0][0][1] = 8` is handled one `[ ]` at a time.
  - `src/mir/lower_expr.rs`, `lower_control.rs`, `lower_data.rs`: today's refusals. A read whose id is in `through_index`, and an index step on a place in it, are "indexing a `…`".
- **Changes:**
  - A new `src/mir/lower_through.rs` makes the same rewrite as codegen's, on the AST, before lowering it.
  - It is called from the six places that write: an assignment, a call on the element, `for … of mut`, `swap`, and a C call's `out`/`mut` argument (the last two through the call).
  - The two refusals go: every write through `index` now reaches the rewrite first.
- **Spec:** no language change. The spec gets a §11 row 389, a "Changes" line, and its `--via` row's milestones become 369–389.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none. No C, runtime, linking or permission change; no `unsafe`.

## REQUIREMENTS

### Must Do
- With `--via=mir`, each of these runs as the default build does, with the same output, exit code and panics:
  - `g[i] op= v`, including an operator method on the element (`v[i] += w` for a struct `v`);
  - `g[i].x = v`;
  - `g[i][j] = v`, and a `[ ]` through `index` further in (`o[0][0][1] = 8`);
  - `g[i].push(x)` and other `mut self` methods;
  - `for x of mut g[i] { … }`, which hands the copy back on every way out of the loop;
  - `swap(g[i], y)`;
  - `f(out g[i])` for C.
- The place's indexes and base are evaluated once, before the value, in the default build's order.
- Running the same programs in the MIR's interpreter gives the same output.

### Must NOT Do
- No change to codegen, the checker, the runtime or the default build.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **The same rewrite as codegen's, on the AST.** The MIR's method calls take AST arguments, so the hidden locals are AST names (`$held…`, which no program can write), bound to MIR locals. An index, the element and each settled index get one. That keeps both builds' evaluation order identical by construction.
  2. **A hidden name gets an id of its own,** numbered after the checker's last, with its type kept in the lowerer. Reusing the expression's own id would pick up what the checker keyed there: a constant's use, a call. `checked_ty` reads these ids' types first.
  3. **`g[i] op= v` on the whole element** keeps its operator method key: the copy standing for `g[i]` is looked up at the `[ ]`'s `update_id`, where the checker recorded it, as codegen does.
  4. **The refusals go entirely,** rather than staying as a backstop. The checker records a write through `index` only at these six places, and each now goes through the rewrite. A read of `g[i]` with `index` is always right otherwise.
  5. **The test showing a gap stops the build** (`what_isnt_compiled_yet_stops_the_build`) moves to another gap: a program's own `Console`.
- **File sizes:**
  - `src/mir/lower_through.rs` is new, about 250 lines, including the hook a call uses (`call_through_index`);
  - `src/mir/lower_expr.rs` stays at about 500: the hook is three lines, and the read guard it replaces was three;
  - `src/mir/lower.rs` grows from 495 to 497, for the hidden names' table;
  - `lower_control.rs` grows to about 490.

## TESTS
- [ ] MIR tests (`src/mir/through_tests.rs`), run in the interpreter and compared with the default build's output:
  - `g[0] += 1.0`, and an operator method on the element;
  - `g[i].x = v`, `g[i][j] = v`, and a `[ ]` through `index` two deep;
  - `g[i].push(x)`;
  - `for x of mut g[i]`, left by `break` and by `return`;
  - `swap(g[i], y)`;
  - an index with a side effect is evaluated once;
  - a struct indexing through an interface value (`T: Table`, and a `Table` value).
- [ ] The MIR test `indexing_through_a_types_own_index_stays_unsupported` becomes a test that it lowers, with one `index` call and one `set_index` call.
- [ ] `codegen/from_mir` unit test: `g[0] += 1.0` calls `Grid.index` once and `Grid.set_index` once.
- [ ] `tests/mir_build.rs`:
  - `what_isnt_compiled_yet_stops_the_build` uses a program's own `Console`;
  - a new test builds the OBJECTIVE's program and `f(out g[i])` with C at `-O0` and `-O2`, matching the default build.

## ACCEPTANCE
- [ ] The sweep builds every lowered program, all matching, the three `read_modify_write` programs among them.
- [ ] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Records updated:
  - the spec's §11 row 389, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- The other 8 programs the MIR doesn't lower: a program's own `Console` (2), an interface method of another module's type (2), an operator of another module's type, a hand-written `impl Debug`, an operator on `()`, and a constant pattern.
- Then measuring the MIR's builds against codegen's: speed, size and retains.
