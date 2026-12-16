## FEATURE: The experimental MIR lowers format specifiers (`"{x:>8.2}"`) and `format(template, …)`.

This becomes milestone 356.

## OBJECTIVE
A format specifier stopped every interpolation that used one, and `format` stopped every call. Together about ten cases stopped at one of them. Both are the same thing in codegen: `format`'s template is read into interpolation parts, and each specifier is one call into the runtime.

This program shows the whole of it:

```lugha
struct P { x: i64 }

impl Display for P {
    fun show(self): string = "P{self.x}";
}

fun main(console: Console) {
    let pi = 3.14159;
    let n = 42;
    let small: f32 = 0.1;
    console.println("{pi:.2} |{n:>6}| |{n:<6}| |{n:^7}| {-42:05} {255:#06x} {"ann":*^9}");
    console.println("{-1 as i8:b} {255:X} {8:o} {8:#o} {5:#b} {-5:x} {200 as u8:#x}");
    console.println("|{"Zoë":<6}| |{'é':>3}| |{true:>6}| |{P { x: 7 }:>5}|");
    console.println("{2.5:.0} {0.125:.2} {1.0e300:.1} {small:.3} {small:>8} {-0.0:.1}");
    console.println("{1.0 / 0.0:.2} {-1.0 / 0.0:>6.1} {pi:08.3} {pi:+<9.1}");
    console.println(format("{} has {:>4} items, {{braces}} {:.1}", "box", 12, 2.25));
    console.println(format("[{:^6}] [{:x}]", "mid", 3054));
    let w = 3;
    console.println("{w:0>4} {w:<03}");
}
```

It prints, and exits with 0:

```
3.14 |    42| |42    | |  42   | -0042 0x00ff ***ann***
11111111 FF 10 0o10 0b101 fffffffffffffffb 0xc8
|Zoë   | |  é| |  true| |   P7|
2 0.12 1000000000000000052504760255204420248704468581108159154915854115511802457988908195786371375080447864043704443832883878176942523235360430575644792184786706982848387200926575803737830233794788090059368953234970799945081119038967640880074652742780142494579258788820056842838115669472196386865459400540160.0 0.100      0.1 -0.0
inf   -inf 0003.142 3.1++++++
box has   12 items, {braces} 2.2
[ mid  ] [bee]
0003 3
```

`--emit=mir` shows a specifier as written, with the type it formats:

```
_9 = format _2 as i64, ">6"
_31 = format _30 as string, "*^9"
```

## CONTEXT
- **Spec §6, Format specifiers:**
  - The form is `[[fill]align][#][0][width][.precision][kind]`.
  - Numbers align right by default, everything else left. A centred gap's odd character goes right.
  - The fill is any character but a brace. Widths count characters.
  - `#` adds `0x`, `0b` or `0o`. `0` pads a number with zeros after its sign and prefix, and is ignored when an alignment is given.
  - `.precision` is for floats only, written as C's `%.*f`.
  - `x`, `X`, `b` and `o` are for integers only, two's complement at the type's width.
  - Any other value is padded as the text `print` writes.
- **Spec §6, `format`:** the template is a literal; `{}` is a hole, `{:spec}` a hole with a specifier, and `{{`/`}}` are braces.
- **Codegen** (`codegen/format.rs`):
  - It parses the specifier with `crate::format::parse`.
  - It calls `lugha_rt_fmt_int`, `lugha_rt_fmt_float` or `lugha_rt_pad` (`runtime/text/format.c`).
  - `format` is lowered as interpolation through `crate::template::parts`.

## REQUIREMENTS
1. **The rvalue:** `{x:spec}` lowers to `format _x as T, "spec"`.
   - `T` is the integer or float type.
   - For anything else, `_x` is the value's `Display` text and `T` is `string`.
2. **Writing it:** the interpreter writes what the runtime writes.
   - Integers in each base: two's complement at the type's width, with `#`'s prefix.
   - Floats: their shortest text without a precision. With one, C's `%.*f`: ties to even on the exact binary value, and `inf`, `-inf`, `nan`, `-nan`.
   - Padding: by characters, the zeros after the sign and prefix.
3. **`format(template, …)`** lowers as the interpolation its template reads as, as codegen does.
4. **Out of scope:** nothing the spec allows.

## DESIGN
- `Rvalue::Format(Operand, Ty, String)`, the specifier kept as written and parsed again by the interpreter, as codegen parses it again.
- `lower_text.rs`: `formatted`, using `display_text` for the text of a non-number.
- New `interp_format.rs`: `format`, `fixed`, `padded`, `zero_padded`, following `runtime/text/format.c` line for line.

My calls, for review:
- **The specifier as text in the rvalue,** not its parsed parts. The printer shows it as written, and the parsed form has one source, `crate::format::parse`, as codegen's has.
- **Rust's `{:.p$}` for `%.*f`.** Both write the exact binary value's decimal expansion, rounded to nearest with ties to even. Only the non-finite values need C's spelling, written by hand.

## TESTS
- **Unit:**
  - New `format_tests.rs`: the OBJECTIVE program, compared with compiled output; a printer pin for `format _ as i64, "#06x"` and `as string, "*^5"`.
  - `interp_format.rs`: padding by characters and centring, zeros after the sign and prefix, and C's rounding and spellings.
- **`tests/mir.rs`:** every case that lowers still matches. The count goes up from 362.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **Two tests used a format spec as their unsupported example** (`tests/emit_mir.rs` and `lower.rs`'s): they now use `() < ()`, still "an operator on this type".
- **Results:** 371 of 498 cases lower, up from 362, and all 371 match. 153 MIR unit tests pass.
