## FEATURE: The experimental MIR lowers interface values: converting a value to an interface, calls through one (`mut self` included), converting between interfaces, type patterns, interface defaults, printing and showing one, and generic instances at an interface type. This becomes milestone 350.

## OBJECTIVE
Interfaces are now the biggest part of the language the MIR can't express. About 25 program cases stop at an interface value or a call through one, and most of the 11 "a method call" gaps are calls of an interface's default. Maps, sets and iterators, the next gaps, lean on the prelude's interfaces too.

This program shows the whole of it:

```lugha
interface Named {
    fun name(self): string;
}

interface Shape: Named {
    fun area(self): f64;
    fun grow(mut self, k: f64);
    fun describe(self): string = "{self.name()} of area {self.area()}";
}

struct Circle { r: f64 }
struct Square { side: f64 }

impl Named for Circle { fun name(self): string = "circle"; }
impl Shape for Circle {
    fun area(self): f64 = 3.0 * self.r * self.r;
    fun grow(mut self, k: f64) { self.r *= k; }
}

impl Named for Square { fun name(self): string = "square"; }
impl Shape for Square {
    fun area(self): f64 = self.side * self.side;
    fun grow(mut self, k: f64) { self.side *= k; }
    fun describe(self): string = "a square, side {self.side}";
}

struct BadInput { line: i64 }
impl Display for BadInput { fun show(self): string = "bad input on line {self.line}"; }
impl Error for BadInput {}

fun total<T: Shape>(shapes: T[]): f64 {
    let mut sum = 0.0;
    for s of shapes {
        sum += s.area();
    }
    sum
}

fun names(xs: Named[]): string {
    let mut out = "";
    for x of xs {
        out += x.name() + " ";
    }
    out
}

fun parse(line: i64): Result<i64, Error> {
    if line > 2 {
        return Err(BadInput { line });
    }
    Ok(line * 10)
}

fun run(): Result<i64, Error> {
    let a = parse(1)?;
    let b = parse(3)?;
    Ok(a + b)
}

fun main(console: Console) {
    let mut shapes: Shape[] = [Circle { r: 1.0 }, Square { side: 2.0 }];
    for s of shapes {
        console.println(s.describe());
    }
    let mut copy = shapes[0];
    copy.grow(2.0);
    console.println("{copy.area()} {shapes[0].area()}");
    shapes[1].grow(3.0);
    console.println(total(shapes));
    let pets: Named[] = [shapes[0], shapes[1]];
    console.println(names(pets));
    for s of shapes {
        match s {
            c: Circle => console.println("circle with r {c.r}"),
            _: Square => console.println("some square"),
            _ => console.println("something else"),
        }
    }
    console.println(shapes.debug());
    match run() {
        .Ok(n) => console.println(n),
        .Err(e) => {
            console.println("error: {e}");
            match e {
                b: BadInput => console.println("line {b.line}"),
                _ => console.println("other"),
            }
        }
    }
}
```

Compiled lughac prints this and exits 0. Through the interpreter it must print the same, with nothing leaked:

```
circle of area 3.0
a square, side 2.0
12.0 3.0
39.0
circle square 
circle with r 1.0
some square
[Circle { r: 1.0 }, Square { side: 6.0 }]
error: bad input on line 3
line 3
```

`--emit=mir` shows the tables and the calls through them (a sketch: the local and block numbers will differ):

```
table Circle as Shape { name: Circle.name@Named, area: Circle.area@Shape, grow: Circle.grow@Shape, describe: Shape.describe<Circle> }
…
_5 = box _4 as Shape via Circle
_9 = call dyn _8.describe() -> bb6
_12 = call dyn _3.grow(mut _3, const 2.0) -> bb9
_14 = upcast _13 as Named
_17 = holds _16 Circle
_18 = (_16 as Circle).r
```

## CONTEXT
- **Spec §4, Interface values:**
  - Where the expected type is exactly an interface `I`, a value of a type implementing `I` becomes an `I`. That is the one implicit conversion; the checker records each one in `Checked.conversions`.
  - A `J` value converts to `I` only when `J` extends `I`, and keeps its concrete type: a type pattern still matches it, and each method behaves as it did through `J`.
  - `T` converts to `I` in each instance by its concrete type. `I` is itself a valid type argument (`total<Shape>`), and calls go through the values.
  - A call `s.area()` runs the concrete type's method. A `mut self` call needs a mutable place.
  - An interface value holds its own copy: assigning, passing or storing one copies the value inside, so a `mut self` call through one never changes another.
  - Interface values print as the value inside.
- **Spec §5, Type patterns:** `name: T` matches when the interface value holds a `T` and binds it as a `T`; `_: T` matches without binding. A `match` on an interface value needs a `_` arm.
- **Spec §4, `Error`:** `Result<T, Error>` holds any error, `?` converts a concrete error into it, and `"{e}"` shows it through its type's `Display`.
- **Spec §7, Interface values:** a pair `{ table, box }`. The box is a counted object holding the value. The table, one per (concrete type, interface), holds the type's identity, a box copy function, then the methods in the interface's order. Copying the value adds a holder of the box. Before a `mut self` call, a box with other holders is copied, and the copy replaces it in the place that held it.
- **Codegen:** `codegen/interfaces.rs` (conversion, tables, `method_of`: the type's own method, else the interface's default instanced at the type), `dispatch.rs` (calls through a table, copy before `mut self`), `upcast.rs` (a `J` value's `I` table found at run time from the table it was built with), `show_iface.rs` (the debug form by identity), `printing.rs` (`"{e}"` through `show`'s slot).
- **MIR today:**
  - Methods and associated functions: `lower_calls.rs` (`block_item`, `impl_method`, `call_instance`).
  - `mut` lending, copy-in and copy-out: `Callee` plus the call's `mutable` list.
  - Debug shapes: `lower_methods.rs`. `Ty::Interface` exists only inside them, and the interpreter panics if one is ever shown.
  - Counting already treats `Ty::Interface` as counted.

## REQUIREMENTS
1. **The type:** `Ty::Interface(name)` is a full MIR type: a counted pair of a table and a box.
2. **Tables:**
   - The lowered program carries its tables beside its bodies: one per (concrete type, interface) pair that a conversion reaches.
   - A table names, for each method in the interface's order, the body it runs: the type's own method, or the interface's default instanced at the type (`Shape.describe<Circle>`), as codegen's `method_of` picks.
   - `--emit=mir` prints each table once, before the bodies.
3. **Conversion:**
   - A value at an expression that `Checked.conversions` maps to an interface becomes one: `box _4 as Shape via Circle`, which takes a holder of the value into a new box.
   - In a generic instance where the value's type already is the interface, nothing is converted.
4. **Calls through a value:**
   - `call dyn _8.describe()` takes the value first and runs the table's body for `describe` with the value inside as `self`.
   - A `mut self` method lends the receiver's place, `call dyn _3.grow(mut _3, …)`. The interpreter first copies the box if it has other holders, replaces it in the place, then lends the value inside and writes it back when the call returns or unwinds, as for any `mut` call.
   - `mut` parameters through a dynamic call are lent as for any call.
5. **Between interfaces:** `upcast _13 as Named` keeps the box and gives a `Named` value of the same concrete type whose methods are the ones the value had as a `Shape`, defaults included. In a generic instance at an interface `J`, converting `T` to `I` is an upcast.
6. **Type patterns:**
   - `holds _16 Circle` is `true` when the value's concrete type is `Circle`.
   - `(_16 as Circle)` is the value inside, as a place, read only after `holds`. A binding copies it out, as any `match` binding does.
   - `mut c: Circle` binds its own copy.
7. **Defaults:** a call of an interface's default on a concrete value, `p.describe()` where `Point` doesn't write `describe`, runs the default's instance at `Point`, as codegen does.
8. **Showing:**
   - The debug form of an interface value is the debug form of the value inside, by its concrete type.
   - `"{e}"`, `to_string(e)` and `e.show()` on a value whose interface extends `Display` call `show` through the table.
9. **Counting and leaks:** a box lets go of its value when its last holder goes. The leak check at the end covers boxes.
10. **Out of scope,** each staying unsupported and named in the gap list:
    - Function types as interfaces: a struct implementing `fun(A): R`, and an interface that requires a function type.
    - Actors as interface values (actors aren't lowered).
    - `for … of` over an interface value extending `Iter`, which comes with iterators.
    - Operators through interface values (E0404 anyway).

## DESIGN
- **New files:**
  - `lower_interfaces.rs`: conversion, tables, dynamic calls, upcasts and defaults.
  - `interp_interfaces.rs`: boxes, dispatch, copy before `mut self`, `holds`, and the debug form.
- **Changes:**
  - `mod.rs`:
    - `Rvalue::Box { value, interface, table }`, `Rvalue::Upcast { value, interface }`, `Rvalue::Holds { value, ty }`.
    - A place projection `Inside(Ty)`, printed `(_16 as Circle)`.
    - `Callee::Dynamic { interface, method }`.
    - `pub struct Table { concrete: Ty, interface: String, methods: Vec<(String, String)> }`.
    - `lower` returns a `Program { bodies, tables }`. `print`, `run`, the verifier's callers, `--emit=mir`, `tests/mir.rs` and the test helpers take it.
  - `lower_match.rs`: type patterns as a `holds` test, then the binding from `(_ as T)`.
  - `lower_calls.rs`: a call on an interface value goes to `call dyn`; a call of a default on a concrete type goes to the default's instance.
  - `lower_methods.rs` and `interp_debug.rs`: the interface case of a debug shape becomes real. Each table records its concrete type's shape, and the interpreter shows a box by its table's.
- **The interpreter:**
  - An interface value is a heap object `Boxed { table, value }`.
  - `call dyn` reads the table's body for the method by name and calls it with the value inside as `self`.
  - `upcast` finds the `I` table for the box's concrete type by name, as `lugha_up_` does in codegen. A `J` table's methods include every one of `I`'s, so the derived table is built from the `J` table at lowering's end, one per upcast that the program has.
- **The verifier:** `Inside` reads its base like any projection. `call dyn` reads its operands like any call.

My calls, for review:
- **Tables in the MIR, not looked up by the interpreter.** The MIR is meant to become LLVM IR one day, and codegen builds tables. Printing them also shows which method each value really runs, defaults included.
- **Calls by method name, not slot number.** The printout reads `call dyn _8.describe()`. The slot is the method's position in the interface, so a later step to LLVM can work it out; the interpreter doesn't need it.
- **Copy before `mut self` in the interpreter's call, not as a MIR statement.** Whether a box has other holders is known only at run time, and codegen hides it inside the call too (`rc_own_box`).
- **`lower` returns a `Program`.** Tables belong to the whole program, not to one body. Every caller changes once, mechanically.
- **Function-type interfaces stay out.** They join closures' pairs to tables (`fun_interfaces.rs`) and touch few cases. Iterators through interface values come with `for … of` over iterators, the next gap after this.

## CHANGES DURING THE BUILD
- **Panic locations, added with your approval.** `panic_cancels_sibling.la` started to lower and read whether a caught panic's message starts with `"boom at "`. `lower` now takes the modules, and `panic(msg)` gets ` at file:line:col` as compiled code gives it: folded into a constant message, else joined with `concat`. A `@caller_location` function's panics get none yet, since the MIR doesn't pass its caller's place.
- **Upcasts keep the box's table.** Calls go by method name, and a `J` table names every method of the interfaces `J` extends, so the interpreter's `upcast` changes only the static type. No derived tables are built.
- **A `mut self` call through a value prints as `call dyn mut _16.grow(const 2.0)`,** the receiver before the method.
- **Conversions:** the checker's type of an expression is now the interface it converts to (`checked_ty`), except while its own value is lowered. Printing and `to_string` take their argument as its own type, not the `Display` it converts to.
- **Counting:** an interface value is counted wherever it sits (a `Result<i64, Error>`'s payload too), `Console` aside.
- **Tasks:** a failed task's `Err` is boxed as an `Error` for `join`'s `Stopped.Failed`; `Op::Spawn` names the table.
- **`<fun>`:** a function value's debug form, reached by cases that now lower.
- **Constants' tables:** constants' conversions keep their tables too.
- **`lower` returns a `Program`,** which reads as its bodies (`Deref`), so most callers didn't change.
- **Results:** 256 of 498 cases lower, up from 221, and all 256 match; every case that ran before still runs. 126 MIR unit tests pass, 9 of them new.

## TESTS
- **Interpreter** (in a new `interfaces_tests.rs`):
  - The OBJECTIVE program: the same output and exit 0, with nothing leaked.
  - A `mut self` call through a value shared with another: only the one called changes.
  - A `mut` parameter through a dynamic call.
  - A panic inside a dynamic `mut self` call: the caller's `defer` sees what the method wrote.
  - A default calling another method through `self`.
  - An upcast `Pet` to `Named`, where `Pet` supplies a default of `Named`'s: the `Named` value runs it.
  - A generic instance at an interface type, and one converting `T` to an interface it extends.
  - Type patterns with a guard, nested in `.Some(c: Circle)`, and `mut c: Circle`.
  - `?` into `Result<T, Error>`, `"{e}"`, `to_string(e)` and a type pattern on the error.
  - The debug form of an array of interface values, and of an `Option` holding one.
- **Verifier:** a `call dyn` reading an unassigned local is rejected.
- **Printer pins:** `table Circle as Shape { … }`, `box _4 as Shape via Circle`, `call dyn _8.describe()`, `upcast _13 as Named`, `holds _16 Circle`, `(_16 as Circle).r`.
- **`tests/mir.rs`:** every case that lowers still matches. The count of cases that lower goes up from 221.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what the compiled program prints, and exits the same way, through the interpreter.
- Every MIR file stays at or under 500 lines; a file that would pass it is split first.
