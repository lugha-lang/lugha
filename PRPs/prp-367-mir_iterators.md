## FEATURE: The experimental MIR lowers iterators and the runtime's own string methods: `for … of` over any iterator, the prelude's iterator helpers (`it.map(f)`, `filter`, `sum`, `zip`, `collect`, …), `s.slice(from, to)`, `s.to_bytes()`, and `is` on channels. This becomes milestone 351.

## OBJECTIVE
After interfaces, the commonest gaps that aren't a whole new area are 24 cases stopping at "a method call" and 8 at "`for … of` over an iterator". Nearly all of them are one of three things: a string's `slice` or `to_bytes`, which the runtime does rather than the prelude; an iterator helper such as `xs.iter().map(f).collect()`; or a loop over a value with a `next` method. `split`, `join` and `lines` are written in Lugha on top of `slice` and `to_bytes`, so this one gap also stops every program that splits a string.

This program shows the whole of it:

```lugha
struct Countdown { n: i64 }

impl Iter<i64> for Countdown {
    fun next(mut self): Option<i64> {
        if self.n == 0 {
            return None;
        }
        self.n -= 1;
        Some(self.n + 1)
    }
}

fun even(n: i64): bool = n % 2 == 0;

fun total(it: Iter<i64>): i64 {
    let mut sum = 0;
    for n of it {
        sum += n;
    }
    sum
}

fun main(console: Console) {
    let line = "  alpha,beta,,gamma  ";
    let parts = line.trim().split(",");
    console.println(parts.debug());
    console.println(parts.join(" | ").to_upper());
    console.println("{line.slice(2, 7)} {line.contains("beta")} {"ab".repeat(3)}");
    console.println("x\ny\r\nz\n".lines().debug());
    let mut sum = 0;
    for b of "hi!".to_bytes() {
        sum += b as i64;
    }
    console.println(sum);
    for b of "ok".bytes() {
        console.println(b);
    }
    for n of (Countdown { n: 3 }) {
        console.println(n);
    }
    let xs = [1, 2, 3, 4, 5, 6];
    let squares: string[] = xs.iter().filter(even).map(fun(n) = "{n * n}").collect();
    console.println(squares.debug());
    console.println("{xs.iter().sum()} {xs.iter().skip(2).take(3).count()} {xs.iter().fold(0, fun(a, n) = a + n)}");
    console.println("{xs.iter().any(fun(n) = n > 5)} {xs.iter().all(even)} {xs.iter().find(fun(n) = n > 3).debug()}");
    for p of xs.iter().enumerate().take(2) {
        console.println("{p.i}: {p.value}");
    }
    console.println(total(Countdown { n: 4 }));
    console.println(line.slice(5, 99));
}
```

It prints, and exits with 101:

```
["alpha", "beta", "", "gamma"]
ALPHA | BETA |  | GAMMA
alpha true ababab
["x", "y", "z"]
242
111
107
3
2
1
["4", "16", "36"]
21 3 21
true false Some(4)
0: 1
1: 2
10
```

with `panic: slice out of bounds: from 5 to 99 of a string of length 21 at …text.la:50:26` on stderr.

`--emit=mir` shows, among the rest:

```
_9 = slice _2, const 2, const 7
_20 = bytes const "hi!"
_40 = call Countdown.next@Iter<i64>(mut _38) -> bb31
_52 = call $prelude.iter_map<i64, string>(move _50, move _51) -> bb40
_4 = call dyn mut _3.next() -> bb2
```

(the locals' and blocks' numbers vary)

## CONTEXT
- **Spec §4, Strings (the methods table):** `s.slice(from, to)` is the bytes `from..to`, and panics at the call unless `0 <= from <= to <= s.len`. Positions are byte offsets, and `slice` can cut a multi-byte character. `s.to_bytes()` is a `u8[]` of the string's bytes.
- **Spec §12, Panics:** an out-of-range `slice` panics `slice out of bounds: from F to T of a string of length L`, located at the method name.
- **Spec §4, `Iter<T>` and `for … of`:** a loop steps through any value whose type has `fun next(mut self): Option<T>`, an `Iter<T>` value, or a type parameter bound by `Iter<T>`. It takes its iterator by copy, so the iterator it was given doesn't change, and stops at the first `None`.
- **Spec §4, Iterator sources and helpers:** `xs.iter()`, `s.bytes()`, `range(a, b)`; the helpers `map`, `filter`, `take`, `skip`, `enumerate`, `collect`, `count`, `fold`, `any`, `all`, `find`, `sum`, `zip`, `chain`, `take_while`, `skip_while`, `flat_map`, `min`, `max` and `position`. They are Lugha in the prelude: a type's own method by that name wins, and a helper takes its iterator by copy, converted to `Iter<T>`. A closure whose result can't be typed alone takes it from what the chain is expected to make.
- **Spec §7, channels:** `a.is(b)` is whether two ends belong to one channel.
- **The checker:**
  - `Checked.iterations` maps a loop's iterated expression to what its `next` yields, and to the bound interface whose default `next` a type parameter may use.
  - A helper call is `Checked.callees[call] = "$prelude.iter_map"` (and kin), with its type arguments in `Checked.instances`, and the receiver's conversion to `Iter<T>` in `Checked.conversions`.
- **Codegen:** `codegen/input.rs`'s `string_slice` calls `lugha_rt_str_slice` with the call's place; `methods.rs` calls `lugha_rt_str_to_bytes`; the iterator helpers go through `methods.rs`'s prelude-helper path, receiver first; `for … of` over an iterator is `codegen/iterators.rs`.
- **MIR today:**
  - Prelude blocks of a built-in type (`s.contains(p)`, `o.unwrap()`) already lower, as calls of hidden owners' methods (`lower_calls.rs`).
  - Interface values lower: a struct converted to `Iter<T>` is a box with its table, and `next` through one is `call dyn mut`.
  - `for … of` lowers over arrays and channel receivers only (`lower_control.rs`).

## REQUIREMENTS
1. **`slice`:** `s.slice(from, to)` is `slice _s, _from, _to`, giving a new string. Out of range, the interpreter panics with the spec's message. Its place isn't in the message yet, as for the runtime's other panics.
2. **`to_bytes`:** `s.to_bytes()` is `bytes _s`, a new `u8[]`.
3. **`is` on channels:** `a.is(b)` is `same _a, _b`: whether both ends are of one channel.
4. **Iterator helpers:** `it.map(f)` and every other helper the checker routes to a prelude function is a call of that function's instance, the receiver first, converted to `Iter<T>` as the checker says.
5. **`for … of` over an iterator:** the iterated value is copied into a local of its own, then each round calls `next` with that local lent `mut`, matches the `Option`, binds the element and runs the body, until `None`. `break`, `continue`, labels, `defer`, and a panic unwinding out of `next` or the body behave as in a loop over an array. `next` is:
   - the type's own method, for a struct or enum (`call Countdown.next(mut _30)`);
   - a call through the table, for an interface value (`call dyn mut _51.next()`);
   - in a generic instance, by the type argument's concrete type, or the bound's default `next` where the checker records one.
6. **Destructuring:** `for (i, w) of a.zip(b)` binds each element of the tuple, as a `let (i, w)` would.
7. **Out of scope,** each staying unsupported and named in the gap list:
   - `char` values, so `s.chars()` (4 cases).
   - A variant used as a function value, `xs.iter().map(Shape.Circle)` (9 cases, most of them `json`).
   - `for … of mut` over an iterator (E0442 for maps; the iterator form is rare).
   - `is` on boxes and actors, which aren't lowered.
   - `slice` on views (C views aren't lowered).

## DESIGN
- **New file `lower_iterators.rs`:** helper calls, and `for … of` over an iterator, moved out of `lower_control.rs`, which is at 490 lines.
- **Changes:**
  - `rvalue.rs`: `Rvalue::Slice(Operand, Operand, Operand)`, `Rvalue::Bytes(Operand)` and `Rvalue::Same(Operand, Operand)`. Each is printed (`slice _3, const 2, const 7`, `bytes _19`, `same _4, _5`), read by the verifier and the passes like any rvalue, and `Slice` may panic, so it sits in a block with an unwind edge.
  - `lower_methods.rs`: `slice`, `to_bytes` and `is` beside `push`, `pop` and `clear`.
  - `lower_calls.rs`: a method call whose callee the checker names as a prelude function (not a hidden owner's method) is a call of its instance with the receiver first.
  - `lower_control.rs`: `for … of` hands anything that isn't an array or a receiver to `lower_iterators.rs`.
  - `interp_eval.rs`: the three rvalues.

My calls, for review:
- **`slice` and `to_bytes` as rvalues, not calls of runtime functions.** The MIR names no runtime functions anywhere else; `concat`, `text` and `parse_int` are rvalues too.
- **The loop copies the iterator into a local and lends that,** as codegen does and the spec says, so `for x of it` leaves `it` as it was.
- **A loop's `next` is chosen the way a method call's is:** the type's own method, a table's through an interface value, by the concrete type in an instance. No new machinery beyond what interfaces brought.
- **The slice panic carries no place yet.** Index panics don't either; `tests/mir.rs` compares stdout and exit codes, which match. Places for the runtime's panics are their own step (TODO's panic-messages item).
- **`is` on channels comes along,** since it is two of the 24 cases and one rvalue. Boxes and actors wait for their own steps.
- **`char` stays out.** It is a new value type, with its own conversions, printing and methods; it is the next gap after this, with variants as functions.

## CHANGES DURING THE BUILD
- **`$string.from_bytes`, the prelude's own built-in,** lowers too, as `from_bytes _5`: `join` builds its result with it, so `join` couldn't lower without it.
- **`<task>` and `<chan>`:** the debug form of a task and of a channel's end. `concurrency/green_threads/copies.la` started to lower and prints both.
- **Helpers before interfaces:** a helper's receiver carries its conversion to `Iter<T>`, so the helper check comes before the check for a call through an interface value.
- **Which `next`:** a loop picks `next` as a table does (`item_of`): the type's `impl Iter` method, else the interface's default at the type, else the type's own `next`. A type parameter whose bound gives `next` only by its default stays unsupported.
- **A slice cutting a character** stops the interpreter (as a bug report, not a panic): its strings are Rust's, which can't hold half a character. Compiled code gives the bytes. No case does this.
- **`for_of` over arrays moved to `lower_iterators.rs`** with the new loop, leaving `lower_control.rs` at 416 lines.
- **Results:** 284 of 498 cases lower, up from 256, and all 284 match. The "a method call" and "`for … of` over an iterator" gaps are gone. 133 MIR unit tests pass, 7 of them new.

## TESTS
- **Interpreter** (in a new `iterators_tests.rs`):
  - The OBJECTIVE program: the same output and exit 101, with nothing leaked.
  - `split`, `join`, `lines` and `trim` on strings with empty parts.
  - `slice` at both ends (`slice(0, 0)`, `slice(len, len)`) and out of range; a `defer` runs when it panics.
  - A loop over a struct iterator leaves the original unchanged; `break`, `continue` and a labelled `break` out of a nested iterator loop.
  - A loop over an `Iter<T>` value, and over a type parameter bound by `Iter<T>` in a generic function.
  - A panic inside `next` unwinds through the loop's `defer`.
  - `zip`, `enumerate`, `take_while`, `flat_map`, `min` and `position`; `for (i, w) of a.zip(b)`.
  - A closure typed from the chain: `let n: Option<i64>[] = xs.iter().map(fun(x) = None).collect();`.
  - `c.is(c)` and two different channels.
- **Verifier:** a `slice` reading an unassigned local is rejected.
- **Printer pins:** `slice _3, const 2, const 7`, `bytes _19`, `same _4, _5`, `call Countdown.next(mut _30)`, a helper's instance call.
- **`tests/mir.rs`:** every case that lowers still matches. The count of cases that lower goes up from 256.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what the compiled program prints, and exits the same way, through the interpreter.
- Every MIR file stays at or under 500 lines; a file that would pass it is split first.
