## FEATURE: `--via=mir` compiles interface values: conversions, method calls through a table, `mut self` through one, and type tests.

This becomes milestone 375.

## OBJECTIVE
`--via=mir` builds 214 suite programs. Interfaces are the commonest gap left: any program whose MIR has a dispatch table stops with `not compiled from the MIR yet: interface values`. This slice compiles:
- a value converted to an interface (`let s: Shape = sq`);
- a method called through one, including an interface's default method and a built-in type's `impl`;
- a `mut self` method through one;
- a type pattern (`q: Square`).

```lugha
interface Shape {
    fun area(self): i64;
    fun grow(mut self, k: i64);
    fun name(self): string = "shape";
}

struct Square { side: i64, tags: string[] }
struct Circle { r: i64 }

impl Shape for Square {
    fun area(self): i64 = self.side * self.side;
    fun grow(mut self, k: i64) { self.side *= k; self.tags.push("grown"); }
    fun name(self): string = "square";
}

impl Shape for Circle {
    fun area(self): i64 = 3 * self.r * self.r;
    fun grow(mut self, k: i64) { self.r *= k; }
}

impl Shape for i64 {
    fun area(self): i64 = self;
    fun grow(mut self, k: i64) { self *= k; }
}

fun total(shapes: Shape[]): i64 {
    let mut sum = 0;
    for s of shapes { sum += s.area(); }
    sum
}

fun main(console: Console) {
    let sq = Square { side: 2, tags: [] };
    let mut shapes: Shape[] = [sq, Circle { r: 1 }, 5];
    let before = shapes;
    for i in 0..shapes.len { shapes[i].grow(2); }
    console.println("{total(before)} {total(shapes)}");
    for s of shapes {
        match s {
            q: Square => console.println("{s.name()} {q.tags.len} {sq.tags.len}"),
            _ => console.println(s.name()),
        }
    }
    let big = shapes[0].area() / (shapes[1].area() - 12);
    console.println(big);
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir shapes.la
12 38
square 1 0
shape
shape
panic: division by zero at shapes.la:1:1
rc: … 0 live
$ echo $?
101
```

**Measured before writing:** with interfaces taken off the gap list (all but converting an interface value to an interface it extends), 44 more suite programs have no gap left, so about 258 in all. That conversion is the first gap in fewer than 7. What's next behind them: scopes (82), channels (33), then `HashKey` (15, maps).

## CONTEXT
- **Read first:**
  - `src/mir/mod.rs`:
    - `Table` (its name, concrete type, debug shapes, and each method's body in the interface's order);
    - `Program::tables`;
    - `Callee::Dynamic(method)`: the body the table names, called with the value inside as `self`;
    - `Projection::Inside(ty)`.
  - `src/mir/rvalue.rs`: `Box(value, table)`, `Upcast`, `Holds(value, ty)`.
  - `src/mir/interp.rs`: a dynamic call, and a `mut self` one, which lends the box's inside, made the caller's own first. Also `interp_interfaces.rs`.
  - codegen's `interfaces.rs` and `dispatch.rs`:
    - the `{ table, box }` pair;
    - the table's slots: identity, box copy, then methods, each taking the receiver as a pointer to the box;
    - `new_box`, `type_id`, `box_copy`, `rc_own_box`;
    - and `upcast.rs`, which this slice leaves.
- **Changes:**
  - `src/codegen/from_mir/`: `types.rs`, `gaps.rs`, `values.rs`, `places.rs` (`Inside`), `body.rs` (dynamic calls), a new `interfaces.rs` (tables, receivers), tests;
  - codegen's interface helpers made visible to the MIR path where they aren't;
  - `tests/mir_build_counted.rs`.
- **Spec:** no language change. The spec gets a §11 row 375, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Types:** `Ty::Interface(name)` is the checker's interface type, codegen's `{ table, box }` pair. Its counting is codegen's: the box's count.
- **Tables:** one constant table per MIR `Table`, laid out as codegen's:
  - the concrete type's identity;
  - its box copy;
  - each method's code in the interface's order, taking the receiver as a pointer to the box.
  
  A method body taking its receiver as a pointer already serves directly: a struct, an enum, or a `mut self`. One taking it by value (`impl Shape for i64`, a string's or an array's `self`) gets a small function that loads the value from the box and calls the body.
- **Conversions:** `Box(value, table)` puts the value in a new counted box with codegen's drop function and pairs it with the table. The box takes over the holder the MIR hands it.
- **Calls:** `Callee::Dynamic(method)` loads the method's slot from the receiver's table and calls it indirectly with the box and the other arguments, passed as for direct calls. A landing pad goes where the MIR says a panic may start.
- **`mut self` through an interface:** the receiver's place, reached in write mode with `Inside`, makes each array on the way the caller's own, and the box too, through the table's copy slot when it has other holders, as codegen's `rc_own_box` does. Then the box is passed.
- **Type tests:** `Holds(value, ty)` compares the table's identity with `ty`'s. `Inside(ty)` reads the box's value as `ty`.
- **Gaps stay gaps:** `Upcast` (an interface value as an interface it extends), a debug form of an interface value, a function value or actor handle in an interface value (`call@…` and `send` slots), actors, scopes, tasks, channels and extern C.
- **The sweep** builds, runs and compares as now, with its counting and copy checks.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints.
- No change to the MIR. A difference is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **Codegen's pair and table layout.** The layout is identity, copy, methods, with the receiver as a pointer to the box. As with function values, interface values will later cross between MIR-built and codegen-built code (tasks, extern C callbacks), so the two routes should agree. Codegen's box drop, copy and identity helpers are reused as they are.
  2. **A small function per by-value receiver, not a change to how bodies take `self`.** Changing the convention for every body would touch direct calls too. A small function only where a table needs one keeps direct calls as they are.
  3. **Converting to a parent interface stays a gap.** Codegen finds the parent's table at run time by comparing against every table the program has (`upcast.rs`), a piece of its own. Fewer than 7 programs need it first, so it waits for a slice of its own.
  4. **The debug form of an interface value stays a gap.** The MIR keeps each table's debug shapes, and codegen shows one through a table of its own. I'll count the programs it stops and record that here, then decide with the user whether it joins the next slice.
- **Security:** none. No `unsafe`, no dependency, no new input.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a conversion makes one box and pairs it with a constant table of identity, copy and methods;
  - a dynamic call loads its slot and calls it with the box first;
  - `impl Shape for i64` gets a small receiver function that loads the value;
  - `mut self` through an interface calls the copy slot when the box is shared;
  - a type pattern compares identities;
  - `Upcast` is a gap with its message.
- [x] Integration tests (`tests/mir_build_counted.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 101, `0 live`;
  - `mut self` through an interface value whose box is shared with another array leaves the other unchanged.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 258 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_counted --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 375, "Changes" line and `--via` row; CHANGELOG; TODO (this slice off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 255 programs build, against about 258, all matching. They allocate 5,007,304 objects against codegen's 5,012,184.
- **More array copies than codegen:** 289 against 247, across 16 programs, mostly iterators. This comes from the MIR, not this path: `iter_sum` copies its borrowed `Iter` parameter into a local (`retain _1; _3 = _1`) and calls `next(mut self)` on it, so the box has two holders and is copied first, as the MIR's interpreter does too, once per call. Codegen hands the parameter over instead. This PRP doesn't change the MIR, so it's in TODO for the MIR's handing-over work.
- **An interface value's debug form and upcasts:** each stops fewer than 7 programs (neither is among the ten commonest gaps), so they stay for the next slice, as planned.
- **Interface types in the type table:** `Types` collects the checker's interface types by their printed name and notes each MIR table's concrete type and interface.
- **`from_mir/tests.rs` is at 497 lines:** the interface tests share one program builder to stay under 500. The next slice needs a split, proposed there.

## NEXT, NOT IN THIS PRP
1. Upcasts and the debug form of an interface value.
2. Maps' runtime operations (`HashKey` and kin), string slicing and parsing.
3. `Weak`, once the MIR counts it.
4. Scopes, tasks, channels and the runtime's operations; then extern C.
5. Panic places for operators, indexes, repeats and conversions; then measure against codegen.
