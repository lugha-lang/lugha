## FEATURE: Three small gaps closed in `--via=mir` builds: `impl` blocks for another module's type, `()` compared with `<`, and a constant pattern on a struct or enum.

This becomes milestone 390.

## OBJECTIVE
Eight suite programs still stop a `--via=mir` build. Five of them stop at one of three small gaps:

```lugha
// shapes.la
import geo;
interface Shape { fun area(self): f64; }
impl Shape for geo.Square { fun area(self): f64 = self.s * self.s; }
```

```
$ lughac run --via=mir main.la
error: unsupported in MIR: the method `area` of `geo.Square` as `shapes.Shape`
```

```lugha
console.println(() < ());                        // an operator on this type
const ORIGIN: Point = Point { x: 0, y: 0 };
match p { == ORIGIN => "origin", _ => "elsewhere" }  // a constant pattern of this type
```

After this PRP, all three build and run as in the default build.

**Measured before writing,** with a temporary patch (reverted):
- **The five programs:** `interfaces/nominal/modules`, `interfaces/mixed_arithmetic/left`, `patterns/type_patterns/nested`, `types/unit/anywhere` and `patterns/chars_ranges_consts/values`. All build from the MIR and match their `.stdout` and `.exit`.
- **The sweep** (`tests/mir_build.rs`): 493 of 493 lowered programs compile from the MIR and match, up from 488. The only failing test was `what_isnt_compiled_yet_stops_the_build`, whose example of a gap is `() < ()`.
- **The patch is about 40 lines** in three files. Codegen is not touched.

## CONTEXT
- **Read first:**
  - `src/mir/lower_calls.rs` (the table of callables): an `impl` block naming another module's type (`impl … for geo.Square`, `impl Mul<V> for shapes.W`) is skipped, with the comment "isn't lowered yet".
  - `src/codegen/methods.rs`, `impl_owner`: codegen keys such a block by the type the checker found (`Checked::impl_owners`).
  - `src/mir/lower_operators.rs`: `()` already has `==` and `!=`, not `<` and kin.
  - `src/mir/lower_match.rs`: `== e` patterns compare built-in values only.
- **Changes:**
  - The MIR keys an `impl` block by `checked.impl_owners` when the checker recorded one, as codegen does; otherwise by its own module's name, as now.
  - `() < ()` and `() > ()` are `false`; `() <= ()` and `() >= ()` are `true`. Both sides still run, as for `==`.
  - `== e` on a struct, enum, tuple, `Option` or array calls the type's `eq`, as `==` does.
- **Spec:** no language change. The spec gets a §11 row 390, a "Changes" line, and its `--via` row's milestones become 369–390.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none. No C, runtime, linking or permission change; no `unsafe`.

## REQUIREMENTS

### Must Do
- With `--via=mir`, each of these runs as in the default build:
  - a method from an `impl I for m.T` block, in this module or the interface's, called directly, through an interface value and through `I.f(x)`;
  - an operator from an `impl Mul<V> for m.W` block, with another module's type on the left;
  - `<`, `<=`, `>` and `>=` on `()`;
  - `== CONST` in a `match` on a struct or an enum with `Eq`.
- The MIR's interpreter runs these too, with the same output.

### Must NOT Do
- No change to codegen, the checker, the runtime or the default build.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Only the three small gaps are in this PRP.** The other three programs need larger work, each a PRP of its own:
     - a program's own `Console` (2 programs): the MIR treats `Console` as the built-in printer, not as an interface value;
     - a hand-written `impl Debug` inside a `Ref` (1 program): a `Ref`'s debug form is the runtime's, which cuts cycles, and the MIR's built-in debug form can't call Lugha partway through.
  2. **An `impl` block's owner comes from the checker's table**, as codegen's does. The parser's name `geo.Square` means nothing outside its module.
  3. **`()` compares as equal to itself,** so the answers are constants, as `==`'s already are. That is what the default build prints.
  4. **A constant pattern calls the same `eq` that `==` calls.** It is found the same way, through the type's own block or the covering derive block.
  5. **Tests that used `() < ()` as their example of a gap** move to a hand-written `impl Debug` inside a `Ref`. These are `tests/emit_mir.rs`, `tests/mir_build.rs` and a unit test in `src/mir/lower.rs`.
- **File sizes:**
  - `lower_calls.rs` grows by about 10 lines;
  - `lower_match.rs` by about 6;
  - `lower_operators.rs` by about 6.

  All three stay under 500.

## TESTS
- [ ] MIR tests, run in the interpreter and compared with the default build's output:
  - another module's type with an interface's method in this module and in the interface's, called directly, through an interface value and as `Shape.area(sq)`;
  - an operator with another module's type on the left;
  - `()`'s four orderings, each side's effects still run;
  - `== ORIGIN` matching and not matching, on a struct and on an enum.
- [ ] The MIR test `comparing_units_is_unsupported_at_its_span` becomes one that they lower.
- [ ] `tests/emit_mir.rs` and `tests/mir_build.rs`: the gap tests use a hand-written `impl Debug` inside a `Ref`.

## ACCEPTANCE
- [ ] The sweep builds every lowered program, all matching, the five programs among them.
- [ ] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Records updated:
  - the spec's §11 row 390, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- A program's own `Console` with `--via=mir` (2 programs).
- A hand-written `impl Debug` inside a `Ref` (1 program).
- Then measuring the MIR's builds against codegen's: speed, size and retains.
