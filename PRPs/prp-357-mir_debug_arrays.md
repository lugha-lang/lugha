## FEATURE: The experimental MIR lowers `x.debug()` and the array methods `push`, `pop` and `clear`, the first gap in 35 of the program cases. This becomes milestone 341.

## OBJECTIVE
"A method call" is the MIR's biggest gap: it is the first thing that stops 71 program cases. Measured by method: `debug` stops 27 of them and `push` 8. Most of the rest are methods of interfaces and generic types, which wait for generics. `debug` and the array methods need neither. The debug form is fixed by the spec's table, and `push`, `pop` and `clear` are codegen built-ins.

```lugha
struct Point { x: i64, y: f64 }
enum Shape { Circle(f64), Empty }

fun main(console: Console) {
    let mut names = ["a\"b" + "", "c"];
    names.push("tab\there");
    console.println(names.debug());
    console.println(names.pop().debug());
    console.println(Point { x: 1, y: 2.5 }.debug());
    console.println([Shape.Circle(1.5), Shape.Empty].debug());
    let r: Result<i64, string> = Err("no");
    console.println((r, (), true).debug());
    names.clear();
    console.println(names.debug());
}
```
prints, as compiled code does:
```
["a\"b", "c", "tab\there"]
Some("tab\there")
Point { x: 1, y: 2.5 }
[Circle(1.5), Empty]
(Err("no"), (), true)
[]
```

## CONTEXT
- Spec §5, How values print: the debug form's table (numbers, `bool`, quoted strings with `\"`, `\\`, `\n`, `\t`, `\r` and `\u{XX}` escapes, structs `Point { x: 1, y: 2 }` and `Point {}`, variants `Circle(1.5)` and `Empty`, arrays, tuples, `()`), bare names without module paths or type arguments, and the rule that a type's own `debug` method or `impl Debug` wins.
- Spec §4, arrays: `xs.push(v)` adds at the end, `xs.pop()` returns `Some(last)` or `None`, `xs.clear()` empties it. Each changes the array in its place, which copy-on-write makes unique first.
- Codegen: `debug` is a derived call (`Checked.derived` gives `Debug`) and resolves through the prelude's `derive Debug` blocks. The array methods are `codegen/growth.rs` built-ins, used when the receiver is an array.

## REQUIREMENTS
1. **`x.debug()`** lowers to a new rvalue, `debug <operand>`. The interpreter builds the text by the spec's table, recursively, and the result is a new counted string, as `text` makes one.
2. **A hand-written `impl Debug` stays unsupported** for now ("a hand-written `impl Debug`"). This applies wherever one is reached inside the value's type, since it would need a call to that method. A type's own `debug` method is an ordinary method call and also stays unsupported.
3. **`xs.push(v)`** is a new statement, `push <place>, <operand>`. The counting pass treats `v` as a stored operand (retained, or moved on its last use), and the place as written. The interpreter makes the array unique, then appends.
4. **`xs.pop()`** is a new rvalue, `pop <place>`. It gives `Some(last)` or `None` and takes the element out of the array, which is made unique first; the element's count goes with it to the result. **`xs.clear()`** is a statement, `clear <place>`, which releases the elements.
5. **Verifier, printer and counting** know the new forms. A place `push`, `pop` or `clear` changes must hold a value.
6. **Out of scope:** maps and sets (and their debug forms), `char`, integer and float methods (`truncate`, `wrapping_add`, `to_bits`), the prelude's array helpers (`join`, `contains`, `map`), and interface values.

## DESIGN
- **Types:** `Rvalue::Debug(Operand, Ty)` and `Rvalue::Pop(Place)`; `Statement::Push(Place, Operand)` and `Statement::Clear(Place)`.
- **Lowering** (`lower_expr.rs`, method calls): `debug` when `Checked.derived` marks the call `Debug` and no struct or enum reachable from the type has an `impl Debug`. The array methods apply when the receiver's type is an array and the checker names no callee.
- **Interpreter:** a new `interp_debug.rs` holds the formatter. It reads struct field names and enum variant names from the `Ty` and the checker's tables, which the MIR bodies carry through a small type table handed to `run`. The array methods go through the copy-on-write path in `interp_place.rs`.

My calls, for review:
- **The debug form is built by the interpreter, not lowered into MIR code** as codegen's derive blocks are. Those blocks are generic Lugha in the prelude, and the MIR doesn't lower generics yet. The table is short and exact. Once generics lower, `debug` can become calls of the prelude's blocks and this rvalue goes.
- **`pop` is an rvalue, `push` and `clear` statements,** following what each gives back. Rust's MIR would make them calls, but here they need the place, not a copy of the array.

## CHANGES DURING THE BUILD
- **No boxing flags in the debug table.** A payload kept in a box is a `Boxed` object at run time, which no string or array is, so the formatter looks through it. `Shape::Enum` lists only payload types.
- **`()` written as a value lowers** to the unit constant. It had lowered as an empty tuple and failed, which the OBJECTIVE program met.
- **`push` and `clear` are counted by the same function as an assignment.** A pushed value is a stored operand, and the written local is the array's, never moved into itself.
- **Results:** 83 of 498 cases lower, up from 73, and all 83 match. "A method call" is now the first gap in 40 cases, down from 74. Generic calls rose to 35, as cases that got past `debug` reach them.

## TESTS
- Interpreter: the OBJECTIVE program; debug forms of every kind in the table, nested; escapes; `f32` and `f64` parts; empty structs and arrays; `push` onto a shared array leaves the other holder unchanged; `pop` on an empty array; `clear` releases (no leak); `push` in a loop.
- Verifier: rejects a `push` into a local that holds nothing.
- Lowering: a hand-written `impl Debug` and a type's own `debug` method stay unsupported, with their messages.
- `tests/mir.rs`: more cases lower, and all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints the output shown through the interpreter, with no object left live.
- Every MIR file stays at or under 500 lines.
