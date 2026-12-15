## FEATURE: The experimental MIR lowers the remaining method calls it can reach: the number methods, `impl` blocks for built-in types, and the prelude's methods on `Option` and `Result`. This becomes milestone 345.

## OBJECTIVE
27 program cases stop at "a method call". These calls fall into four groups:

| Group | Cases | Examples |
| --- | --- | --- |
| Number methods, built into the checker and codegen | 10 | `300.truncate<u8>()`, `x.saturate<i32>()`, `k.round<f64>()`, `a.wrapping_add(10)`, `x.count_ones()`, `x.to_bits()` |
| `impl I for T` where `T` is a built-in type | 3 | `2.5.label()`, `true.label()`, `ps.label()` on an array |
| The prelude's methods, written in Lugha | 3 | `r.unwrap()`, `sync(false).is_ok()`, `run(console).unwrap()` |
| Out of scope (std modules, capabilities, closures, `derive`) | 11 | `json.stringify(…)`, `net.interfaces()`, `good.and_then(fun(n) = …)`, a `derive`d `close` |

This PRP covers the first three groups.

```lugha
interface Label { fun label(self): string; }

impl Label for f64 { fun label(self): string = "{self} m"; }
impl Label for bool { fun label(self): string = if self { "yes" } else { "no" }; }

fun main(console: Console) {
    console.println(300.truncate<u8>());
    console.println((-1).truncate<u8>());
    console.println(300.saturate<u8>());
    console.println(2.5.round<i64>());
    console.println((-2.5).floor<i64>());
    console.println(7.try_into<u8>().debug());
    let b: u8 = 255;
    console.println(b.wrapping_add(3));
    console.println(b.checked_add(10).debug());
    console.println(12.count_ones());
    console.println(1.5.to_bits());
    console.println(2.5.label());
    console.println(true.label());
    let found: Option<string> = Some("x" + "y");
    console.println(found.unwrap());
    let parsed: Result<i64, string> = Err("bad" + "");
    console.println(parsed.is_ok());
    console.println(parsed.unwrap_or(4));
    console.println(1.0e20.round<i64>());
}
```
Compiled, this prints `44`, `255`, `255`, `3`, `-3`, `Some(7)`, `2`, `None`, `2`, `4609434218613702656`, `2.5 m`, `yes`, `xy`, `false`, `4`, then panics with `conversion out of range` and exits 101 (40 objects allocated, 40 freed). The interpreter must do the same.

## CONTEXT
- Spec §4, conversions: `try_into`, `truncate`, `saturate`, `round`, `floor`, `ceil`, each with its exact rule; `round`, `floor` and `ceil` panic with `conversion out of range` when the target can't hold the result or on NaN to an integer.
- Spec §4, the integer methods table: `wrapping_*`, `checked_*` (an `Option`), `saturating_*`, `rotate_left`/`rotate_right`, `count_ones`, `leading_zeros`, `trailing_zeros`, `kb`/`mb`/`gb` (overflow panics as `*` does). Also `to_bits` and `f64.from_bits`/`f32.from_bits`.
- The checker types these in `check/builtins.rs` and `check/conversions.rs`; codegen implements them. They have no Lugha body.
- Codegen names an `impl` for a built-in type `Label@f64.label`, and the prelude's `Option` methods `$prelude/$option.unwrap<string>`.
- The MIR doesn't lower the prelude or std today (`is_library`): a call into them is unsupported.

## REQUIREMENTS
1. **Number methods** lower to one new rvalue, `Rvalue::Number(NumberOp, Vec<Operand>)`. The op names the method and, for a conversion, the target type. The printer writes them as they're called: `_3 = truncate<u8> _2`, `_4 = wrapping_add _2, const 3`. The interpreter computes each exactly as spec §4 defines it.
2. **Panics:** `round`, `floor` and `ceil` may panic, and `kb`, `mb` and `gb` may overflow. They count as panic points for unwinding, like an arithmetic operator. The others never panic.
3. **`impl I for T` for a built-in `T`** (a number, `bool`, `char`, `string`, an array, `Option`) lowers like any other method. Calls reach it directly, qualified, or through a bound. Bodies are named as codegen names the symbols, without `lugha_fn_`: `Label@f64.label`.
4. **The prelude's methods** on `Option` and `Result` are lowered from their Lugha source when a lowered program reaches them, as codegen compiles only what's reached. Their bodies are named as codegen names them (`$prelude/$option.unwrap<string>`). A prelude body that uses something the MIR doesn't support is reported at the prelude's span, as any other gap. std modules stay out.
5. **Out of scope:** std (`json`), capabilities and `Console`'s own methods (`read_bytes`), closures (`and_then` with a function), `derive` blocks, interface values.

## DESIGN
- **`mir/mod.rs`:** `Rvalue::Number`, and `NumberOp` with one variant per method; conversions carry the target `Ty`.
- **New `mir/lower_numbers.rs`:** maps a checked call to its `NumberOp`, using the checker's types for the receiver and the target. It's called from `builtin_method`.
- **New `mir/interp_numbers.rs`:** the arithmetic, using Rust's own integer and float operations where they match the spec (`wrapping_add`, `checked_add`, `count_ones`, `to_bits`) and the spec's own rule for each conversion.
- **`lower_calls.rs`:** `callables` takes `impl` blocks for built-in types and the prelude's `Option` and `Result` blocks. `method_call` accepts any receiver type the checker resolved to one of them.
- **`unwind.rs`:** `may_panic` counts `round`, `floor`, `ceil` and `kb`/`mb`/`gb`.

My calls, for review:
- **One rvalue for all number methods,** not one per method. They are pure functions of their operands and differ only in arithmetic, so one variant keeps every pass that walks rvalues unchanged in shape.
- **The prelude's methods lowered from their Lugha source,** not built into the MIR. That's how codegen treats them. It also means the MIR tests them like any program, and each prelude method that lowers covers every program using it.
- **Only `Option` and `Result` from the prelude** in this step: they're what these cases reach. The rest of the prelude (arrays' helpers, iterators, maps) needs closures or interface values first.

## CHANGES DURING THE BUILD
- **`kb`, `mb` and `gb` are prelude methods,** not built-ins (`impl i16 { fun kb(self): i16 = self * 1024; }`), so they come with the prelude's blocks rather than as number ops.
- **The rvalue also carries the receiver's type,** `Rvalue::Number(op, ty, operands)`, so the interpreter knows each operation's width.
- **Two ways to reach a block's item, as codegen has:** a call the checker marks as through an interface (`checked.derived`) finds the covering block with `derives.target_at`, which is how `2.5.label()` and a bound reach `Label@f64.label`. A call the checker gives a key to (`$prelude.$option.unwrap`) is found by that key. The prelude's `Option` block has a hidden owner like a built-in type's, while its `Result` block is an ordinary enum block.
- **A checker accessor:** `Derives::params_of(owner)` gives a hidden block's parameter names, which the body's types (`T` in `fun unwrap(self): T`) need.
- **Body names use the MIR's dotted keys,** `$prelude.$option.unwrap<string>`, as the MIR's other bodies do (`geometry.dist`), not codegen's slashed symbol.
- **Older tests:** the `round` example left the unsupported list. The bound test now shows a `Display` bound reaching `impl Display for bool` in the prelude and stopping inside it, at the prelude's `to_string`.
- **Results:** 107 of 498 cases lower, up from 98, and all 107 match. Four cases still stop at "a method call": a `derive`d method, `s.slice`, and two that reach `to_bytes` inside the prelude.

## TESTS
- Interpreter: the OBJECTIVE program, ending in the `conversion out of range` panic with nothing leaked; each conversion at its edges (a negative to unsigned `truncate`, a float `saturate` with NaN and infinities, `round` halves away from zero, `try_into` that fails); `checked_div` by zero and `MIN / -1`; `rotate_left` with a negative count; `f64.from_bits` reading back `to_bits`.
- An `impl` for an array and for `Option`, called through a bound; a qualified call `Label.label(2.5)`.
- The prelude: `unwrap` on `None` panicking with its message; `unwrap_or`, `is_ok`, and a generic instance at two types.
- Printer: a `Number` rvalue and a prelude body's name.
- `tests/mir.rs`: more cases lower, all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown through the interpreter and exits 101, with no object left live.
- Every MIR file stays at or under 500 lines.
