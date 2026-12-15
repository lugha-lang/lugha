## FEATURE: The experimental MIR lowers `mut self` methods and `mut` parameters as copy-in/copy-out: the caller's place lends its value to the call and gets it back when the call ends, by returning or by a panic. This becomes milestone 344.

## OBJECTIVE
`mut self` and `mut` parameters change the caller's place (spec §4). 74 program files use `mut self`, and the MIR refuses both ("a `mut self` method"). The MIR has no references, so it needs a way to express "this call changes that place".

```lugha
struct Counter { n: i64, log: string[] }

impl Counter {
    fun add(mut self, by: i64) {
        self.n += by;
        self.log.push("+{by}");
    }

    fun reset(mut self) {
        self = Counter { n: 0, log: ["reset" + ""] };
    }

    fun risky(mut self) {
        self.n = 99;
        if self.log.len > 0 { panic("halfway"); }
    }
}

fun bump(mut c: Counter, by: i64) {
    c.add(by);
    c.add(by);
}

fun main(console: Console) {
    let mut c = Counter { n: 0, log: [] };
    c.add(2);
    bump(mut c, 5);
    console.println(c.n);
    console.println(c.log.debug());
    let mut cs = [c, Counter { n: 1, log: [] }];
    cs[1].add(10);
    cs[0].reset();
    console.println(cs[1].n);
    console.println(cs[0].log.debug());
    defer console.println("after the panic: {c.n}");
    c.risky();
}
```
prints `12`, `["+2", "+5", "+5"]`, `11` and `["reset"]`, then panics, and its `defer` prints `after the panic: 99`. It exits 101, as compiled code does (52 objects allocated, 52 freed). The last line shows that a panic partway through a `mut self` method leaves the caller's place as the method left it.

## CONTEXT
- Spec §4, `mut self` methods: "changes the caller's value in place"; the receiver is a place rooted at a `let mut` (E0501), a variable, field or element; inside, `self` and its parts can be assigned and `self` replaced whole. No aliasing (E0508): no argument of the call may be rooted in the receiver.
- Spec §4, `mut` parameters: `bump(mut c, 2)` changes `c` when the call returns; the argument is a mutable place (a `let mut`, a `mut` parameter, `mut self`, or a part of one) that no other argument overlaps; passed by pointer through direct calls and bounds.
- The AST marks a `mut` argument `ExprKind::Pass(PassMode::Mut, place)` and a `mut` parameter `Param::mode`. A receiver is `mut` when `Receiver::mutable`.
- Compiled code passes the place's address. A caller's `defer` running during the unwind sees what the method wrote before it panicked.

## The two designs
1. **A reference into the caller's place.** The call passes the place's address. The callee's parameter is a new kind of value, a reference, and every place rooted at it reads and writes through to the caller's frame. This is what codegen does. The MIR would gain a reference type, and the interpreter would resolve places across frames.
2. **Copy-in/copy-out.** The call moves the value out of the caller's place into the callee's parameter. The callee owns it and may change or replace it. When the call ends, by returning or by unwinding, the parameter's last value moves back into the place. Swift defines `inout` this way.

**I recommend copy-in/copy-out.** The checker's no-aliasing rules (E0508, and no overlapping `mut` arguments) mean nothing can see the place while the call runs. So the two designs are observably the same, as long as the value goes back on a panic too. The MIR stays without references, every place stays inside its own frame, and the counting rules stay as they are: in the callee, a `mut` parameter is an owned local that is held on entry and still held at `return` and `resume`. A reference would touch every place access, and the verifier's ownership checks with it.

## REQUIREMENTS
1. **A call's `mut` arguments** are places, listed on the call. The interpreter takes each value out of its place at the call and writes the callee's parameter back into that place when the call returns or unwinds out of the callee. The place is made unique on the way in, as any write makes it.
2. **In the callee, a `mut` parameter** (or `mut self`) is owned. It holds a value on entry, can be assigned in part or replaced whole (the old value released, as for an owned local), and is still held at `return` and at `resume`. Nothing in the callee releases it, and cleanup blocks leave it alone.
3. **Lowering:** a `mut self` call passes its receiver's place, a variable, field or element (`cs[1].add(10)`). `f(mut c)` passes `c`'s place. Methods with `mut self`, functions with `mut` parameters, through bounds as well.
4. **Counting in the caller:** a `mut` argument is neither a copy nor a move. The place holds its value before and after the call, so it gets no `retain` and no `release`.
5. **Verifier:** a `mut` argument must be a place whose local holds a value. In the callee, a `mut` parameter must hold a value at `return` and at `resume`, and is never released.
6. **Printer:** `_5 = call Counter.add(mut _2, const 2) -> bb3`; a `mut` parameter prints `mut _1: Counter`.
7. **Out of scope:** an interface value as a `mut` receiver (interface values aren't lowered); actors; `push`, `pop` and `clear`, which already change their place.

## DESIGN
- **Types:** `Terminator::Call` gains `mutable: Vec<u32>`, the indexes of the arguments passed `mut` (each an `Operand::Place`). `Body` gains `mutable: Vec<Local>`, its `mut` parameters.
- **Counting** (`count.rs`): `owned` includes a body's `mutable` parameters. `return` and `resume` read them, so liveness keeps them held to the end and no release is placed before. The cleanup step (`unwind.rs`) leaves them out of what it releases.
- **Interpreter:** `Frame` remembers, for the call it waits on, which places lent their values. On `return`, and when an unwinding frame is left, the callee's `mut` parameters go back into those places before the caller continues.
- **Lowering** (`lower_calls.rs`): a `mut self` receiver and `mut` arguments lower with `place_of`, not as values.

My calls, for review:
- **Copy-in/copy-out over references**, for the reasons above. If the MIR later needs references (for borrowing views, or to optimize), they can come in then without changing what this step shows.
- **A `mut` parameter is owned in the callee,** not borrowed. That lets `self = …` release the old value through the counting pass's ordinary rules, instead of a special case.

## CHANGES DURING THE BUILD
- **A `mut` parameter is lent, not owned,** in the counting pass. The PRP called it owned, but then the pass would release it at its last use. Instead nothing releases it at its last use, and cleanup blocks leave it alone. A whole write (`self = …`) releases what it held first, as a field write does. The verifier tracks it as owned, starting held on entry. It must hold a value at `return` and `resume`, and it doesn't count as "held with no unwind block".
- **Made unique by the interpreter on the way in:** a lent place is read through the same path a write takes, so each array and box on the way becomes the caller's own. The callee's own writes make the value itself unique, as any write does.
- **The old "unsupported" tests for `mut self` are gone,** as it now lowers.
- **Results:** 98 of 498 cases lower, up from 94, and all 98 match. Most programs with `mut self` stop next at another gap: tasks, interface values or the prelude's methods.

## TESTS
- Interpreter: the OBJECTIVE program, including the value written back on a panic; `mut self` on a field and on an element; `self` replaced whole (no leak); a `mut` parameter passed on as `mut` to another call; a `mut self` method through a bound; an array element made unique before its method changes it (another holder unchanged).
- Verifier: rejects a callee releasing its `mut` parameter, and one returning without holding it.
- Printer: a call with a `mut` argument, and a body with a `mut` parameter.
- `tests/mir.rs`: more cases lower, all match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean. `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what is shown through the interpreter and exits 101, with no object left live.
- Every MIR file stays at or under 500 lines.
