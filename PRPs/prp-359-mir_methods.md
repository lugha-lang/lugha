## FEATURE: The experimental MIR lowers methods taking `self` and associated functions, from a type's own `impl` block and from `impl I for T`, generic or not, called directly, qualified (`Shape.area(r)`), or through a bound in an instance. This becomes milestone 343.

## OBJECTIVE
After generics, "a method call" is the MIR's biggest gap but one (50 cases). About 20 of them call a user's methods: `size`, `label`, `area`, `make`, `total`. Methods are functions with a receiver, and monomorphizing already gives every instance its concrete types, so a call through a bound names one concrete method.

```lugha
interface Shape {
    fun area(self): f64;
    fun name(self): string;
}

struct Circle { r: f64 }
struct Rect { w: f64, h: f64 }

impl Circle {
    fun new(r: f64): Circle = Circle { r: r };
}

impl Shape for Circle {
    fun area(self): f64 = 3.0 * self.r * self.r;
    fun name(self): string = "circle";
}

impl Shape for Rect {
    fun area(self): f64 = self.w * self.h;
    fun name(self): string = "rect";
}

struct Stack<T> { items: T[] }

impl<T> Stack<T> {
    fun size(self): i64 = self.items.len;
    fun top(self): Option<T> = if self.items.len > 0 { Some(self.items[self.items.len - 1]) } else { None };
}

fun describe<S: Shape>(s: S): string = s.name() + " {s.area()}";

fun main(console: Console) {
    let c = Circle.new(2.0);
    console.println(c.area());
    console.println(describe(c));
    console.println(describe(Rect { w: 2.0, h: 3.5 }));
    console.println(Shape.area(Rect { w: 1.0, h: 0.5 }));
    let s = Stack { items: ["a" + "b", "c"] };
    console.println(s.size());
    console.println(s.top().debug());
}
```
prints `12.0`, `circle 12.0`, `rect 7.0`, `0.5`, `2` and `Some("c")`, as compiled code does (27 objects allocated, 27 freed). Its bodies include `Circle.new`, `Circle.area@Shape`, `describe<Rect>` calling `Rect.name@Shape`, and `Stack<string>.top`.

## CONTEXT
- Spec §8, symbols: methods and associated functions are `<Type>.<name>` (`Point.dist`); a method of an `impl I for T` block adds `@` and the interface (`Circle.area@Shape`); a generic instance puts the type's arguments on the type, then the method's own (`Stack<string>.push`, `Stack<string>.tag<f64>`). Spec §4, Calling an item: `Shape.area(c)` calls item `area` of `Shape` on `c`.
- The checker records a direct method call's key (`Checked.callees`), a generic method's type arguments (`Checked.instances`), and for a call through a bound or a nominal interface's item, the interface and its arguments (`Checked.nominal_calls`), which `check::impls::find` turns into the implementing block. Qualified calls are in `Checked.qualified`.
- Codegen resolves these in `codegen/methods.rs`: the type's own block, then the interface's block for the type (`impl_method`), then instances by the receiver's type arguments.
- A `self` receiver is a value, read as any parameter is. A `mut self` receiver changes the caller's place, which the MIR, having no references, can't yet express.

## REQUIREMENTS
1. **Methods are lowered as functions** whose first parameter is the receiver, named `self`. Their bodies are named as their symbols are: `Circle.area@Shape`, and for an instance the type's arguments on the type, then the method's own (`Stack<string>.top`, `Stack<string>.tag<f64>`). A generic `impl` block's parameters and a method's own parameters both go into the instance's substitution.
2. **`x.m(args)`** on a struct or enum calls the method of the type's own block, or of the `impl I for T` block the checker's nominal call names, with `x` as the first argument. A generic type's method is the instance at the receiver's type arguments, plus any of its own.
3. **`T.f(args)`**, an associated function, calls `T.f` with no receiver. **`I.m(x, args)`**, qualified, is `x.m(args)`.
4. **Through a bound** (`s.area()` with `S: Shape` in `describe<Rect>`), the call names the concrete type's block method, since the instance's substitution makes the receiver concrete.
5. **A `self` receiver borrows,** as a parameter does: the caller keeps it, and the method neither retains nor releases it unless it stores it.
6. **Out of scope, still unsupported where reached:** `mut self` methods and `mut` parameters ("a `mut self` method", the next step); an interface's default methods and derived methods; interface values (dynamic calls); methods of built-in types (integers, floats, strings) and the prelude's methods; actors.

## DESIGN
- **Finding bodies** (`lower.rs`): `lower` collects methods beside functions: for each `impl` block, its methods by key (`Owner.name`, the parsed name carrying `@Interface`), with the block's type parameters. The queue's instances name either.
- **Calls** (new `src/mir/lower_calls.rs`): method-call resolution moves out of `lower_expr.rs`. It handles qualified calls, associated functions, a type's own and interface methods by the checker's tables, and instance naming. Ordinary function calls keep their path and share the argument lowering.
- **Receivers:** the receiver is lowered as the first operand, settled as any argument is. A `mut self` method is refused at the call.

My calls, for review:
- **`mut self` waits for its own step.** 74 program files use it, so it matters, but writing back to the caller's place needs a design: in-place access through a reference, or copy-in/copy-out with a write-back on return and on unwinding. Counting and cleanup differ between the two. Done separately, that choice gets its own PRP.
- **Default and derived methods wait too.** A default method's body is generic over `Self` and lives in the interface, and derived ones live in `derive` blocks of the prelude. Both need finding bodies outside `impl` blocks.
- **Method resolution follows codegen's order** (own block, then the interface's block), so the two can't pick different methods.

## CHANGES DURING THE BUILD
- **Function and method calls share one path,** `call_instance` in `lower_calls.rs`, which lowers the receiver and arguments and names the instance. The old function-call code in `lower_expr.rs` now only resolves its key and arguments.
- **A type's own `debug` method now runs** as any own method does, since own methods win over the debug form. The test that had called it unsupported checks its output instead. The old "a method call" example in `lower.rs`'s unsupported tests is now a `mut self` call.
- **A method's instance takes its arguments from the checker** when it recorded them (the block's, then the method's own), and otherwise from the receiver's type arguments, as codegen does through a bound.
- **Results:** 94 of 498 cases lower, up from 87, and all 94 match. "A method call" fell from 50 to 28.

## TESTS
- Interpreter: the OBJECTIVE program; a method calling another method of its type; a generic method with its own type parameter on a generic type; a method receiving and returning strings, with no leak; two types implementing one interface, both through the same generic function; `Shape.area(r)`; a module's type's method (`geometry.Vec2.len`).
- Printer: method body names, `Stack<string>.top` among them.
- Lowering: a `mut self` call stays unsupported, with its message.
- `tests/mir.rs`: more cases lower, all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown through the interpreter, with no object left live.
- Every MIR file stays at or under 500 lines.
