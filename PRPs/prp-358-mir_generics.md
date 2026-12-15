## FEATURE: The experimental MIR lowers generic functions by monomorphizing while it lowers: each instance the checker lists becomes its own body, with its type parameters replaced, so the MIR only ever holds concrete types. This becomes milestone 342.

## OBJECTIVE
"A call of a generic function" is the first gap in 35 program cases. "Codegen compiles each instance from its one body by substituting the type arguments into the types the checker recorded" (spec §8, Monomorphization). The MIR should do the same, so the interpreter comparison keeps checking what compiled code does.

```lugha
struct Pair<A, B> { first: A, second: B }

enum Tree<T> { Leaf, Node(Tree<T>, T, Tree<T>) }

fun flip<A, B>(p: Pair<A, B>): Pair<B, A> = Pair { first: p.second, second: p.first };

fun size<T>(t: Tree<T>): i64 = match t {
    .Leaf => 0,
    .Node(left, _, right) => size(left) + 1 + size(right),
};

fun main(console: Console) {
    let p = flip(Pair { first: 1, second: "one" + "" });
    console.println(p.first);
    console.println(flip(p).second);
    let words: Tree<string> = Tree.Node(Tree.Leaf, "x" + "", Tree.Node(Tree.Leaf, "y", Tree.Leaf));
    console.println(size(words));
    let floats: Tree<f64> = Tree.Node(Tree.Leaf, 2.5, Tree.Leaf);
    console.println(size(floats));
    console.println(words.debug());
}
```
prints `one`, `one`, `2`, `1` and `Node(Leaf, "x", Node(Leaf, "y", Leaf))`, as compiled code does (50 objects allocated, 50 freed). Its MIR has five bodies: `main`, `flip<i64, string>`, `flip<string, i64>`, `size<string>` and `size<f64>`. The string instances hold counted values, so they retain and release where the others don't.

## CONTEXT
- Spec §8, Monomorphization: the checker lists every instance reachable from non-generic code, at concrete type arguments, and every concrete type they use; codegen compiles each instance from its one body by substituting the type arguments, and "still never infers a type". Generic structs and enums get one type per instance, named as they print (`Stack<i64>`).
- The checker lists each call's type arguments, in the caller's own type parameters (`Checked.instances`, by call), and records a layout for every concrete struct and enum instance (`Checked.structs`, `Checked.enums`, keyed by the type as it prints). Codegen's lowerer keeps a substitution (`subst`) and applies it to every type it reads; `instance_name` spells an instance `key<args>`.
- The MIR's lowerer refuses a generic function ("a generic function") and a call of one ("a call of a generic function"). Its queue of bodies to lower holds function keys only.

## REQUIREMENTS
1. **One body per instance.** The lowerer's queue holds instances (a key and its type arguments). Each is lowered once, from the function's AST, with its type parameters replaced by its arguments. The body is named as codegen names the instance: `size<string>`, or just the key for a function that isn't generic.
2. **Every type the lowering reads is substituted first:** an expression's checked type, a written type, and a call's or construction's type arguments. Lowering never sees a type parameter.
3. **A call of a generic function** calls the instance named by its substituted type arguments, and queues that instance. This includes instances called from inside other instances, and recursive ones.
4. **Generic structs and enums** lower through the checker's concrete layouts, by their printed names (`Pair<string, i64>`).
5. **Nothing after lowering changes.** Counting, cleanup, the verifier, the printer and the interpreter only ever see concrete bodies.
6. **Out of scope, still unsupported where reached:** methods, generic or not (impl blocks are their own step); calls through an interface bound (`x.show()` on `T: Display`, `<` on `T: Ord`); the prelude's generic functions (`map`, `join`), which aren't lowered; function values and closures.

## DESIGN
- **Lowering** (`lower.rs`): `lower` keeps a queue of `Instance`s, and `seen` holds instance names. `Lowerer` gains `subst: HashMap<String, Type>`, built from the function's type parameters and the instance's arguments. `checked_ty`, `written` and the uses of `Checked.instances` go through one `substituted` helper.
- **Calls** (`lower_expr.rs`): the generic case resolves the callee's arguments through `subst`, names the instance with the same spelling as `codegen::instances::instance_name`, and records it in `called`.
- **Naming:** a small `instance_name` in the MIR, spelled as codegen spells it, so body names match the symbols in `--emit=ir`.

My calls, for review:
- **Monomorphize during lowering, not in a pass over a generic MIR** (agreed in discussion). Counting, cleanup and the verifier all depend on whether a type is counted, and lowering itself depends on concrete types (`+` on strings, field positions, boxing). A generic MIR would need placeholders for all of these. One can still be added in front of this step later.
- **Instances come from the calls lowering reaches,** not from `Checked.monos` up front. That matches how non-generic functions are already found, and it skips instances that only the prelude or unsupported code reaches.
- **Methods are left for their own step,** even generic ones. Impl blocks bring receivers, `mut self` and dispatch through bounds, which is a separate piece of work.

## CHANGES DURING THE BUILD
- **`checked_ty` returns an owned, substituted type** instead of a reference into the checker's table, so no call site can read a type parameter by mistake.
- **The OBJECTIVE's `size<f64>` counts as `size<string>` does:** `Tree<f64>` keeps its recursive slots in boxes, which are counted. A separate test (`keep<i64>` against `keep<string>`) shows an instance that counts next to one that doesn't.
- **Results:** 87 of 498 cases lower, up from 83, and all 87 match. "A call of a generic function" is no longer a gap. Most of its 35 cases now stop at a call through a bound: "a method call" rose from 40 to 50.

## TESTS
- Interpreter: the OBJECTIVE program; an instance calling another instance with its own parameter as the argument (`fun twice<T>(x: T) = pair(x, x)`); explicit type arguments (`pick<i64>(xs)`); a recursive generic; a generic struct holding strings, released correctly (no leak); one function instantiated at an integer and at a string, so one copy counts and the other doesn't.
- Printer: the OBJECTIVE program's body names, and the counting in `size<string>` against `size<f64>`.
- Lowering: a call through a bound (`x.show()` with `T: Display`) stays unsupported.
- `tests/mir.rs`: more cases lower, all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown through the interpreter, with no object left live.
- Every MIR file stays at or under 500 lines.
