## FEATURE: The experimental MIR gives closures environment objects, as codegen does: making a closure builds a counted environment holding its captures, the closure's body takes that environment as its first parameter and reads captures as its fields, and every function value's code takes an environment first, a named function through a wrapper that ignores it. This becomes milestone 347.

## OBJECTIVE
The MIR's closures pass their captures as hidden leading arguments. That has two problems:
- **The interpreter does the work a program would.** Freeing a closure's captures happens inside its heap, where the verifier can't see it.
- **No backend can run it.** A call through a code pointer can't pass a varying number of hidden arguments.

Codegen's shape is the one a backend needs, and the MIR should show it:

```
now:      _5 = closure main.0(_3, _4)
          fun main.0(_1: string, _2: i64, _3: i64): string     // tag, rate, x

after:    _5 = env main.0 { tag: _3, rate: _4 }
          _6 = closure main.0(move _5)
          fun main.0(_1: env main.0, _2: i64): string           // reads _1.tag, _1.rate

          _7 = const $ref.double
          fun $ref.double(_1: env, _2: i64): i64                 // calls double(_2)
```

The program from PRP-362 is the example:

```lugha
interface Zero { fun zero(): Self; }

impl Zero for i64 { fun zero(): i64 = 0; }

fun double(x: i64): i64 = x * 2;

fun bigger<T: Ord>(a: T, b: T): T = if a > b { a } else { b };

fun apply(f: fun(i64): i64, x: i64): i64 = f(x);

fun start<T: Zero>(): T = T.zero();

fun main(console: Console) {
    let tag = "n=" + "";
    let rate = 3;
    let label = fun(x: i64): string = tag + to_string(x * rate);
    let f = double;
    let first: fun(i64, i64): i64 = bigger;
    console.println(apply(f, 4));
    console.println(apply(fun(x) = x + rate, 4));
    console.println(label(5));
    console.println(first(3, 9));
    let fs = [double, fun(x: i64): i64 = x - rate];
    console.println(fs[1](10));
    console.println(to_string(2.5) + to_string(true));
    console.println(parse_i64("-42").debug());
    console.println(parse_i64("4x").debug());
    let bytes: u8[] = [104, 105, 255];
    console.println(string_from_utf8(bytes).debug());
    let good: u8[] = [104, 105];
    console.println(string_from_utf8(good).debug());
    let mut a = [1, 2];
    let mut b = [3];
    swap(a, b);
    console.println("{a.len} {b.len}");
    let n: i64 = start();
    console.println(n);
    let boom = fun(x: i64): i64 = x / (x - x);
    defer console.println("still {tag}");
    console.println(boom(1));
}
```
It must print and exit as before (`8` … `still n=`, exit 101, nothing leaked), now with each environment built, read and freed by MIR statements the verifier checks.

## CONTEXT
- Spec §8: a function value is a pair `{ code, env }`, and a named function's value has a null environment with its `lugha_ref_` wrapper as code. A closure's code is `lugha_closure_main.0`, taking the environment first. Codegen builds the environment as a counted object holding a copy of each capture, in order of first mention, with a drop function releasing them (`codegen/closures.rs`).
- Spec §4, Closures: captures are copied when the closure is made; the closure reads its copies and never changes them.
- The MIR today (PRP-362): `Rvalue::Closure(name, captures)`, closure bodies taking captures as leading parameters, and the interpreter prepending them at a call.

## REQUIREMENTS
1. **An environment type.**
   - `Ty::Env(Some(name))` is closure `name`'s environment, its fields that closure's captures. `Ty::Env(None)` is any closure's environment, opaque.
   - An environment is counted: one object, shared by the copies of its function value.
   - It prints `env main.0` and `env`.
2. **Building one:** `Aggregate::Env(name, fields)`, printed `env main.0 { tag: _3, rate: _4 }`. Its operands are stored values: retained, or moved at a last use, as an aggregate's are.
3. **A closure** is `Rvalue::Closure(name, Operand)`, taking the environment (`closure main.0(move _5)`). A closure capturing nothing gets an empty environment, as codegen does when it builds one.
4. **A closure's body** takes `_1: env main.0`, borrowed as any parameter, and reads each capture as a field (`_1.tag`), through a new projection `Projection::Capture { index, name }`. Nothing in the body writes to it; the checker already rejects that (E0511).
5. **Named functions as values:** a function, associated function or generic instance used as a value is `const $ref.double`. `$ref.double` is a body lowered once per function, taking `_1: env` and the function's parameters, and calling the function. The `$` keeps it apart from any name a program can write.
6. **Calls of values:** every function value's code takes an environment first. A call `call _6(const 5)` passes the value's environment, or a null one for a named function's, before the arguments. The interpreter no longer prepends captures.
7. **Freeing:** releasing a function value releases its environment's holder; the last one frees it and releases its captures, as an array's last holder releases its items.
8. **Out of scope:** MIR→LLVM; handing values over; anything PRP-362 left out.

## DESIGN
- **`mir/mod.rs`:** `Ty::Env(Option<String>)`, `Aggregate::Env(String, Vec<(String, Ty)>)`, `Projection::Capture { index, name }`; `Rvalue::Closure` takes one operand. `Body` gains `env: Vec<(String, Ty)>`, a closure body's capture fields, so the counting pass can type `_1.tag`.
- **`lower_closures.rs`:** the closure body declares `_1: env main.0` and binds each captured name to a place `_1.<capture>`. That needs a name to stand for a place, not only a local. The builder emits the environment aggregate, then the closure. `function_value` emits `const $ref.<name>` and queues the wrapper.
- **Name bindings:** `scopes` hold `Local` today. A closure's captures become places (`Place { local: _1, projection: [Capture] }`), so a binding becomes either a local or a place. The lowering reads a captured name as that place, and `place_of` never sees one, since captures are never written.
- **Counting:** an `Env` aggregate's operands count as stored; `place_ty` types a `Capture` step from the body's `env`; holding an environment is holding a counted object.
- **Interpreter:** an environment is `Contents::Items` (its captures, in order). A `Capture` step reads item `index` of the object. A call of a value passes `Value::Fun`'s environment, or `Value::Unit` for a null one, as the first argument.
- **Verifier:** an `Env` aggregate's operands are reads and moves like any aggregate's; a closure body's `_1` is a borrowed parameter.

My calls, for review:
- **`Ty::Env(Some(name))` inside a body, `Ty::Env(None)` everywhere else.** The closure needs its layout to read fields. A call site can't know it, since one function type covers closures with different captures. That's codegen's `ptr`, stated in the MIR's own terms.
- **A `Capture` projection,** not reusing `Field`. `Field` steps into a struct held inline; an environment is an object reached through a holder, like an array's element. Giving it its own step keeps `Field`'s meaning exact.
- **`$ref.double` wrappers,** not a special case at each call. Every function value then has the same calling shape, which is what makes the call site uniform, and it matches codegen's `lugha_ref_` wrappers one to one.
- **Bindings that can be places.** That's the honest form of "the body reads its captures from the environment". Copying each capture into a local at the body's start would add a retain and a release per capture per call that compiled code doesn't do.

## CHANGES DURING THE BUILD
- **Bindings that can be places, done without changing scopes.** Scopes still map names to locals. A closure's captures are a separate list on the lowerer, `captured`, looked at only when no local has the name, so a local in the body shadows a capture as it should. A new `named(name)` gives a local's place or a capture's `_1.<name>`, and the lowering's name lookups go through it.
- **A capture of a capture works unchanged.** A closure inside a closure copies the outer one's field into its own environment: `retain _1.base; _3 = env make.0.0 { base: _1.base, k: _2 }`.
- **An empty environment prints `env main.3 {}`.**
- **`$ref` wrappers are lowered where a function is used as a value,** and kept once each when bodies are gathered.
- **Results:** 137 of 498 cases lower, the same as before, and all 137 match. 103 MIR unit tests pass, 2 of them new: nested environments freed with their last value, and an environment built from an unassigned local rejected.

## TESTS
- Interpreter: the OBJECTIVE program, same output and exit, nothing leaked; a closure capturing nothing; a closure stored, copied and called after the original binding is gone; a closure inside a closure (its environment captured by the outer one); a named function, an associated function and a generic instance as values, called through `$ref` wrappers.
- Counting: an environment's captures freed exactly when its last function value goes; an array captured and then changed outside stays as captured.
- Verifier: an `Env` aggregate reading an unassigned local is rejected; a closure body releasing `_1` is rejected.
- Printer: `env main.0 { tag: _3, rate: _4 }`, `closure main.0(move _5)`, `fun main.0(_1: env main.0, _2: i64)`, `_1.tag`, `const $ref.double`.
- `tests/mir.rs`: the same 137 cases lower and all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown and exits 101 through the interpreter, with no object left live and no captures passed as hidden arguments.
- Every MIR file stays at or under 500 lines.
