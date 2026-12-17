## FEATURE: `--via=mir` compiles arrays, `Ref` and `Weak` boxes, and enums whose payloads are boxed (lists and trees), with `release … except` done as one step at a box.

This becomes milestone 371.

## OBJECTIVE
`--via=mir` builds 82 suite programs. Arrays are the most common reason the rest stop: 129 programs give `not compiled from the MIR yet: a value of type array` first. Boxes (`Ref`, `Weak`, and the box a recursive enum's payload lives in) are what's left of the counted values. This slice compiles all three, through codegen's own arrays, copy-on-write and boxes.

```lugha
enum List { Nil, Cons(i64, List) }

fun sum(l: List): i64 {
    match l {
        .Nil => 0,
        .Cons(x, rest) => x + sum(rest),
    }
}

fun main(console: Console) {
    let mut xs = [3, 1, 4];
    xs.push(1);
    xs[0] = 5;
    let ys = xs;
    xs.push(9);
    console.println("{xs.len} {ys.len} {xs[0]}");

    let mut l = List.Nil;
    for x of xs { l = List.Cons(x, l); }
    console.println(sum(l));

    let hits = Ref.new(0);
    let seen = hits;
    hits.set(hits.get() + 2);
    console.println(seen.get());
    console.println(xs[10]);
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir stack.la
5 4 5
20
2
panic: index out of bounds: the length is 5 but the index is 10 at stack.la:1:1
rc: … 0 live
$ echo $?
101
```

**Measured before writing:** with arrays, boxes and boxed payloads taken off the gap list, 45 more suite programs have no gap left, so about 127 in all. What's next behind them: debug forms (47 programs), `mut` arguments (24), function values (30), interfaces (92) and scopes (65).

## CONTEXT
- **Read first:**
  - `src/mir/mod.rs` and `rvalue.rs`: `Aggregate::Array`, `Repeat`, `Len`, `Pop`, `Push`, `Clear`, `Swap`, `Set`, `RefNew`, `RefGet`, `WeakNew`, `WeakGet`, `Projection::Index`, `Payload { boxed: true }`, `ReleaseExcept`.
  - `src/mir/interp_place.rs` (`items`, `enter`: a write makes each array on its path the writer's own first) and `interp_heap.rs` (`release_except`).
  - `src/codegen/array.rs` (`new_array`, `array_literal`, `repeat`), `cow.rs` (`own`), `growth.rs` (push), `heap.rs` (element storage), `refs.rs` and `weak.rs` (boxes), `enums.rs` (`payload_address`, boxed payloads), `construct.rs`, `rc_objects.rs` (array and box drops, cycle visits).
  - `src/codegen/from_mir/` and `tests/mir_build.rs`.
- **Changes:** `src/codegen/from_mir/`: `types.rs` and `gaps.rs`; `values.rs` (index and boxed-payload places, the new rvalues), which will need splitting (see DESIGN); `body.rs` (the new statements). Also a few codegen helpers made `pub(super)`, and `tests/mir_build.rs`.
- **Spec:** no language change. The spec gets a §11 row 371, a "Changes" line, and the `--via` row of the CLI table.
- **Decisions:** decision 248 names "arrays, boxes and `Ref`" as the next slice. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Types:** `T[]`, `Ref<T>`, `Weak<T>` and `Option` of them, with codegen's layouts.
- **Arrays:**
  - `[a, b, c]` and `[v; n]` (a negative `n` panics as codegen's does);
  - `len`, reading `xs[i]`, and a place with `Index` steps (bounds checked, panicking as codegen's does);
  - `push`, `pop`, `clear`, `swap`, and writes through `xs[i]` (`xs[i] = v`, `xs[i].f = v`, `grid[i][j] = v`).
- **Copy-on-write, as the MIR means it:** before a write, each array on the written place's path is made the writer's own with codegen's `own`, as the interpreter's `items` and `enter` do. That covers an assignment into an `Index` place, `push`, `pop`, `clear` and `swap`. Reads never copy.
- **Boxes:**
  - `Ref.new`, `get`, `set` through codegen's `ref_new` and box layout;
  - `Weak.new`, `w.get()` through `weak_new` and `weak_get`;
  - box drops and cycle visits are codegen's, so the cycle collector sees MIR-built boxes as it sees codegen's.
- **Boxed payloads:**
  - a variant whose payload leads back to its enum is built with that slot in a counted box, as codegen's `construct_values` does;
  - a `Payload { boxed: true }` step reads through the box.
- **`release l except p`, one step:** along `p`'s path, at each box, the box's count is checked.
  - A box with no other holder has its part moved out, and its shell is freed without counting the part.
  - A shared box has the part retained and the box released.
  - Without a box on the path, it stays `retain` then `release`.
- **Counting:** `retain` and `release` of arrays, boxes and values holding them use codegen's `rc_value_at`, as now.
- **Gaps stay gaps:** interface values, function values, scopes, tasks, channels, debug forms, `mut` arguments, a number's built-in methods, constants and the runtime's operations still stop the build before any code is made.
- **The sweep** builds, runs and compares as now, with the counting checks: every program matches, uses no freed object, and leaves no more objects live at exit than codegen's build.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints.
- No change to the MIR's lowering, counting or unwinding. A MIR build that leaks, copies wrongly or uses freed memory is a MIR bug. It is fixed in the MIR, under this PRP, and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **Copy-on-write by place, at each array on the path.** The MIR doesn't spell out a "make unique" step; its writes say "made unique" (`Push`, `Clear`, `Swap`, `Pop`, an assignment into `xs[i]`). Address computation gets a write mode: on a write, each `Index` step first calls codegen's `own` on the array slot it goes through, which clones the array if it is shared and stores the clone back. Reads use the plain mode. This is what the interpreter's `enter` does, one level per array.
  2. **Panic places stay at `file:1:1` for index and repeat panics,** like operator panics today. The MIR's `Index` step and `Repeat` carry no source offset yet. The sweep compares stdout and exit codes, not stderr, so this doesn't fail it. TODO's item on giving the MIR's panicking rvalues their offsets gets `Index` and `Repeat` added.
  3. **`release … except` at a box uses the runtime's existing way to free a shell.** `lugha_rt_array_grow` frees an array without dropping its elements by clearing its drop function first (`lugha_rt_rc_set_drop(box, NULL)`) and then releasing it. The one-step form does the same at an unshared box. No new runtime function is needed.
  4. **Copies are measured, not just checked.** The sweep also runs with `LUGHA_COPY_REPORT=1` and prints how many array copies the MIR builds make against codegen's builds. It is printed, not asserted, since the MIR may copy less. A MIR build copying more than codegen's is listed in the sweep's output, so it can be looked at.
  5. **`values.rs` splits.** It is at 233 lines and will roughly double. Places (address, load, store, write mode, place types) move to `from_mir/places.rs`, arrays and boxes to `from_mir/heap.rs`, and `values.rs` keeps operands and the scalar rvalues. Each stays under 500 lines.
- **Security:** none. No `unsafe`, no dependency, no new input.

## TESTS
- [ ] `codegen/from_mir` unit tests (IR text):
  - an array literal calls codegen's allocation and stores each element;
  - `xs[i]` checks bounds against the length and panics with `lugha_rt_panic_bounds`;
  - `xs[0] = v` makes `xs` its own (codegen's copy-on-write call) before the store, and a read doesn't;
  - `push` grows through `lugha_rt_array_grow`;
  - `Ref.new` allocates a box with codegen's box drop; `get` loads and retains;
  - a `Cons` with a boxed tail allocates the box; matching on it reads through it;
  - `release l except p` through a box branches on the box's count.
- [ ] Gap tests: an interface value, a closure and a scope still stop the build with their messages.
- [ ] Integration tests (`tests/mir_build.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 101, `0 live`;
  - a shared array written through one name leaves the other unchanged (copy-on-write);
  - a list of 100,000 cells built and walked with `release … except` frees every cell, without overflowing the stack;
  - a `Ref` cycle with a `Weak` back-link is collected (`0 live`), as with codegen.
- [ ] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count. Copies are printed.

## ACCEPTANCE
- [ ] The sweep builds about 127 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's. Allocations and copies against codegen's are recorded here.
- [ ] `cargo test --lib codegen::from_mir mir:: link::`, `--test mir_build --test mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] The spec's §11 row 371, "Changes" line and `--via` row; CHANGELOG; TODO (this slice off the list, the panic-place item widened); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## NEXT, NOT IN THIS PRP
1. Debug forms and `mut` arguments (71 programs behind arrays), then constants and a number's built-in methods.
2. Function values and closures; then interfaces.
3. Scopes, tasks, channels and the runtime's operations; then extern C.
4. Panic places for operators, indexes and repeats; then measure speed, size and retains at run time against codegen.

## CHANGES DURING THE BUILD
- **`Weak` stays a gap.** The MIR treats a `Weak` as a handle that holds nothing and is never counted. Codegen's `Weak` is a counted cell, which the box's visit empties when the box is freed. Compiling the MIR's `Weak` with codegen's cell would leak every cell, and without the cell `w.get()` can't tell a freed box. Eight suite programs use `Weak`. TODO has the two ways out: the MIR counts a `Weak` as an object, or the MIR path makes its own cell. Either way it is a change to the MIR's counting, so it waits. The gap reads `a value of type weak reference`, and the cycle test uses two `Ref`s with no `Weak`.
- **`push`, `pop` and `clear` own their array too.** Judgement call 1 made arrays unique only at `Index` steps. The example caught it: `let ys = xs; xs.push(9)` changed `ys`. The operations that change the array a place holds now make that array the writer's own as well.
- **A string's index is a byte.** The MIR's `Index` step on a string reads a `u8`, the place's last step, as its interpreter does. It is bounds checked and never copies, since strings are never written.
- **`main` ends as codegen's does.** The cycle test leaked both boxes: codegen's C entry calls `lugha_rt_rc_stop_threads` after `main` returns, which collects the main task's cycles before the report, and the MIR path's entry didn't. It now uses codegen's own `finish_entry` and `main_unwound`. With arrays compiled, `main(args: string[])` reached the MIR path too, and was given a null array. It now gets `lugha_rt_args`, released after `main` as codegen does.
- **Structs and enums are passed as a pointer, as codegen passes them.** `runtime/slot_sharing/popover_depth.la` overflowed the stack at `-O0`. Its `walk` passes 1 KB enums, and the MIR path passed them by value, loading each whole into registers that `-O0` spills: a 31 KB frame against codegen's 12 KB. Now a call passes the argument's address, and the callee copies it into its slot (`memcpy`), as codegen's declarations do (`param_type`). The `-O0` pass that promotes slots is now `sroa`, which also splits struct slots, instead of `mem2reg`. `walk`'s frame is 10.9 KB.
- **`release … except` in one step only for a single boxed-payload step** (`release _3 except _3.Cons.1`, a list walked cell by cell). Other paths stay two steps, which give the same counts.
- **`lugha_rt_rc_set_drop` is on the list of runtime functions generated code calls**, for the one-step `release … except`.
- **The counted program tests moved to `tests/mir_build_counted.rs`.** With the new tests, `tests/mir_build.rs` would have been 510 lines.
- **Measured.** 127 of the 476 programs the MIR lowers now compile from it, up from 82, as the measurement before writing predicted. All 127 match at `-O0` and `-O2`. None leaves more objects live than codegen's build, and none uses a freed object. They allocate 5,002,518 objects against codegen's 5,003,364; one program allocates nearly all of them. Writes copy 31 shared arrays, against codegen's 32.
