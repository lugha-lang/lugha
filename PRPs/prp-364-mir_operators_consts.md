## FEATURE: The experimental MIR lowers the operators it still refuses (`==` and `<` on structs, enums, tuples, `Option`, arrays and `()`; operators through operator blocks; `+` on arrays; the bit operators), constants, `for … of mut` over an array, and a variant used as a function value. This becomes milestone 348.

## OBJECTIVE
Five small gaps stop 45 program cases from lowering:

| Cases | Gap |
|---|---|
| 22 | an operator on this type |
| 10 | a constant |
| 8 | `for … of mut` |
| 5 | a bit operator |
| 1 | a variant as a function value |

Each is lowering work of a kind the MIR already does: calls of block methods, loops over places and wrapper bodies. This program shows all of them:

```lugha
const LIMIT: i64 = 3;
const SQUARES: i64[] = squares(LIMIT);
const ORIGIN: Point = Point { x: 0, y: 0 };

struct Point { x: i64, y: i64 } with Eq, Ord

struct Vec2 { x: f64, y: f64 }

impl Add for Vec2 {
    fun add(self, o: Vec2): Vec2 = Vec2 { x: self.x + o.x, y: self.y + o.y };
}

impl Mul<Vec2> for f64 {
    fun mul(self, v: Vec2): Vec2 = Vec2 { x: self * v.x, y: self * v.y };
}

enum Shape { Circle(f64), Square(f64) }

fun squares(n: i64): i64[] {
    let mut out: i64[] = [];
    for i in 0..n {
        out.push(i * i);
    }
    out
}

fun main(console: Console) {
    console.println(SQUARES.debug());
    let mut xs = SQUARES;
    xs.push(LIMIT);
    console.println("{xs.len} {SQUARES.len}");
    let p = Point { x: 1, y: 2 };
    console.println("{p == ORIGIN} {ORIGIN < p} {p <= p}");
    console.println(("b", 1) > ("a", 9));
    console.println([1, 2] == [1, 2]);
    console.println(Some(3) == Some(3));
    console.println(() == ());
    let v = 2.0 * Vec2 { x: 1.0, y: 2.0 } + Vec2 { x: 0.5, y: 0.5 };
    console.println("{v.x} {v.y}");
    console.println(([1] + [2, 3]).debug());
    let flags: u8 = 0b1010;
    console.println("{flags & 0b0010} {flags | 1} {flags ^ 0xff} {~flags} {flags << 2} {flags >> 1}");
    console.println(-16 >> 2);
    let mut ps = [Point { x: 1, y: 1 }, Point { x: 2, y: 2 }];
    for q of mut ps {
        q.x *= 10;
    }
    console.println("{ps[0].x} {ps[1].x}");
    let make = Shape.Circle;
    match make(1.5) {
        .Circle(r) => console.println(r),
        .Square(s) => console.println(s),
    }
    let n = 70;
    console.println(1 << n);
}
```

Compiled, it prints the following lines, then panics with `shift out of range` and exits 101, with 98 objects allocated and 98 freed. Through the interpreter it must do the same:

```
[0, 1, 4]
4 3
false true true
true
true
true
true
2.5 4.5
[1, 2, 3]
2 11 245 245 40 5
-4
10 20
1.5
```

## CONTEXT
- **Spec §4, Equality and ordering:** `==` on a struct, enum, tuple, `Option` or array calls its `Eq`'s `eq`, either its own `impl Eq` or its derive block's (`prelude/eq.la`). `<`, `<=`, `>` and `>=` on a struct, enum or tuple call `Ord`'s `cmp` and test the `Ordering` it returns. `()` has one value. Codegen does this in `codegen/derive_pairs.rs` (`eq_call`) and `codegen/ordering.rs` (`cmp_method`).
- **Spec §4, operators through generic interfaces:** an operator whose checker-chosen block exists calls that block's method, receiver first, both on a program type (`impl Add for Vec2`) and on a built-in type (`impl Mul<Vec2> for f64`). Codegen does this in `codegen/operators.rs`.
- **Spec §4:** `+` on two arrays makes a new array of both arrays' items.
- **Spec §4, Arithmetic, and §12:**
  - Shifts lose the bits shifted out. An amount below 0 or at least the type's width panics with `shift out of range`.
  - `>>` copies the sign bit for signed types and fills with zeros for unsigned ones.
  - `&`, `|`, `^` and `~` work on the bits.
- **Spec §5, Constants:**
  - Every constant is computed once, before `main`, in `Checked::consts` order. A panic there ends the program.
  - Reading a constant copies it, like a variable.
  - Codegen keeps one global per constant, filled by `lugha_const_init` (`codegen/consts.rs`).
- **Spec §6, `for … of mut`:**
  - The loop variable is the element itself, so changing it changes the array.
  - Changing the array in the body is E0507.
- **`variant_values`:** the checker records a variant used as a value (`Shape.Circle`, `Some`). It is a function taking the payloads and giving the variant.

## REQUIREMENTS
1. **Equality:**
   - `a == b` and `a != b` on a struct, enum, tuple, `Option` or array call the type's `eq`: its own `impl Eq` method, else the covering derive block's instance, lowered from its source where reached.
   - `!=` negates the result.
   - `()` against `()` is `true`, both sides still evaluated.
2. **Ordering:**
   - `<`, `<=`, `>` and `>=` on a struct, enum or tuple call the type's `cmp` in the same way.
   - The result is tested by switching on the `Ordering` variant.
3. **Operator blocks:**
   - `+ - * / %` and unary `-` on a program type call its operator block's method, with `lhs` as receiver and `rhs` as argument.
   - The same holds on a built-in type where the checker chose a block that exists there (`2.0 * v`).
   - Compound assignment (`a += b`) goes the same way, as a call whose result is written back.
4. **Array `+`:** `xs + ys` is a new array holding the items of both. The items are shared with the operands, each getting a holder.
5. **Bit operators:**
   - `&`, `|`, `^`, `<<` and `>>` are binary operators, and `~` is a unary one, with the rules above.
   - Their compound assignments (`&=`, …) work too.
   - A shift out of range panics.
6. **Constants:**
   - Each constant's value is a body of its own, `$const.NAME`.
   - The interpreter runs every such body in `Checked::consts` order before `main` and keeps the result.
   - A read of a constant gives a copy: the reader gets its own holder.
   - At the end of the run, the interpreter lets go of every constant's value before it checks that nothing is left live.
   - A panic in a constant's body ends the program with 101.
7. **`for x of mut xs`** over an array place:
   - The loop runs an index from 0 to the array's length.
   - `x` names the place `xs[i]`, so reading, writing, compound-assigning and calling a `mut self` method on `x` act on the element where it is.
   - `break`, `continue` and `return` work as in a plain `for … of` loop.
   - A loop over a map, or over a user type's `index` (which hands a copy back), stays unsupported.
8. **A variant used as a value** (`let make = Shape.Circle;`):
   - It is a constant naming a wrapper body, `$variant.Shape.Circle`.
   - The wrapper takes an environment and the payloads, and gives the variant, as `$ref.` wrappers do for functions.
9. **Out of scope:**
   - The 9 cases whose gap is inside `json`, `toml` and `http`.
   - Maps.
   - `for … of mut` over a map or through `index`.
   - Panic messages compared on stderr.

## DESIGN
- **`rvalue.rs`:**
  - `BinOp` gains `BitAnd`, `BitOr`, `BitXor`, `Shl` and `Shr`.
  - `UnOp` gains `BitNot`.
  - `Rvalue::Concat` takes arrays as well as strings.
  - `Rvalue::Global(String)` reads a constant.
- **`lower_expr.rs`, binary operators:**
  - On a program type, or a built-in type with a chosen block, an operator goes to a new `lower_operators.rs` (`operator`, `equality`, `ordering`).
  - That file resolves the method as the method-call path does (`derives`, own blocks and hidden callables) and calls it with `finish_call`.
  - `ordering` switches on the result's variant into two blocks that assign `true` or `false`.
- **Constants:**
  - `lower()` lowers each constant's expression as the body `$const.NAME`, taking no parameters.
  - The bodies are emitted in `Checked::consts` order and marked by their name.
  - The interpreter's `run` runs them before `main`. Each result goes into a table of globals, and `Global` reads it with a holder added.
- **`for … of mut`:**
  - The loop variable becomes a binding to a place. That's the lowerer's `captured` mechanism, made general: a name may stand for a place.
  - The place is the array's place with an `Index` step on the loop's index local.
  - The array's length is re-read on each turn, as a plain `for … of` does.
- **Variant values:** `function_value` handles names in `variant_values` with a wrapper, as for `$ref.`.

My calls, for review:
- **Constants as bodies the interpreter runs first, read through `Global`,** with no global place in the MIR. A constant is never written after it is set, so a read-only rvalue is the honest form. It mirrors codegen's `lugha_const_init`, one body per constant instead of one for all, so that each constant shows on its own in `--emit=mir`.
- **`<` as a call and a switch,** with no new comparison rvalue for `Ordering`. A switch is what compiled code does with the returned tag, and the MIR already has one.
- **Bindings to places, generalized from captures,** rather than copying each element in and out. The spec says the loop variable *is* the element, and a copy would add a retain and a write per turn that compiled code doesn't do.
- **The 9 `json`/`toml`/`http` cases stay out.** Their gap is inside the standard library's bodies and has nothing to do with variants as values. It is listed in TODO.

## CHANGES DURING THE BUILD
- **Derive blocks weren't callable yet.** The MIR collected `impl` blocks but not `derive` items, so `derive Eq for struct` and its siblings were never reached. They are now collected. A block covering every struct, tuple or enum takes the type as `Self`, its one argument (`$prelude.Eq@struct.eq<Point>`).
- **`derive.all` and `derive.order` are unrolled in the MIR,** in a new file `lower_derive.rs`, as codegen unrolls them. The rest of those blocks is the prelude's Lugha (`$same`, `$order`, `$ordering`, `$compare`), lowered where reached. So the prelude's free functions are now callables too, which they weren't before.
- **`Option` goes through the enum derive block,** and its variants are switched on like an enum's.
- **`for … of mut` aliases have a scope depth.** A `let` of the same name inside the loop hides the loop variable, as the checker's scoping says. The aliases live beside the closure captures, and `named()` checks them first.
- **The interpreter's start-up:** the constants' bodies run as frames before `main`. Their values are kept on the heap, which every rvalue can reach, and are released before the leak check at the end.
- **Files:** `lower_operators.rs`, `lower_derive.rs`, `lower_consts.rs` and `lower_mut_loop.rs` are new. `is_library` went, since the prelude's functions are now lowered where reached.
- **Results:** 170 of 498 cases lower, up from 137, and all 170 match. 110 MIR unit tests pass, 7 of them new.

## TESTS
- **Interpreter:**
  - The OBJECTIVE program: the same output and exit 101, with nothing leaked.
  - `!=` on structs.
  - An own `impl Eq` and `impl Ord` called instead of the derive.
  - Unary `-` through `Neg`.
  - `+=` through `Add`.
  - Shift edges: by 0; by the width − 1; by the width, which panics; by a negative amount, which panics.
  - `>>` on `i8` −128, and on `u8` 255.
  - A constant reading another constant.
  - A constant whose computation panics, which exits 101 before `main` prints anything.
  - `for … of mut` with `break` and `continue`, and with a `mut self` method on the element.
- **Counting:**
  - An array that `+` makes, holding strings, freed with its items still held by the operands.
  - A copy of a constant changed without changing the constant.
- **Printer:** `bitand _1, _2`, `shl _1, _2`, `global SQUARES`, `fun $const.SQUARES(): i64[]`, `fun $variant.Shape.Circle(_1: env, _2: f64): Shape`, `call Point.cmp@Ord(…)`, and an `eq` call.
- **`tests/mir.rs`:** more cases lower than the 137 today, and every lowered case matches.

All expectations are checked first against compiled lughac runs.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown and exits 101 through the interpreter, with no object left live.
- Every MIR file stays at or under 500 lines.
