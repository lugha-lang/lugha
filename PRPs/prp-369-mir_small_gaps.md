## FEATURE: The experimental MIR closes a set of small gaps.

- Calls into other modules, std's included, and std's float functions (`math.sqrt` and kin).
- Integer limits (`i64.MAX`) and `as` into a float.
- `parse_f64`, `parse_u64` and `include_bytes`.
- `debug(x)`, `eprint` and `eprintln`.
- Printing, interpolating and `to_string` of a struct or enum through its `Display`.
- Constant patterns (`== LIMIT`) and the `()` pattern.

This becomes milestone 353.

## OBJECTIVE
Each gap stops only a few cases, but together they are about forty: the largest share of what is left that needs no new runtime machinery. The user asked for them in one bundle, built overnight with the calls below made for review.

This program, beside a module `shapes.la`, shows the whole of it:

```lugha
// shapes.la
public const UNIT: f64 = 1.5;
public struct Size { public w: i64, public h: i64 }
impl Display for Size {
    fun show(self): string = "{self.w}x{self.h}";
}
public fun area(s: Size): i64 = s.w * s.h;
public fun square(n: i64): Size = Size { w: n, h: n };
```

```lugha
// main.la
import shapes;
import std.math;
import std.random;

const LIMIT: i64 = 10;

enum Level { Low, High }

impl Display for Level {
    fun show(self): string = match self { .Low => "low", .High => "high" };
}

fun log(console: Console, s: string) {
    console.eprintln("log: {s}");
}

fun main(console: Console) {
    let s = shapes.square(3);
    console.println("{shapes.area(s)} {s} {shapes.UNIT}");
    console.println(s);
    console.println(to_string(Level.High) + " " + "{Level.Low}");
    console.println(math.sqrt(2.0));
    console.println("{math.pow(2.0, 10.0)} {math.floor(-1.5)} {math.round(2.5)} {math.clamp(15, 0, 10)}");
    console.println(math.sqrt(2.0 as f32));
    let mut rng = random.seeded(7);
    console.println(rng.below(100) < 100);
    console.println("{i64.MAX} {i8.MIN} {u8.MAX} {u64.MAX}");
    let small: u8 = 200;
    let half: f32 = 0.5;
    console.println("{small as f64} {(small as i16) as f32} {half as f64} {7 as f64 / 2.0}");
    console.println("{parse_f64("3").debug()} {parse_f64("-1.5e3").debug()} {parse_f64(".5").debug()} {parse_f64("5.").debug()} {parse_f64("1e999").debug()}");
    console.println("{parse_u64("18446744073709551615").debug()} {parse_u64("-1").debug()}");
    let n = debug(LIMIT + 1) * 2;
    console.println(n);
    let o: Option<i64> = Some(10);
    let a = match o { .Some(== LIMIT) => "limit", .Some(_) => "some", .None => "none" };
    console.println(a);
    let () = log(console, "unit");
    let r: Result<(), string> = Ok(());
    match r {
        .Ok(()) => console.println("ok"),
        .Err(e) => console.println(e),
    }
    let ok = true;
    console.println(match ok { true => "yes", false => "no" });
}
```

It prints, and exits with 0:

```
9 3x3 1.5
3x3
high low
1.4142135623730951
1024.0 -2.0 3.0 10
1.4142135
true
9223372036854775807 -128 255 18446744073709551615
200.0 200.0 0.5 3.5
Some(3.0) Some(-1500.0) None None Some(inf)
Some(18446744073709551615) None
22
limit
ok
yes
```

On stderr it writes `[…/main.la:33] LIMIT + 1 = 11` and `log: unit`.

## CONTEXT
- **Spec §4, Casts:** `as` never loses information. An integer becomes a float only when the float holds every value of its type, and `f32` becomes `f64`. A float never becomes an integer through `as` (E0469).
- **Spec §4, Integer limits:** `i64.MAX`, `u8.MIN` and kin are constants.
- **Spec §5, `match`:** `== e` matches a value equal to `e`, which must be a constant or a literal.
- **Spec §6, Input:**
  - `parse_f64(s)` is `Some` for an optional `-`, digits, an optional `.` and digits, and an optional exponent, nothing else. `".5"`, `"5."`, `"inf"` and `"nan"` give `None`.
  - `parse_u64` is prelude Lugha.
  - `include_bytes(path)` is the file's bytes, read when the program is compiled.
- **Spec §6, `debug(x)`:** it writes `[file:line] <x as written> = <x's debug form>` to stderr and returns `x`.
- **Spec §6, Printing:** `print`, `println`, `to_string` and `"{x}"` take a value's `Display` text: its `show`.
- **std.math** wraps `$float.sqrt` and kin, which codegen compiles to LLVM's intrinsics and libm.
- **MIR today:**
  - Only the main package's and the prelude's functions are lowered; std's are filtered out, so `math.sqrt` stops.
  - A module's function called by path (`shapes.square(3)`) is read as an enum variant.
  - Printing takes only numbers, `bool`, `char` and strings. Interpolation also takes an interface value, through `show`.

## REQUIREMENTS
1. **Modules:** a call of a function in another module, by its path, lowers as a call. std's modules lower where reached, as codegen compiles them.
2. **std's float built-ins:** `$float.sqrt`, `exp`, `ln`, `log10`, `sin`, `cos`, `tan`, `floor`, `ceil`, `round`, `pow`, `atan2` and `from_f64` lower to one rvalue, computed in `f32` for an `f32`.
3. **Integer limits:** `T.MAX` and `T.MIN` of an integer type are constants.
4. **`as` into a float:** from an integer or a float, as the checker allows it, is `cast _x as f64` (or `f32`).
5. **Parsers and includes:**
   - `parse_f64(s)` is its own rvalue, following the runtime's grammar exactly.
   - `parse_u64` and `parse_i64`'s prelude kin call their prelude function, as codegen does.
   - `include_bytes` is a constant array of the file's bytes.
6. **Stderr:**
   - `console.eprint(x)` and `console.eprintln(x)` print as `print` does, to stderr.
   - `debug(x)` writes its line there and gives `x`, evaluated once.
   - The interpreter doesn't keep stderr, as `tests/mir.rs` compares only stdout.
7. **`Display` text:** printing, interpolation and `to_string` of a struct or enum call its `show`. This is the same text interpolation gives an interface value.
8. **Patterns:**
   - `== e` compares the value with `e` for numbers, `bool`, `char` and strings.
   - `()` always matches.
9. **Out of scope,** each staying unsupported and named in the gap list:
   - `== e` on a struct (it needs the type's `Eq`).
   - Format specs and `format()`.
   - Maps and sets.
   - `Ref`/`Weak`.
   - A struct called as a function.

## DESIGN
- **New:**
  - `NumberOp::Float(name, FloatTy)`, printed `$float.sqrt<f64>`.
  - `Rvalue::ToFloat(Operand, FloatTy)`, printed `cast _x as f64`.
  - `Rvalue::ParseFloat(Operand)`, printed `parse_f64 _s`.
  - `Callee::Print { newline, stderr }`, printed `Console.eprintln`.
- **Changed:**
  - `lower_calls.rs` lowers every module's functions where reached.
  - `call()` reads a key that names a function as a call before it tries a variant.
  - `lower_data.rs`'s `field` gives `T.MAX`/`T.MIN` from `Type::int_limit`.
- **`Display` text** (`lower_text.rs`'s `display_text`): for a struct or enum it finds `show` through `item_of(ty, DISPLAY, …)` and calls the instance. It is shared by printing, interpolation and `to_string`.

My calls, for review:
- **std lowers like any module.** Codegen compiles std's functions where a program reaches them. Filtering them out only hid gaps; nothing in std needs a special case.
- **The interpreter drops stderr.** The tests compare stdout, as `tests/programs` does for the compiled program when there is no `.stderr` file. Keeping it would need a second writer through `interpret`, which nothing reads yet.
- **`debug(x)` copies `x` into a fixed local** and reads it twice, for the form and the result. `x` is evaluated once, as codegen does.
- **`parse_f64` is an rvalue, not a call of a runtime function.** The runtime's function is C, and the MIR has no C. Rust's parser rounds to nearest, as `strtod` does, after the same grammar check.

## TESTS
- **`tests/mir.rs`:**
  - The OBJECTIVE program, two files, prints exactly what the compiled one prints, and exits 0.
  - Every case that lowers still matches. The count goes up from 288.
- **Unit:**
  - A task returning `Ok(v)` joins to `Ok(v)`, found when `task_err.la` started to lower.
  - Printer pins for `cast _ as f64`, `parse_f64 const "1"` and `Console.eprintln`.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **`join` of a task returning `Ok(v)` gave `Ok(Ok(v))`** in the interpreter: `Stopped` wrapped the call's own `Result`. It now gives the call's `Ok`, as compiled code does.
- **A task's `Err` failed its scope with the error unboxed.** A plain scope's `Failure` holds an `Error`, so the interpreter now boxes the error there, as it did for `Stopped.Failed`.
- **`scope<E>`'s failure holds the error itself.** `rt.scope_enter` now carries `typed` for a scope written `scope<E>`, printed `rt.scope_enter<s typed>`.
- **The old test that `n as f64` is unsupported** was replaced. Every cast into a float the checker accepts now lowers, and a float never casts to an integer.
- **Results:** 332 of 498 cases lower, up from 288, and all 332 match. 141 MIR unit tests pass.
