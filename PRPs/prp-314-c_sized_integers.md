## FEATURE: C's `long`, `size_t` and kin in `extern` declarations, right on every target: milestone 298

## OBJECTIVE

A binding declares C's own integer types, and it is right on 64-bit Linux, a Mac, Windows, 32-bit ARM and WebAssembly alike. Lugha code sees them as its usual `i64` and `u64`:

```lugha
extern fun strlen(s: string): c_size;
extern fun labs(x: c_long): c_long;
extern fun strtoul(s: string, end: CPtr, base: i32): c_ulong;

fun main(console: Console) {
    let n: i64 = strlen("lugha");
    console.println("{n} {labs(-7)}");
}
```

prints `5 7` on every target. Today `strlen` declared as returning `i64` reads garbage in its top half on 32-bit ARM and wasm32, where `size_t` is 4 bytes, and `labs` declared with `i64` is wrong on 64-bit Windows, where `long` is 4 bytes.

Passing a value C's type can't hold there panics instead of cutting it short: `labs(3_000_000_000)` on 32-bit ARM is `panic: 3000000000 doesn't fit C's long (32 bits) here at main.la:5:24`.

## CONTEXT

- **Read first:**
  - the checker's extern types: `src/check/env.rs` (what may cross), `out_params.rs`, `mut_params.rs`, `callbacks.rs`, `exports.rs`, `structs.rs`/`layouts.rs` (extern struct fields);
  - codegen at the boundary: `src/codegen/externs.rs`, `c_calls.rs`, `out_params.rs`, `callbacks.rs`, `exports.rs`, `structs.rs`, the `c_abi*.rs` files;
  - `src/codegen/targets.rs` (`pointer_bytes`), `src/driver/c_header.rs` (C prototypes), `src/driver/jni.rs` (E0487);
  - `tests/arm32/known.txt` (the `strlen` case), `tests/programs/c/`.
- **Spec:** section 8, "Allowed types" (the table this extends), `out`/`ptr`/`mut` parameters, arrays, callbacks, `extern struct`, functions C calls by name; section 4 (`as` never loses information, integer sizes fixed). The Draft's Part 9 (a target changes where a program runs, not what it means).
- **Decisions:** 233 (this one), 232 (4-byte pointers; integers keep their sizes), 234 (wasm32). None open.

## REQUIREMENTS

### Must Do

- **Six types,** each C's own width on the target and seen by Lugha code as a fixed type:

  | Written | C type | Lugha sees | 32-bit ARM, wasm32 | 64-bit Windows | 64-bit Linux, Mac, Android |
  | --- | --- | --- | --- | --- | --- |
  | `c_long` | `long` | `i64` | 32 bits | 32 bits | 64 bits |
  | `c_ulong` | `unsigned long` | `u64` | 32 | 32 | 64 |
  | `c_size` | `size_t` | `i64` | 32 | 64 | 64 |
  | `c_ssize` | `ssize_t` | `i64` | 32 | 64 | 64 |
  | `c_intptr` | `intptr_t` | `i64` | 32 | 64 | 64 |
  | `c_uintptr` | `uintptr_t` | `u64` | 32 | 64 | 64 |

- **Where they may be written,** wherever a number crosses to or from C:
  - an `extern fun`'s parameters and result;
  - `out`, `ptr` and `mut` parameters (C's `long *`, `size_t *`);
  - an `extern struct`'s or `extern union`'s fields, laid out at C's width;
  - a callback's parameters and result (`direct`, `spawned`, `realtime`);
  - a Lugha function C calls by name (`extern fun name(…) { … }`), its parameters and result.
- **At the boundary:**
  - Lugha to C: the `i64`/`u64` is narrowed to C's width; a value that doesn't fit panics, at the call (or the field write), naming the value, the C type and its width there. Where C's width is 64 bits nothing is checked: the value passes as it is.
  - C to Lugha: widened, sign-extended for the signed types and zero-extended for the unsigned ones; never fails.
  - Inside Lugha the value is an `i64` or `u64` like any other: `strlen(s) + xs.len` needs no conversion.
- **Reading an extern struct's field** of these types gives the `i64`/`u64`; writing one narrows, as an argument does.
- **The C header** (`build --shared`) names C's types: `long`, `unsigned long`, `size_t`, `ptrdiff_t` for `c_ssize` (standard C, the same width as `ssize_t`, which MSVC lacks), `intptr_t`, `uintptr_t`.
- **Hover and the language server** show the type as written (`c_size`), and say what Lugha sees (`i64`).
- **The 32-bit ARM `strlen` case** (`tests/programs/c/runtime/extern_types.la`) declares `c_size`, and leaves `tests/arm32/known.txt`.
- **Docs:** the spec's section 8 table and its own paragraph, the skill's C-interop page, the error page, CHANGELOG, TODO.

### Must NOT Do

- **No pointer-sized integer in Lugha itself** (`isize`/`usize`): Lugha's integers keep one size everywhere (decision 233).
- **Not anywhere else:** a `let`, a field of a plain struct, a type argument, an array element (`c_long[]`) or a view's element. C's arrays of `long` would need a copy at the boundary; arrays stay numbers of fixed width.
- **No change to existing declarations:** `i64` in an extern still means `int64_t`, so no binding changes meaning.
- **Not in Kotlin's or Java's door (`--jni`):** Java has no such types; refused there as unsigned types and structs are (E0487).
- **No C `int`, `short` or `long long` types:** they are `i32`, `i16` and `i64` on every target Lugha builds for.

## DESIGN

- **Names:** `c_` prefixed, as Rust's `core::ffi` and Zig name them, so a binding reads like its C header. Built-in type names, as `i64` is.
- **In the checker:** an annotation of one of these resolves to `I64`/`U64` for every expression's type, so codegen and the rest of the checker see ordinary integers. What C's width is lives beside the extern's signature (its parameter plans, the struct's layout), where codegen reads it at the boundary. Codegen never infers it (core rule 3).
- **Widths** come from the target table: `Target::c_long_bytes()` (4 on 32-bit targets and Windows, else 8) and `pointer_bytes()` for the rest.
- **Passing structs** by value: a field of these types is an integer of C's width in each `c_abi*` classification, as an `i32` or `i64` field is.
- **New diagnostic, E0488** (the next unused checker code): `` `c_long` is C's own type: it's written only where Lugha meets C `` at the type, with help naming where it may go and "write `i64` here; a `c_long` C gives is an `i64`". Its page in `docs/errors/`.
- **The panic** reuses the bounds panic's path, with the call's location: `` <value> doesn't fit C's <type> (<bits> bits) here ``.
- **No new crate, no `unsafe`.** Nothing security-sensitive: no change to how C is compiled or linked.

## TESTS

- [ ] Unit (`src/codegen/targets.rs`): `c_long_bytes()` per target: 4 for both 32-bit ARM, wasm32 and both Windows; 8 elsewhere.
- [ ] Unit (checker): each type in each allowed place checks, with the expression's type `i64`/`u64`; E0488 for a `let`, a plain struct field, a type argument, an array and a view; E0487 in a `--jni` export.
- [ ] Unit (codegen): the IR on x86-64 Linux passes `c_long` and `c_size` as `i64` with no check; on 32-bit ARM as `i32` with a check and a widening, `c_ulong` zero-extended.
- [ ] `tests/programs/c/sized/` (new), run natively against libc: `strlen`, `labs`, `strtoul`, an `out n: c_size` (`snprintf`'s length through a C file of the case's own), an extern struct with a `c_long` field read and written, a callback taking a `c_size`. Their output is the same on every target.
- [ ] `tests/arm32.rs` and `tests/wasm.rs`: the same cases on 32-bit ARM under qemu and as a wasm module (where C's width is 32 bits), and a narrowing that panics; `tests/arm32/known.txt` loses the `strlen` case.
- [ ] `tests/windows.rs`: `labs` and a `c_long` struct field under Wine, where `long` is 32 bits and `size_t` 64.
- [ ] `tests/exports.rs`: a function C calls taking a `c_size` and returning a `c_long`, and its header line.
- [ ] `tests/explain.rs`: E0488's page.

## ACCEPTANCE

- [ ] The objective's program prints `5 7` natively, on 32-bit ARM under qemu, as a wasm module (through a C caller), and on Windows under Wine.
- [ ] `cargo test --lib`, `--test programs`, `--test arm32`, `--test wasm`, `--test windows`, `--test exports`, `--test explain` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Docs updated: the spec (section 8, the error table, §11 row, the change list), the skill's C-interop page, E0488's page, CHANGELOG, TODO.

## DECIDED HERE (for review)

1. **The six types and their names** (`c_long`, `c_ulong`, `c_size`, `c_ssize`, `c_intptr`, `c_uintptr`). C's `int`, `short` and `long long` get none: their widths are the same on every target Lugha has.
2. **`c_size` is seen as `i64`,** not `u64`: Lugha's lengths and indices are `i64`, so `strlen(s)` adds to `xs.len` directly. A `size_t` above `i64`'s range can't come from a real address space; one would panic rather than wrap.
3. **A narrowing that doesn't fit panics** at the call, as `as` never loses information; nothing is checked where C's width is 64 bits.
4. **Allowed in every place a number crosses to C** (parameters, results, `out`/`ptr`/`mut`, extern struct fields, callbacks, functions C calls), and nowhere else (E0488), not even arrays: C's `long[]` can't be a Lugha array's memory where widths differ.
5. **The header writes `ptrdiff_t` for `c_ssize`:** standard C, the same width, and MSVC has no `ssize_t`.
6. **`--jni` refuses them** with the existing E0487.

## CHANGED WHILE BUILDING (for review)

1. **A callback's result is cut to C's width, not checked:** C's entry into a callback has no source location to report a panic at, so it converts as C's own `(long)` cast would. Arguments, `out`/`ptr`/`mut` values, struct fields written and a function C calls' result going the other way are as planned: an argument or field write that doesn't fit panics where it is written.
2. **How it's carried:** the checker gives every expression `i64`/`u64` and keeps `Type::CInt` only in the written types' table, extern structs' fields and callbacks' plans, which are what codegen reads at the boundary. Codegen settles each width for the target as lowering starts (`Target::c_long_bytes`, `pointer_bytes`), so layouts and C signatures follow with no other change.
3. **Two declarations of one C function** must agree on these types as written (E0306): `i64` and `c_long` are different C types, though Lugha sees both as `i64`.
4. **Hover** shows an extern's signature as written (`fun strlen(s: string): c_size`); expressions show `i64`.
5. **Tests:** the program with its own C file is `tests/c_sized.rs` (native, 32-bit ARM under qemu, Windows under Wine, wasm32 under wasmtime, the header), rather than `tests/programs/`, whose cases have no C files; `tests/programs/c/sized/` holds libc's case and E0488's.
