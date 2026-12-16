## FEATURE: The experimental MIR lowers the derive intrinsics that read and build values: `derive.fields`, `derive.variant`, `derive.fold`, `derive.index`, `derive.name`, `derive.options`, `derive.build`, `derive.build_variant` and `derive.variants`.

This becomes milestone 360.

## OBJECTIVE
The MIR already lowered `derive.all` and `derive.order`, which give `Eq` and `Ord`. The other derive intrinsics stopped 14 program cases. They are how `std.json` encodes and decodes a struct or enum, how a struct, tuple or enum key is hashed (`Key`), and how a struct's debug form gets its name.

This program reaches all of them:

```lugha
import std.json;

struct Point { x: i64, label: string } with json.Json, Key

enum Shape { Dot, Line(i64, i64), Named(string) } with json.Json, Key

fun main(console: Console) {
    let p = Point { x: 5, label: "q" };
    let text = json.stringify(json.encode(p)).unwrap();
    console.println(text);
    let back: Point = json.decode(json.parse(text).unwrap()).unwrap();
    console.println(back.debug());
    let shapes = [Shape.Dot, Shape.Line(2, 3), Shape.Named("z")];
    for s of shapes {
        let t = json.stringify(json.encode(s)).unwrap();
        let back: Shape = json.decode(json.parse(t).unwrap()).unwrap();
        console.println("{t} -> {back.debug()}");
    }
    match json.decode<Point>(json.parse(r#"{"x": "no", "label": "q"}"#).unwrap()) {
        .Ok(_) => console.println("decoded"),
        .Err(e) => console.println(e.message()),
    }
    match json.decode<Shape>(json.parse(r#"{"Circle": []}"#).unwrap()) {
        .Ok(_) => console.println("decoded"),
        .Err(e) => console.println(e.message()),
    }
    let mut seen: Map<Shape, i64> = Map {};
    seen[Shape.Line(1, 2)] = 1;
    seen[Shape.Line(1, 2)] = 2;
    seen[Shape.Line(2, 1)] = 3;
    seen[Shape.Dot] = 4;
    let mut places: Map<Point, string> = Map {};
    places[p] = "here";
    places[Point { x: 5, label: "r" }] = "there";
    console.println("{seen.len} {seen[Shape.Line(1, 2)]} {places.len} {places[back]}");
}
```

Compiled and interpreted, it prints this and exits with 0:

```
{"x":5,"label":"q"}
Point { x: 5, label: "q" }
"Dot" -> Dot
{"Line":[2,3]} -> Line(2, 3)
{"Named":"z"} -> Named("z")
x: expected an integer, found a string
unknown variant Circle
3 2 2 here
```

## CONTEXT
- **Spec §4, Derivable interfaces, and §3's Intrinsics:** each intrinsic takes a generic function by name and calls it once per field of the block's `Self`, at that field's type.
- **The checker:** `check/derive_intrinsics.rs` gives each intrinsic's shape and result type.
- **Codegen:** `codegen/derive.rs` and `codegen/derive_pairs.rs` unroll them per instance.
- **The MIR before this:** `lower_derive.rs` unrolled `all` and `order` the same way.

## REQUIREMENTS
Each intrinsic is unrolled for the instance's concrete `Self`, as codegen does:
1. **`derive.fields(x, ctx, f)`:** a call `f<F>(ctx, name, x.field)` per field of a struct or tuple, the results an array.
2. **`derive.variant(x, ctx, f)`:**
   - a switch on `x`'s variant;
   - each arm a pair of the variant's name and an array of `f(ctx, variant, payload)` per payload.
3. **`derive.fold(x, init, f)`:**
   - the accumulator threaded through `f(acc, name, part)` per field;
   - for an enum, per payload of the variant at hand, named by the variant.
4. **`derive.index(x)`:** a switch giving the variant's position.
5. **`derive.name(x)`:** the struct's name as written, without its module or type arguments.
6. **`derive.options()`:** the type's `@json` options, a row per option, from the checker's table.
7. **`derive.variants()`:** a `(name, payload count)` row per variant.
8. **`derive.build(ctx, f)`:**
   - each field made by `f(ctx, name, at, of)` in order;
   - the first `Err` is the result, and the fields after it are not made;
   - otherwise `Ok` of the struct.
9. **`derive.build_variant(name, ctx, f)`:**
   - the name compared with each variant's in turn;
   - the matching one built as `build` builds fields, wrapped in `Some`;
   - `None` when no variant has the name.
10. **Out of scope:** `derive.address`, which only handle blocks use and no case reaches.

## DESIGN
- **No new MIR syntax:** every intrinsic lowers to switches, calls, comparisons and aggregates the MIR already has.
- **`lower_derive.rs`** dispatches by name, as before.
- **New `lower_derive_read.rs`:** `derive_read`, with `fields`, `variant`, `fold`, `index`, `name` and `options`.
- **New `lower_derive_build.rs`:** `derive_build`, with `build`, `build_variant` and `variants`, and a `make_variant` helper.

My calls, for review:
- **`derive.index` is a switch over the variants** with a constant per arm, not a new rvalue reading the tag. It needs no new op, the verifier and interpreter stay as they are, and hashing is the only user.
- **The two new files:** `lower_derive.rs` holds the pair intrinsics, so the reading and building ones each get a file rather than pushing it past 500 lines.
- **Tests reach the intrinsics through `std.json`, `Key` and `Debug`:** programs can't write derive blocks of their own, so the program test is in `tests/mir.rs`, which loads `std`.

## TESTS
- **Unit** (`derive_tests.rs`):
  - struct, tuple and enum keys in maps and sets, compared with compiled output;
  - printer pins: a struct's hash calls the step once per field, and an enum's switches on its variants with one step call per payload.
- **`tests/mir.rs`:** the OBJECTIVE program, compared with compiled output.
- **The sweep:** every case that lowers matches. The count goes up from 416.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **`derive.options`, `build`, `build_variant` and `variants`:** the scope first named only `fields` and `fold`. With those two lowered, the same cases stopped next at `options` and then at the building intrinsics, so this PRP took them all.
- **Results:**
  - 428 of 507 cases lower, up from 416, and all 428 match.
  - Two of the 14 derive cases now stop at "a call of a generic function", another gap.
  - 165 MIR unit tests pass.
