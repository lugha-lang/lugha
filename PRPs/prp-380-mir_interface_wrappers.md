## FEATURE: The experimental MIR lowers function values and actor handles as interface values, structs used as functions, and functions' own types.

This becomes milestone 364.

## OBJECTIVE
Six program cases stop at values the MIR can't box yet:
- `concurrency/actors/as_interface.la` and `generic_interface.la`: an actor's handle as an interface value;
- `functions/as_interfaces/objective.la`: a function value as `Pricing`, an interface requiring `fun(i64): i64`;
- `functions/as_interfaces/kinds.la`: a call of `job()` where `job: Job`;
- `functions/as_interfaces/struct_impl.la`: a struct called as a function, and passed where a function is expected;
- `functions/as_interfaces/generic_closures.la`: a function's own type, which generic code is specialised over.

Compiled code bridges each one. This PRP does the same in the MIR, by synthesising small bodies; the interpreter needs nothing new. This program:

```lugha
interface Pricing: fun(i64): i64 {}

interface Named {
    fun name(self): string;
}

interface Job: fun(): i64 + Named {}

struct Answer {}

impl Named for Answer {
    fun name(self): string = "answer";
}

impl fun(): i64 for Answer {
    fun call(self): i64 = 42;
}

impl Job for Answer {}

struct Scale { k: i64 }

impl fun(i64): i64 for Scale {
    fun call(self, x: i64): i64 = x * self.k;
}

interface Counter {
    fun add(mut self, n: i64);
    fun total(self): i64;
    fun twice(self): i64 = self.total() * 2;
}

actor Tally { n: i64 }

impl Counter for Tally {
    fun add(mut self, n: i64) { self.n += n; }
    fun total(self): i64 = self.n;
}

fun total(rule: Pricing, xs: i64[]): i64 {
    let mut sum = 0;
    for x of xs {
        sum += rule(x);
    }
    sum
}

fun apply(f: fun(i64): i64, x: i64): i64 = f(x);

fun main(console: Console, root: Scope) {
    let rate = 3;
    console.println(total(fun(x: i64): i64 = x * rate, [1, 2]));
    let job: Job = Answer {};
    console.println("{job.name()}: {job()}");
    let s = Scale { k: 4 };
    console.println("{s(2)} {apply(s, 3)}");
    let mut c: Counter = root.spawn(Tally { n: 0 });
    c.add(5);
    console.println("{c.total()} {c.twice()}");
}
```

Compiled and interpreted, it prints this and exits with 0:

```
9
answer: 42
8 12
5 10
```

## CONTEXT
- Read first:
  - `src/codegen/interfaces.rs` (`table`: a function value's `call` slot, an actor's send slots);
  - `src/codegen/fun_interfaces.rs` (`call_own`, a struct turned into a function value);
  - `src/mir/lower_interfaces.rs` (`table`, the refusals this removes);
  - `src/mir/lower_closures.rs` (function values, environments, `call_value`);
  - `src/mir/lower_actors.rs` (`actor_method`, `Op::Message`);
  - `src/mir/lower_types.rs` (`convert`: `Type::Own` refused today);
  - `src/mir/lower_expr.rs` (`call`: "a call of a function value").
- New files:
  - `src/mir/lower_wrappers.rs`: the synthesised bodies;
  - `src/mir/wrappers_tests.rs`: its unit tests.
- Spec: sections 4 (function types as interfaces; a struct implementing `fun(…)`) and 6 (actors; a handle converts to an interface the actor implements). The MIR has no section in the spec: its §11 row and "Changes" line are updated.
- Decisions: none open. Nothing on the build path changes.

## REQUIREMENTS

### Must Do
- **A function's own type lowers as a function value,** `Ty::Fun` of its parameters and result. Generic instances are still made per own type, as now for any type argument; a call of a value of an own type is a call of a function value.
- **A function value as an interface value.** Its table's `call` is a synthesised body: it takes the function value and the arguments and calls it. Any other method comes from the interface's default or ancestor, as for any type.
- **A call of an interface value whose interface requires a function** (`job()`, `rule(x)`) is `call dyn job.call()`.
- **A struct or enum implementing `fun(…)`:**
  - called as a function (`s(2)`), it calls its `call` method;
  - converted to a function type (`apply(s, 3)`), it becomes a closure whose environment holds the value, and whose body calls `call` on it.
- **An actor's handle as an interface value.** Its table's methods are synthesised bodies, each sending the message a direct call would send (`Op::Message`): waiting for a result when the method gives one, as `actor_method` decides. An interface default (`twice`) runs inside the actor: its message's body is the default's instance at the actor's state. A generic actor gets a table per instance.
- Every synthesised body passes the verifier and the counting pass like any other.

### Must NOT Do
- No new op or rvalue, and no change to the interpreter: every bridge is an ordinary body.
- Don't fix a `Ref`'s debug form around a hand-written `Debug` here. The runtime's form cuts a `Ref` cycle short, so the interpreter would have to call a body from inside its own debug printing, and that is a design question of its own. It stays unsupported, with one case.
- Never change codegen.

## DESIGN
- **Judgement calls, for review:**
  1. **Own types are erased in the MIR, not kept apart.** Codegen calls an own type's code directly, which is an optimisation. The MIR passes the pair and calls through it: the same behaviour, and the generic instances stay one per own type, so a later pass can make the call direct.
  2. **Synthesised bodies get names that can't collide with a program's:**
     - `call@fun(i64): i64`: a function value's slot;
     - `Scale as fun(i64): i64`: a struct's closure;
     - `Tally.add@Counter`: an actor's send.
     Each name holds a character Lugha's names can't.
  3. **One body per table slot, not a general "bridge" op.** The interpreter, the verifier and the counting pass already handle bodies, and MIR→LLVM will treat them like any other code.
  4. **Wrappers are lowered from typed MIR, not source.** No Lugha text is generated and re-checked: each wrapper is a handful of blocks built directly, as `derive_build` does.
  5. **Leave out the `Ref` debug fix** (see Must NOT Do), against what I said when proposing this PRP.
- **Security:** none: no `unsafe`, no new dependency, nothing on the build path.

## TESTS
- [ ] `wrappers_tests.rs`: a closure as `Pricing` runs, and its table's `call` names the synthesised body (printer pin).
- [ ] `wrappers_tests.rs`: `job()` on a `Job` value lowers to `call dyn _n.call()` and runs.
- [ ] `wrappers_tests.rs`: a struct called as a function, and passed as one, gives what its `call` gives.
- [ ] `wrappers_tests.rs`: an actor's handle as an interface value: a method returning nothing doesn't wait, one returning a value does, and a default runs inside the actor (it sees the state's latest value).
- [ ] `wrappers_tests.rs`: a generic actor's two instances get two tables.
- [ ] `wrappers_tests.rs`: an own type in a generic instance lowers, and every synthesised body verifies with no leak at exit.
- [ ] `tests/mir.rs`: the OBJECTIVE program, interpreted, prints what the compiled one prints.
- [ ] `tests/mir.rs`: the sweep: the six cases above lower, run and match.

## ACCEPTANCE
- [ ] The sweep: 452 programs lower and run, all match; no function or actor interface value is left in the gap list.
- [ ] `cargo test --lib mir` and `--test mir --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row and "Changes" line, CHANGELOG, TODO and `skill/SKILL.md`'s `milestone:` updated.

## CHANGES DURING THE BUILD
- **A message through a bound.** `as_interface.la` also sends a message where the handle's type is a type parameter bound by the interface (`fill<T: Store>(s: T)`), which stopped at "a message to a method an interface gives". The checker names no function there, only the interface (`nominal_calls`), so the message's body is now found through the actor's state, as the table's slots find it.
- **An actor's slot is named `send Tally.add@Counter`,** not `Tally.add@Counter` as planned: that is already the name of the state's method, the body the message runs.
- **`lower_expr.rs` stays under 500 lines** by keeping the new dispatch in `lower_wrappers.rs`: `converted_to` (an interface value, or a struct made a function value), `called_through_call` and `is_function_value`. `table` takes its slots through a new `slot_item`.
- **`fun_interface_key` is public in the checker,** so the MIR finds a struct's `call` through the same interface key.
- **The sweep:** 453 of 507 cases lower and run, all matching: the six cases, and one more that reached a struct called as a function. 29 lower but need the system. The commonest gaps left are extern C calls and C pointers (`c_malloc`, `puts`, `strlen`, `abs`, `raise`, `CPtr`, `Ctx`), a constant pattern of one type, a hand-written `Debug` inside a `Ref`, and a program's own `Console`.
