## FEATURE: The experimental MIR lowers function values and closures, the built-in functions `to_string`, `parse_i64`, `string_from_utf8`, `include_str` and `swap`, and associated functions called through a bound (`T.zero()`). This becomes milestone 346.

## OBJECTIVE
38 program cases stop at "a call of a function value", the MIR's message for any call it can't resolve. Their first gaps fall into four groups:

| Group | Cases | Examples |
| --- | --- | --- |
| Function values and closures | 12 | `let f = double;`, `let first = bigger<i64>;`, `fun(x: i64): i64 = x * rate`, `fs[1](10)` |
| Built-in functions | 17 | `to_string(x)` (also inside the prelude's `Display` blocks), `parse_i64(s)`, `swap(a, b)`, `string_from_utf8(bytes)`, `include_str("data.txt")` |
| Associated functions through a bound | 3 | `T.zero()`, `T.make()`, `T.unit()` |
| Out of scope | 6 | `json`, `http`, a struct called as a function |

This PRP covers the first three groups.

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
Compiled, this prints `8`, `7`, `n=15`, `9`, `7`, `2.5true`, `Some(-42)`, `None`, `Err("invalid UTF-8 at byte 2")`, `Ok("hi")`, `1 2` and `0`. Then it panics with `division by zero` inside the closure, the `defer` prints `still n=`, and it exits 101 (72 objects allocated, 72 freed). The interpreter must do the same.

## CONTEXT
- Spec §4, Functions as values: named functions, associated functions and generic instances (`bigger` at an expected `fun(i64, i64): i64`) are values; calls of any expression of function type (`fs[0](3)`).
- Spec §4, Closures: parameter and return types come from the checker. A closure captures every enclosing local, parameter or `self` its body mentions, copied when the closure is made, in order of first mention. It reads its copies and never changes them. It can't call itself. `return` leaves the closure.
- Spec §8: a function value is a pair `{ code, env }`, a named function's env null. A closure is `lugha_closure_main.0`. Generated code allocates the env as a counted object.
- Spec §4's built-in table: `to_string(x)` gives a value's `Display` text; `parse_i64(s)` is `Some(n)` for an optional `-` and decimal digits that fit `i64`; `string_from_utf8(data)` is `Ok` for valid UTF-8, else `Err("invalid UTF-8 at byte N")`; `include_str(path)` is the file's text, which the checker already read (`Checked::includes`); `swap(a, b)` exchanges two places' contents.
- The checker records each closure's captures in order (`Checked::captures`).

## REQUIREMENTS
1. **A function type** in the MIR, `Ty::Fun(params, ret)`, counted: a value holds a code name and an environment. A named function's has none.
2. **Function values:** a named function, an associated function or a generic instance used as a value is a constant naming its body (`const double`, `const bigger<i64>`). It is lowered, as a called function is.
3. **Closures:**
   - Each closure lowers to its own body, named as codegen names its symbol without the prefix (`main.0`). Its captures come first as parameters, borrowed, then its own parameters.
   - Making one is a new rvalue, `Rvalue::Closure(name, captures)`, printed `closure main.0(_2, _3)`. Each capture is a copy, retained as a stored value is, and the environment is a counted object holding them.
   - Releasing the value releases what it captured.
4. **Calling a value:** `Callee::Value(Place)` in a `Call`, printed `call _4(const 2)`. The interpreter finds the body by name and passes the environment's captures before the arguments. A panic inside unwinds into the caller's cleanup as any call does.
5. **Built-in functions:**
   - `to_string(x)` is `Text` for the numbers and `bool` and a copy for a `string`. Any other `Display` type calls its `show`, through the block the checker names.
   - `parse_i64(s)` and `string_from_utf8(data)` are new rvalues. The interpreter follows the spec's rules exactly, the error naming the first bad byte's offset.
   - `include_str` is a string constant of the included text.
   - `swap(a, b)` is a new statement, `swap _1, _2`, that exchanges two places. Each place is made unique on the way, as a write makes it. Counts are unchanged.
6. **Associated functions through a bound:** `T.zero()` in an instance calls the associated function of the type `T` is there, found through the impl block the bound names.
7. **Out of scope:** a variant as a function value (`Some`, `Shape.Rect`); a struct implementing a function interface; function values in interface values; closures handed to C; `include_bytes`; `swap` through a type's own `index`/`set_index`; std modules.

## DESIGN
- **`mir/mod.rs`:** `Ty::Fun`, `Const::Fn(String)`, `Rvalue::Closure`, `Rvalue::ParseInt`, `Rvalue::FromUtf8`, `Callee::Value(Place)`, `Statement::Swap(Place, Place)`.
- **New `mir/lower_closures.rs`:** a closure's body, lowered by a fresh lowerer whose first locals are the captures (from `Checked::captures`), then the parameters; function values as constants; calls of values.
- **`lower_calls.rs`:** an associated call on a type parameter, resolved at the instance with `find_impl`, as a method's call is.
- **New `mir/lower_builtins.rs`:** `to_string`, `parse_i64`, `string_from_utf8`, `include_str`, `swap`.
- **Interpreter:** `Value::Fun(name, Option<ObjRef>)`, the environment a heap object holding the captures (`Contents::Env`). A call of a value prepends the captures. `swap` uses `slot` on both places.
- **Counting and verifier:** a closure's captures are stored operands (retained, or moved at a last use); a `Fun` local is owned like any counted local. A `Swap` reads both places and changes no counts. In a closure's body, captures are borrowed parameters.

My calls, for review:
- **Captures as leading parameters of the closure's body,** not a struct the body reads fields from. The body reads them as ordinary borrowed locals, so counting and the verifier need no new rules. The environment exists only in the interpreter's heap, as codegen's does in memory.
- **A function value is a constant naming its body,** not a pointer, since the MIR has none. That's also how the printed MIR stays readable (`const double`).
- **`swap` as a statement,** not three assignments through a temporary. Three assignments would add a `retain` and a `release` the program doesn't do, and the MIR should show what compiled code does.
- **`to_string` of another `Display` type calls its `show`** through the prelude or program block, since spec §4 defines it as a value's `Display`.

## CHANGES DURING THE BUILD
- **`parse_i64` and `string_from_utf8` are prelude functions** written in Lugha (`text_parse_i64`, `text_from_utf8`), not runtime code. Their bodies use constants and byte intrinsics the MIR doesn't lower yet (`i64.MIN`, `$string.from_bytes`), so they stay rvalues computing the spec's rule, as planned.
- **`to_string` takes only numbers, `bool` and strings,** as interpolation does. Calling another type's `show` would need the method-call path to work without a call expression. It's left for when interpolation gets the same.
- **An associated function reached through a bound takes no receiver.** The checker treats `T.zero()` with `T` an `i64` as a call through the `Zero` bound, so the covering block's item is found as for a method, and the type expression `T` is not passed.
- **`body_of`,** the end of lowering a body, is shared by functions and closures and lives in `lower_closures.rs`. `Loop` moved to `lower_control.rs` to keep `lower.rs` under 500 lines.
- **The interpreter counts items that copies on write copy toward its step limit.** `runtime/handing_over/hand_over.la` now lowers. Compiled code hands its array to the callee without a copy, while the MIR copies it on each of 100,000 calls. That took hours in few steps; it now stops as too long to interpret in seconds. Handing values over is listed in TODO.
- **An older counting bug fixed:** a place assigned its own value (`xs = { xs.push(4); xs }` lowers to `_3 = _3`) was left for the verifier to reject as filling a held local. The counting pass now drops it. It surfaced when `basics/place_changes/places.la` got past `swap`.
- **Older tests:** the `emit_mir` test's unsupported example is a `char` literal now, and the `Display` bound test checks `show(true)` printing `true`.
- **Results:** 137 of 498 cases lower, up from 107, and all 137 match.

## TESTS
- Interpreter: the OBJECTIVE program, including the panic inside a closure running the caller's `defer`, and nothing leaked; a closure capturing an array, called after the array changes (the copy is unchanged); a closure stored in an array and in a struct field; a closure returned from a function and called later; a generic instance as a value at two types.
- Built-ins: `parse_i64` at `i64`'s edges and with `+`, spaces and an empty string; `string_from_utf8` with an overlong form, a surrogate and a truncated sequence, each giving the spec's offset; `swap` of two elements of one array and of a field with a local; `to_string` of a struct with its own `Display`.
- `T.zero()` and `T.make()` through bounds at two types.
- Verifier: a closure body releasing a capture is rejected.
- Printer: a closure, a function constant, a call of a value and a `swap`.
- `tests/mir.rs`: more cases lower, all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown through the interpreter and exits 101, with no object left live.
- Every MIR file stays at or under 500 lines.
