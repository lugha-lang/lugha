## FEATURE: The experimental MIR lowers strings and floats, still without counting. This becomes milestone 337.

## OBJECTIVE
Programs that work with text and floats lower to MIR, run in its interpreter, and match the compiled program in `tests/mir.rs`. Strings are today's largest gap: "a value of type `string`" in 80 cases and "a string" in 44. Float literals come next with 23.

```lugha
struct Item { name: string, price: f64 }

fun label(i: Item): string = match i.name {
    "tea" => "hot",
    _ => "cold",
};

fun main(console: Console) {
    let items = [Item { name: "tea", price: 2.5 }, Item { name: "juice", price: 1.25 }];
    let mut total = 0.0;
    let mut names = "";
    for i of items {
        total += i.price;
        names += i.name;
    }
    console.println("{names} {names.len} {total} {label(items[1])}");
    console.println("ab" < "abc");
}
```
prints `teajuice 8 3.75 cold` and `true`. Its MIR shows strings and floats as ordinary values. Interpolation becomes a chain: `_9 = text _8` turns a number into a string, and `_10 = concat _7, _9` joins two strings.

## CONTEXT
- Spec §4, Strings: immutable UTF-8 bytes. `.len` is the number of bytes as `i64`, and `s[i]` is a bounds-checked byte as `u8`. `+` and `+=` concatenate. `==` and `!=` compare contents, and `<`, `<=`, `>`, `>=` compare byte by byte (`memcmp` order, a proper prefix is smaller).
- Spec §5, String interpolation (`"{x} is {y}"`), and Printing: floats print as the shortest decimal that reads back the same, always with a `.`, using an exponent at or above `1e16` and below `1e-5` (`1.0e16`, `2.5e-7`). Infinities and NaN print as `inf`, `-inf` and `NaN`, and `-0.0` prints as `-0.0`. An `f32` prints the shortest decimal that reads back as the same `f32`.
- Floats follow IEEE 754 in codegen. `/` by zero gives `inf` and never panics, `%` is `frem`, and comparisons with `NaN` are false (`!=` is true).
- `src/codegen/input.rs` lowers interpolation as a left-to-right chain of concatenations, each piece made text the way `to_string` makes it. The MIR does the same.

## REQUIREMENTS
1. `string`, `f64` and `f32` are MIR types: locals, parameters, results, struct fields, payloads and array elements can hold them.
2. Float literals, `+ - * / %`, unary `-` and the six comparisons on floats, with the IEEE rules above. Division by zero gives `inf` or `NaN`, and nothing panics.
3. String literals as values. `+` and `+=` lower to `concat`. `==`, `!=`, `<`, `<=`, `>`, `>=` compare as the spec says. `.len` and `s[i]` (any integer index type) lower, and an index out of bounds panics.
4. Interpolation lowers to `text` (integers, `bool`, floats) and `concat`, left to right; a string piece is used as it is. A piece of another type (`char`, a struct) and a format spec `{x:…}` stay unsupported.
5. `println` and `print` take strings and floats.
6. String patterns in `match`, `if let`, `while let` and `let … else` test for equal contents.
7. Out of scope, still unsupported: `char`, `as` and float conversions (`round`, `floor`, `to_bits`), string methods (`chars`, `to_bytes`, `split`, …), `format`, and counting.

## DESIGN
- `Ty::Float(FloatTy)`, where `FloatTy` is `F32` or `F64`, and `Const::Float(f64, FloatTy)`. An `f32` literal is rounded to `f32` when it is lowered.
- New rvalues: `Rvalue::Concat(Operand, Operand)` and `Rvalue::Text(Operand, Ty)`. The existing `Binary` covers float arithmetic and comparisons and string comparisons, since it already carries its type. `Len` and `Index` projections already exist. `Len` now also takes a string, and an `Index` into a string reads a byte.
- I chose a separate `concat` over `add` on strings because joining text allocates and, once counting arrives, owns a new value. That is a different operation from arithmetic, and the printout should show it.
- The interpreter gets `Value::Float(f64)`, holding an `f32` as an `f64` rounded to `f32` after each operation. `Value::Str` becomes `Rc<str>`, so copies are cheap, as they are in compiled code.
- Float text is written in `src/mir/interp_text.rs` with no new crate. Rust's `{:e}` gives the shortest digits that read back the same (for `f32` from an `f32`), and the spec's layout is built from those digits. Unit tests cover each layout rule against what compiled code prints.
- My calls, for review: the names `concat` and `text`; `f32` held as an `f64`; `char` left out so this step stays strings and floats only (it will come with string methods).

## CHANGES DURING THE BUILD
- **`main` taking the program's arguments** (`fun main(args: string[])`) is now refused by name. With strings lowering it would otherwise lower, but the interpreter hands `main` only a `Console`.
- **An interpreter float carries its type,** `Value::Float(f64, FloatTy)`. An `f32` is still held as an `f64` rounded to `f32`, but printing needs to know which rules to use.
- **An integer literal the checker typed as a float** lowers to a float constant.
- **Frame sizes moved** from `lower.rs` to `lower_data.rs`, to keep `lower.rs` under 500 lines.
- **Results:** 63 of 498 cases lower, up from 45, and all 63 match. The largest gaps left are method calls (73), tasks (55) and generic calls (30).

## TESTS
- Interpreter: string `+`, `+=`, `.len`, `s[i]` and an index that panics; the comparisons, including a proper prefix; interpolation of integers, `bool`, floats and strings; floats printed in each layout (`2.0`, `0.30000000000000004`, `1.0e16`, `0.00001`, `2.5e-7`, `inf`, `-inf`, `NaN`, `-0.0`, `f32` `0.1`); IEEE division by zero and `NaN != NaN`; string patterns; strings and floats in structs and arrays.
- Printer: the OBJECTIVE program's MIR, pinned.
- Lowering: `char`, a format spec and `x.round<i64>()` are reported unsupported at their spans.
- `tests/mir.rs`: more cases lower, and every one that lowers matches.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints the same through `--emit=mir`'s interpreter as compiled.
- Every MIR file stays at or under 500 lines. `lower.rs` is at 497, so new lowering goes in a new `src/mir/lower_text.rs`.
