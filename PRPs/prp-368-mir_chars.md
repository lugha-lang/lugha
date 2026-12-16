## FEATURE: The experimental MIR lowers `char`: literals, constants, comparison, `match` on characters and their ranges, casts to and from integers, `try_into<char>()`, printing, interpolation and the debug form, so the prelude's `s.chars()`, `char_count()`, `char_from` and the classification and case methods lower too. This becomes milestone 352.

## OBJECTIVE
`char` is the one scalar type the MIR has no type for. Six program cases stop at their first character, and any program that walks a string's characters with `s.chars()` does too, though the prelude does that walk in Lugha with nothing the MIR lacks but `char` itself.

This program shows the whole of it:

```lugha
const QUOTE: char = '"';

fun kind(c: char): string = match c {
    'a'..='z' => "lower",
    'A'..='Z' => "upper",
    '0'..='9' => "digit",
    ' ' | '\t' => "space",
    c if c == QUOTE => "quote",
    _ => "other",
};

struct Glyph { c: char, n: u32 }

fun main(console: Console) {
    let text = "Zoë said \"hi\" 2x 😀";
    let mut kinds: string[] = [];
    for c of text.chars() {
        kinds.push(kind(c));
    }
    console.println(kinds.join(","));
    console.println("{text.len} bytes, {text.char_count()} chars");
    let e = 'é';
    console.println(e);
    console.println("[{e}] {e.to_upper()} {'Q'.to_lower()} {'ß'.to_upper()}");
    console.println("{e as u32} {'A' as i64} {(65 as u8) as char}");
    console.println("{e < 'z'} {'a' == 'a'} {e.is_alphabetic()} {'7'.is_digit()}");
    console.println(['a', '\n', '\'', '😀'].debug());
    console.println((Glyph { c: 'x', n: 'x' as u32 }).debug());
    console.println("{char_from(128512).debug()} {char_from(55296).debug()} {(9731 as u32).try_into<char>().debug()}");
    console.println(to_string('q') + "!");
    let letters: char[] = "héllo".chars().filter(fun(c) = c != 'l').collect();
    console.println(letters.debug());
    console.println("{['b', 'a', 'c'].iter().max().debug()} {kind(QUOTE)}");
}
```

It prints, and exits with 0:

```
upper,lower,other,space,lower,lower,lower,lower,space,quote,lower,lower,quote,space,digit,lower,space,other
22 bytes, 18 chars
é
[é] É q ß
233 65 A
false true true true
['a', '\n', '\'', '😀']
Glyph { c: 'x', n: 120 }
Some('😀') None Some('☃')
q!
['h', 'é', 'o']
Some('c') quote
```

`--emit=mir` shows, among the rest:

```
_20 = const 'é'
_31 = lt _20, const 'z'
_25 = cast _20 as u32
_46 = char _45
_3 = ge _1, const 'a'
```

(the locals' numbers vary; a range pattern is two comparisons, as an integer range is)

## CONTEXT
- **Spec §2, Literals:** a `char` literal is one character in single quotes, or an escape (`'\n'`, `'\u{1F600}'`).
- **Spec §3, Types:** `char` is a Unicode scalar value, U+0000–U+D7FF and U+E000–U+10FFFF.
- **Spec §4, Characters:**
  - `==` and `<` compare code points, so `char` is `Ord`. There is no arithmetic.
  - `c as u32` (or `i32`, `i64`, `u64`) gives its code point, and `b as char` gives the character of a byte `b: u8`. `n.try_into<char>()` and `char_from(n)` give an `Option<char>`, `Some` for a scalar value.
  - `s.chars()`, `s.char_count()`, `char_from` and the methods (`is_alphabetic`, `is_digit`, `is_whitespace`, `is_upper`, `is_lower`, `to_upper`, `to_lower`) are Lugha in the prelude.
- **Spec §5, `match`:** a pattern may be a character literal, a range of them (`'a'..='z'`), or a constant.
- **Spec §6, Printing:** a `char` prints as its character in UTF-8; its debug form is quoted, `'a'`, with `'\''`, `'\\'`, `'\n'`, `'\t'`, `'\r'`, `'\0'` escaped and other characters below U+0020 as `'\u{XX}'`, as the runtime's `lugha_rt_char_quote` does.
- **Spec §8:** a `char` is an `i32`, compared unsigned.
- **MIR today:** integers, their casts (`Rvalue::Cast`), `try_into` (`NumberOp::Convert`), integer patterns and ranges in `match`, text and debug forms by type. No `Ty::Char`: `lower_types.rs` reports "a value of type `char`".

## REQUIREMENTS
1. **The type:** `Ty::Char`, an uncounted scalar, printed `char`.
2. **Literals and constants:** `'é'` is `const 'é'`; a `const` of type `char` lowers like any constant.
3. **Comparison:** `==`, `!=`, `<`, `<=`, `>`, `>=` on two `char`s compare code points.
4. **Casts:**
   - `c as u32` (`i32`, `i64`, `u64`) is `cast _c as u32`, the code point.
   - `b as char` is `char _b`, the character of the byte.
   - `n.try_into<char>()` is `Some` exactly for a scalar value.
5. **`match`:** character literals, `lo..=hi` and `lo..hi` ranges of them, alternatives and guards, as for integers.
6. **Text:** `println(c)`, `"{c}"` and `to_string(c)` give the character in UTF-8.
7. **Debug form:** quoted and escaped exactly as the runtime quotes a `char`, alone or inside arrays, structs, tuples and `Option`s.
8. **Through the prelude:** `s.chars()` (a loop over `Chars`), `char_count()`, `char_from` and the seven methods lower with no special case: they are prelude code using the operations above.
9. **Out of scope,** each staying unsupported and named in the gap list:
   - `char` as a map key or set element (maps and sets aren't lowered).
   - Format specs (`{c:>4}`), which aren't lowered for any type.
   - `as` to or from floats, a separate gap.

## DESIGN
- **Changes:**
  - `ty.rs`: `Ty::Char`.
  - `rvalue.rs`: `Const::Char(char)`, printed `const 'é'` (escaped as its debug form is), `Rvalue::CharOf(Operand)`, printed `char _b`, and `Rvalue::QuoteChar(Operand)`, printed `quote_char _c`.
  - `lower_types.rs`: `Type::Char` becomes `Ty::Char`.
  - Casts (`lower_operators.rs` or wherever `as` is lowered): `char` to an integer is the existing `cast`; `u8 as char` is `char _b`.
  - `try_into<char>()`: the existing conversion, with `Ty::Char` as its target.
  - Patterns: a character literal or range tests the code point as an integer pattern does.
  - The interpreter: a `char` is `Value::Int(code point)`; `Ty::Char` decides how it prints (`interp.rs`'s text, `interp_debug.rs`'s quoted form).
- **Counting and the verifier:** nothing new; `Ty::Char` holds no counted object.

My calls, for review:
- **A `char` is its code point in the interpreter.** Comparison, casts and patterns then reuse the integer paths, as compiled code does with an `i32`. Only printing looks at the type.
- **`u8 as char` is its own rvalue, `char _b`,** not a `cast`: `Rvalue::Cast` names an integer type, and a cast to `char` is the one cast whose target isn't one.
- **No special case for the prelude's char code.** `chars()` is a struct iterator with a `next`, which the MIR lowers since the last step.

## CHANGES DURING THE BUILD
- **No `quote_char`.** The MIR shows a `char`, through a `Debug` bound too, with its own `debug` operation, as it does every built-in type, so nothing reaches the prelude's `derive Debug for char` and its `$string.quote_char`. The rvalue was dropped; the printer and the debug form share one quoting function.
- **Printing a `char`** goes through `text` (`_t = text _c`), since the interpreter prints a value as it holds it, and a `char` is held as its code point.
- **`for b of s`, a string's bytes,** lowers through the array loop: the edge cases use it beside `chars()`.
- **A NaN from two constants is positive.** `interfaces/ord/ord.la` started to lower and sorts `0.0 / 0.0` with `f64.total_order`. LLVM folds an operation on two constants, giving a NaN it makes the positive sign, where x86 dividing at run time sets the sign bit. The interpreter now folds the same way when both operands are constants; at run time it keeps the CPU's NaN, as compiled code does.
- **The `emit_mir` test** that showed an unsupported construct's place used a `char` literal; it now uses a format spec.
- **Results:** 288 of 498 cases lower, up from 284, and all 288 match. 138 MIR unit tests pass, 5 of them new.

## TESTS
- **Interpreter** (in a new `chars_tests.rs`):
  - The OBJECTIVE program: the same output and exit 0, with nothing leaked.
  - The debug form of every escaped character, a control character below U+0020, and a four-byte one.
  - `match` with a range ending `..` (exclusive), alternatives and a guard.
  - `try_into<char>()` at a surrogate, at U+10FFFF and just above, and at a negative number.
  - A string with an invalid UTF-8 sequence through `string_from_utf8`'s `Err`, and `chars()` over a valid one with every width.
- **Printer pins:** `const 'é'`, `const '\n'`, `cast _ as u32`, `char _`, `quote_char _`.
- **`tests/mir.rs`:** every case that lowers still matches. The count of cases that lower goes up from 284.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what the compiled program prints, and exits the same way, through the interpreter.
- Every MIR file stays at or under 500 lines; a file that would pass it is split first.
