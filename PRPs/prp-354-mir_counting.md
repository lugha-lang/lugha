## FEATURE: The experimental MIR counts: `retain` and `release` become explicit statements, the verifier checks every owned local is let go of exactly once on every path, and the interpreter keeps real counts, so a leak, a double release or a use after free fails `tests/mir.rs`. This becomes milestone 338.

## OBJECTIVE
Counting is what the MIR was built for. The research note puts it this way: "every counted local is released or moved exactly once on every path". Today, counting is spread over codegen's `rc_sites.rs`, `owning.rs` and the unwind code. In the MIR it becomes something you can read, check and later optimise.

```lugha
struct Item { name: string, tags: string[] }

fun first(i: Item): string = i.name;

fun main(console: Console) {
    let tags = ["a", "b"];
    let item = Item { name: "x" + "y", tags: tags };
    let n = first(item);
    console.println(n);
}
```
lowers to (abridged):
```
bb0: _2 = [const "a", const "b"]                      // fresh: _2 owns it
     _3 = concat const "x", const "y"                 // fresh
     retain _2                                        // the struct takes a second holder of tags
     _4 = Item { name: move _3, tags: _2 }
     _5 = call first(_4) -> bb1                       // arguments are borrowed
bb1: _6 = call Console.println(_1, _5) -> bb2
bb2: release _5; release _4; release _2; _0 = const (); return
```
and `first` is `_0 = _1.name; retain _0; return`. The program prints `xy`, as compiled code does. The interpreter ends it with no object left live.

## CONTEXT
- Spec §7, Counting: "every holder of a heap object is counted". A store adds a holder. A fresh value (a call's result, a literal) lives in a temporary released at the end of its statement unless a store takes it over, and a fresh argument is released when its call returns. A `let` local is released when its block ends or when a `break`, `continue` or `return` leaves it. String constants are immortal.
- Spec §4, Array copies and value semantics: a copy is shared until written. A write to an array that something else still holds copies it first. Strings are immutable and shared freely. Recursive enums store each slot that leads back to their enum behind a hidden pointer, so copying a list takes constant time (`check/slots.rs::indirect_slot`).
- The research note (`docs/research/mir.md` §5) plans this step: "Counting: `retain`/`release`, moves on last use, the ownership rule in the verifier".
- Out of scope, and unsupported where reached: panics as unwind edges (a panicking run skips the leak check, as a compiled program frees nothing on a panic), `defer`, tasks, closures, `Ref`, interface values.

## REQUIREMENTS
1. **Counted values.** Strings, arrays and the hidden boxes of recursive enum slots are heap objects. A type *holds counts* when it is one of those, or a struct, tuple, enum or `Option` with such a part. Integers, floats, `bool`, `()` and `Console` hold none, and the MIR emits nothing for them.
2. **New MIR.** `retain place` adds a holder to every object the value at `place` holds, and `release place` lets one go: for a struct, each counted field in turn. `move _n` is an operand that takes over `_n`'s holder, so `_n` must not be read or released after it. Each local is owned (it holds what it holds) or borrowed (parameters and `for … of` variables, which never release).
3. **Lowering**, following the spec's holders:
   - A fresh value (a literal array, `concat`, `text`, a call's result, an aggregate) lands in an owned temporary. A store takes it with `move`, and a temporary nothing took is released at the end of its statement.
   - A value read from a place and stored (`let`, assignment, a struct field, an array element, a variant payload, a `return` or tail value, a pattern binding) is retained.
   - An assignment releases what the place held before, after computing the new value, since `xs = f(xs)` reads it.
   - Owned locals are released when their block ends and on every `break`, `continue` and `return` that leaves them, innermost first.
   - Arguments are borrowed: the caller keeps its holder, and a callee that stores a parameter retains it.
4. **Verifier: the ownership rule.** Every owned local that holds counts is released or moved exactly once on every path to `return`, and never read, released or moved after that. The paths into a block must agree on which locals are live. `_0` is live at `return`. A borrowed local is never released or moved.
5. **Interpreter: real counts.** Strings made at run time, arrays and recursive-enum boxes live on a heap of counted objects. `retain` and `release` change counts, and a count reaching zero frees the object and releases what it holds, through a worklist, not recursion. A write through a place (an assignment, or a `release` through an element) first copies each shared array on the way, as copy-on-write does, retaining what the copy holds. At `main`'s normal return every object must be freed, or the run fails with `Stop::Bug("N objects leaked")`. A release of a freed object, a count below zero, or a read of a freed object is also a `Stop::Bug`. Freed objects are tombstones, and their slots are reused with a generation number, so a stale reference is caught without memory growing.
6. **Printer:** `retain _4`, `release _2.name`, `move _3`.
7. **`tests/mir.rs`:** the 63 cases that lower today still match, now with no leak, double release or use after free.

## DESIGN
- **New statements, operand and flag:** `Statement::Retain(Place)`, `Statement::Release(Place)`, `Operand::Move(Local)`, and `LocalDecl::borrowed: bool`.
- **Retaining, releasing and moving** live in a new `src/mir/lower_count.rs`. It decides whether a type holds counts, takes an operand into a store (`move` for a pending fresh temporary, `retain` otherwise), releases the temporaries pending at the end of a statement, and releases a scope's owned locals when it ends or is left.
- **Each block's owned locals** are kept beside the name scopes, so `break`, `continue` and `return` release what they leave.
- **Recursive-enum boxes:** `Aggregate::Variant` and `Projection::Payload` say which slots are boxed (`indirect_slot`). Building a variant boxes those payloads, and reading one reads through its box.
- **The interpreter's heap** goes in `src/mir/interp_heap.rs`: objects, counts, freeing, copy-on-write and the leak check. `Value` gains `Obj(ObjId)` for counted objects, and string constants stay `Str`, never counted. **The ownership rule** goes in `src/mir/verify_own.rs`.

My calls, for review:
- **Locals are released at the end of their block, not after the last statement that mentions them,** and nothing moves from a named local yet: every copy out of a place is retained. This is the plain, provably balanced form. Moves on last use and earlier releases become the planned pass that removes retain/release pairs, measured by the interpreter's counts. Programs can't observe the difference (spec §7: "Programs can't observe counts").
- **Arguments are always borrowed.** Codegen's second instance for functions that keep a parameter (`.$own`) is an optimisation for the same later pass.
- **A pattern binding always retains.** The spec's arm that borrows from an unmentioned local comes later, with the moves.
- **Copy-on-write stays implicit in a write's meaning,** not a separate `unique` statement. Making it explicit can come when the optimiser needs to move it.

## CHANGES DURING THE BUILD
- **Counting is a pass over the finished MIR, not part of each lowering** (`src/mir/count.rs` replaces the planned `lower_count.rs`). Lowering copies bits as before. The pass computes which owned locals are live and adds holders from that. This keeps counting in one file and treats branches, loops, `break`, `continue` and `return` alike, with nothing tracked per scope.
- **So a local is released right after its last use on each path, not at the end of its block,** and **a store that is a local's last use moves it.** That is the spec's own rule ("released after the last statement … that mentions it"; "a local read for the last time moves"), and it came free with liveness, so moves on last use are in this step, not the later pass. The PRP example now has no retain in `main` at all: `tags` and the new string both move into the struct. A release on a branch edge goes at the start of a successor with one predecessor, or into a new block on the edge.
- **`p = f(p)` on a counted place** is split into `t = f(p); p = move t`, so what `p` held is released between the two (`names += x` becomes `concat`, then `release`, then `move`).
- **`for … of` variables and pattern bindings are owned and retained**, like any local. No local is marked borrowed except parameters, so `LocalDecl` has only `counted`.
- **Places moved to their own file,** `src/mir/interp_place.rs`. Reads, and writes with copy-on-write through arrays and boxes, got too big to share a file with evaluation.
- **The ownership check walks blocks breadth first,** so the paths into a block are seen before anything past it, and a mismatch is reported where they meet.
- **Results:** all 63 cases that lower still match, with no leak, double release or use after free.

## TESTS
- Interpreter: a string made and dropped; an array copied, then written (copy-on-write leaves the original); a struct with counted fields copied, overwritten and released; a recursive list built and dropped; a release at `break`, `continue` and an early `return`; arguments borrowed while a callee stores one; MIR built by hand that leaks, releases twice or reads after release, each a `Stop::Bug`.
- Verifier: accepts balanced bodies, and rejects a local released twice, released on one path only, read after a move, never released, and a released borrowed local.
- Printer: the OBJECTIVE program's MIR, pinned. The earlier pinned printouts change to show counting.
- `tests/mir.rs`: every case that lowers matches, with no leak or bug.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints `xy` through the interpreter with no object left live.
- Every MIR file stays at or under 500 lines.
