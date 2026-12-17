## FEATURE: `--via=mir` compiles function values and closures.

This becomes milestone 374.

## OBJECTIVE
`--via=mir` builds 186 suite programs. Next in TODO's order are function values and closures: `a value of type function value` is the first gap in 31 programs. This slice covers:
- a named function used as a value;
- a closure with its captures;
- a variant used as a function;
- calling any of them.

```lugha
fun twice(f: fun(i64): i64, x: i64): i64 = f(f(x));

fun inc(x: i64): i64 = x + 1;

fun adder(n: i64): fun(i64): i64 = fun(x) = x + n;

fun apply_all(fs: (fun(string): string)[], s: string): string {
    let mut out = s;
    for f of fs { out = f(out); }
    out
}

fun main(console: Console) {
    let tag = "!";
    let shout = fun(s: string): string = s + tag;
    let wrap = fun(s: string): string = "[" + s + "]";
    console.println("{twice(inc, 1)} {twice(adder(10), 1)}");
    console.println(apply_all([shout, wrap, shout], "hi"));
    let some: fun(i64): Option<i64> = Some;
    let lookup = [some, fun(x: i64): Option<i64> = None];
    console.println("{lookup[0](3).debug()} {lookup[1](3).debug()}");
    let divide = fun(x: i64): i64 = 100 / x;
    console.println(twice(divide, 0));
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir funs.la
3 21
[hi!]!
Some(3) None
panic: division by zero at funs.la:1:1
rc: … 0 live
$ echo $?
101
```

**Measured before writing:** with function values and closures taken off the gap list, 28 more suite programs have no gap left, so about 214 in all. What's next behind them: interfaces (92), scopes (65), channels (32), then `HashKey` (12, maps).

## CONTEXT
- **Read first:**
  - `src/mir/mod.rs` and `rvalue.rs`:
    - `Ty::Fun`, `Ty::Env`;
    - `Const::Fn(name)`, a function as a value with no captures;
    - `Rvalue::Closure(name, env)`;
    - `Aggregate::Env(name, fields)`, a counted object of captures;
    - `Projection::Capture { index }`;
    - `Callee::Value(place)`: its body, its captures first;
    - `Body::env`.
  - `src/mir/lower_closures.rs`: the MIR's own wrappers. `$ref.<f>` for a named function and `$variant.<T>.<V>` for a variant each take an environment first, as closure bodies do.
  - `src/mir/interp.rs` and `interp_eval.rs`: how a value is made and called.
  - codegen's `fun_values.rs` and `closures.rs`: the `{ code, env }` pair, the environment first, an environment's counted object and drop function, and a null environment for none.
- **Changes:**
  - `src/codegen/from_mir/`: `types.rs`, `gaps.rs`, `values.rs`, `places.rs` (captures), `body.rs` (indirect calls), `debug.rs` (`<fun>`), tests;
  - codegen's environment drop helper, made visible to the MIR path if it isn't already;
  - `tests/mir_build_counted.rs`.
- **Spec:** no language change. The spec gets a §11 row 374, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Types:** `Ty::Fun(params, ret)` is the checker's `Type::Fun`, codegen's `{ code, env }` pair. `Ty::Env` is a pointer to a counted object, or null.
- **A function as a value:** `Const::Fn(name)` is `{ the body's function, null }`. Every such body takes an environment first: the MIR's `$ref.` and `$variant.` wrappers and closure bodies.
- **Closures:**
  - `Aggregate::Env` builds the environment: one counted object holding the captures in order, with codegen's drop function, so a let-go environment lets go of what it holds;
  - an environment with no captures is null, as codegen's is;
  - `Rvalue::Closure(name, env)` pairs the body's function with the environment, whose holder the pair takes over, as the MIR says;
  - in a closure body, `Capture { index }` reads field `index` of the environment its first parameter points to.
- **Calls:** `Callee::Value(place)` loads the pair and calls its code indirectly, the environment first. Arguments and results are passed as for direct calls: structs and enums by pointer, `mut` arguments by address. A landing pad goes where the MIR says a panic may start.
- **Counting:** a pair's retain and release are codegen's for `Type::Fun`: the environment's count, null skipped. The cycle collector sees environments as codegen's are seen, so a closure held in a `Ref` it captures is collected.
- **Debug forms:** a function value shows as `<fun>`, as codegen's does.
- **Gaps stay gaps:** interfaces (a function value in an interface value, and `call@…` slots), owning instances called through a value, actors, scopes, tasks, channels and extern C callbacks.
- **The sweep** builds, runs and compares as now, with its counting and copy checks.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints.
- No change to the MIR. A difference is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code.

## DESIGN
- **Judgement calls, for review:**
  1. **Codegen's layout and convention.** The pair is `{ code, env }`, the environment comes first and is null for none. A function value could later cross between MIR-built and codegen-built code, as interfaces and tasks will, so both routes should agree.
  2. **The MIR's wrappers, not codegen's `lugha_ref_` ones.** The MIR already lowers `$ref.<f>` and `$variant.…` bodies with its own counting. Compiling them like any body keeps one source of truth for what a call through a value does.
  3. **No captures, no object.** The MIR builds an empty environment for a closure capturing nothing. Compiled, it's null, as in codegen: nothing is allocated, and a retain or release of null does nothing. The sweep's live counts show whether this ever differs from the MIR's counting.
- **Security:** none. No `unsafe`, no dependency, no new input.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a named function used as a value is `{ $ref wrapper, null }`;
  - a closure's environment is one `lugha_rt_rc_alloc` with a drop function, and a capture-free closure allocates nothing;
  - a call of a value is an indirect call with the environment first;
  - a function value's debug form is `<fun>`.
- [x] Integration tests (`tests/mir_build_counted.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 101, `0 live`;
  - a closure stored in a `Ref` it captures (a cycle), collected: `0 live`;
  - a closure returned from a function and called after its maker's locals are gone.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 214 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_counted --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 374, "Changes" line and `--via` row; CHANGELOG; TODO (this slice off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **A use after free fixed, not in closures:** `edges.la`, kept out until now by its closure, overwrote an element of an array of arrays another variable still held (`ys[i] = v` in a generic `fill`). The path released the old element in place, inside the shared array, so the inner array was freed under `rows`; the write after it then copied the array, freed element and all. The MIR's release takes the value out of its slot, making each array on the way the releaser's own first, so a release through an index now does that too. `overwriting_an_element_of_a_shared_array_of_arrays_keeps_the_other_holders` covers it.
- **An environment is typed as a counted pointer** (the checker's `string` type, for counting only): there is no checker type for one, and a string's pointer counts the same way, null skipped.
- **Each body's type as a value** is noted in the type table (`Types::values`), so `Const::Fn`'s type is known where an operand's type is asked for.
- **Measured:** 214 programs build, as estimated, all matching. They allocate 5,005,492 objects against codegen's 5,009,151, and copy 130 shared arrays against codegen's 149.

## NEXT, NOT IN THIS PRP
1. Interfaces (92 programs), with their debug forms and function values inside them.
2. Maps' runtime operations (`HashKey` and kin).
3. `Weak`, once the MIR counts it.
4. Scopes, tasks, channels and the runtime's operations; then extern C.
5. Panic places for operators, indexes, repeats and conversions; then measure against codegen.
