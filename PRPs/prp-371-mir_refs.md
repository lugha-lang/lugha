## FEATURE: The experimental MIR lowers `Ref` boxes and `Weak` handles, and the interpreter collects dead cycles.

- `Ref.new`, `get`, `set`, `update` and `is`.
- `Weak.new` and `w.get()`.
- Debug forms: `Ref(…)` for a cycle, and `Weak(…)`.
- An interpreter collector that frees boxes only a cycle holds, as the runtime's does.

This becomes milestone 355.

## OBJECTIVE
`Ref<T>` is the one value copies share and change, and the only way to make a cycle. About twenty cases stopped at their first box. The interpreter also had no way to free a cycle, so any program that made one would have ended with objects leaked.

This program shows the whole of it:

```lugha
struct Node { value: i64, next: Option<Ref<Node>> }

struct TreeNode { name: string, kids: Ref<TreeNode>[], parent: Option<Weak<TreeNode>> }

fun parent_name(node: Ref<TreeNode>): string = match node.get().parent {
    .Some(w) => match w.get() {
        .Some(p) => p.get().name,
        .None => "(gone)",
    },
    .None => "(root)",
};

fun ring(n: i64): i64 {
    let first = Ref.new(Node { value: 0, next: None });
    let mut last = first;
    for i in 1..n {
        let node = Ref.new(Node { value: i, next: None });
        last.update(fun(m) = Node { value: m.value, next: Some(node) });
        last = node;
    }
    last.update(fun(m) = Node { value: m.value, next: Some(first) });
    let mut sum = 0;
    let mut at = first;
    for i in 0..n {
        let node = at.get();
        sum += node.value;
        if let .Some(next) = node.next {
            at = next;
        }
    }
    sum
}

fun gone(): Weak<string> {
    let r = Ref.new("temporary");
    Weak.new(r)
}

fun main(console: Console) {
    let r = Ref.new(1);
    let s = r;
    s.set(2);
    r.update(fun(x) = x * 10);
    console.println("{r.get()} {s.get()} {r.is(s)} {r.is(Ref.new(20))}");
    let xs = Ref.new([1, 2]);
    let copy = xs.get();
    xs.update(fun(a) { let mut b = a; b.push(3); b });
    console.println("{copy.debug()} {xs.get().debug()} {xs.debug()}");
    let a = Ref.new(Node { value: 1, next: None });
    a.set(Node { value: 1, next: Some(a) });
    console.println(a.debug());
    console.println("{ring(1000)} {ring(10)}");
    let root = Ref.new(TreeNode { name: "root", kids: [], parent: None });
    let kid = Ref.new(TreeNode { name: "kid", kids: [], parent: Some(Weak.new(root)) });
    root.update(fun(t) = TreeNode { name: t.name, kids: [kid], parent: t.parent });
    console.println("{parent_name(kid)} {parent_name(root)} {kid.debug()}");
    let w = gone();
    console.println("{w.get().is_some()} {w.debug()}");
    let kept = Ref.new("kept");
    let wk = Weak.new(kept);
    console.println("{wk.get().is_some()} {kept.get()}");
}
```

It prints, and exits with 0, leaving nothing live:

```
20 20 true false
[1, 2] [1, 2, 3] Ref([1, 2, 3])
Ref(Node { value: 1, next: Some(Ref(…)) })
499500 45
root (root) Ref(TreeNode { name: "kid", kids: [], parent: Some(Weak(…)) })
false Weak(…)
true kept
```

## CONTEXT
- **Spec §4, Shared boxes:**
  - `Ref<T>`'s whole API is `Ref.new(v)`, `get`, `set`, `update(f)` (`r.set(f(r.get()))`) and `is`.
  - Copies share the box. Nothing reaches inside it in place.
- **Spec §4, Weak references:**
  - `Weak.new(r)` and `w.get()`, which gives `Option<Ref<T>>`, `.None` once the box is freed.
  - A box is freed after its last holder's last use.
- **Spec §6, Printing:**
  - `Ref(<contents>)`, with `Ref(…)` for a box already being printed further out.
  - `Weak(…)`, never the contents.
- **Spec §7 and `runtime/memory/cycles.c`:**
  - Only a box can close a cycle. A box whose count drops but stays above zero is a suspect.
  - When a task's suspects reach a threshold (256 at first, adapting between 64 and 100,000), it collects at its next scheduling point and when it ends. Collection is by trial deletion.
  - Freeing runs no Lugha code, so only a `Weak` can see it.
- **The checker** records `Ref.new` and `Weak.new` as the callees `$Ref.new` and `$Weak.new`.

## REQUIREMENTS
1. **Types:** `Ty::Ref(T)`, counted, and `Ty::Weak(T)`, which holds nothing, printed `Ref<i64>` and `Weak<i64>`.
2. **Operations:**
   - `Ref.new(v)` is `ref_new _v`, which keeps `v`'s holder.
   - `r.get()` is `ref_get _r`, a copy with a holder of its own.
   - `r.is(s)` is `same _r, _s`.
   - `Weak.new(r)` is `weak_new _r`.
   - `w.get()` is `weak_get _w`.
3. **`set`:** the statement `set _r, _v`. It changes the shared box in place, never a copy, and lets go of what the box held.
4. **`update(f)`:** `ref_get`, a call of `f`, then `set`, in that order.
5. **Debug forms:** `Ref(…)` for a box met again while printing it; `Weak(…)` always.
6. **The collector:**
   - The interpreter counts suspects as the runtime does.
   - At any terminator, once the suspects reach the threshold, and before the end-of-run leak check, it frees every object only cycles hold.
   - What a freed object held that is still alive loses that holder.
7. **Out of scope,** each staying unsupported and named in the gap list:
   - A hand-written `Debug` inside a box's contents (the nested case PRP-370 left).
   - `() < ()`.
   - Read-modify-write through `index`.

## DESIGN
- **New files:**
  - `lower_refs.rs`: `box_call`, tried after the built-in functions.
  - `interp_cycles.rs`: the heap's box operations and `collect`.
- **New in the MIR:**
  - `Statement::Set(Place, Operand)`, shaped like `Push`: a place holding the box, and a value it keeps.
  - `Rvalue::RefNew`, `RefGet`, `WeakNew`, `WeakGet`. `RefNew` stores its operand, as `Box` does, so counting moves or retains it.
- **The heap:**
  - `Contents::Cell(Value)` for a box.
  - `Value::Weak(ObjRef)`, the slot and its generation, which no count includes.
  - `alive(r)` says whether the generation still matches.
  - `printing`, the boxes being printed, in a `RefCell` since the debug printer reads the heap without changing it.

My calls, for review:
- **A `Weak` is a generation-checked slot,** not a counted weak cell as in compiled code. The heap already gives a freed slot a new generation, so a stale `Weak` reads `None` with nothing more to count.
- **The interpreter collects over its whole heap,** not a list of suspects. It is simpler and gives the same answer: anything held from outside a cycle is reached from what is. The suspects only decide when it runs.
- **Collection runs at any terminator, not only at ticks.** Ticks exist only in programs that spawn, while compiled code collects at scheduling points in every program. A terminator is a safe point, every value being in a local.
- **One threshold for the whole run,** not one per task: no output can depend on the difference, as only a `Weak` sees when a collection ran, and tests check that loosely (`live < 3000`).

## TESTS
- **Unit** (new `refs_tests.rs`):
  - The OBJECTIVE program: the same output and exit 0, with no leak at the end. The ring and the self-loop are collected.
  - 3,000 dead cycles: a fresh `Weak` reads `Some`, and fewer than 3,000 of the old ones do, once the collector has run.
  - Printer pins: `Ref<i64>`, `Weak<i64>`, `ref_new`, `set`, `ref_get`, `weak_new`, `weak_get`, `same`.
- **`tests/mir.rs`:** every case that lowers still matches. The count goes up from 349.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **A closure inside a constant ran as a constant.** The interpreter started every body named `$const.…` before `main`, and a closure in a constant's value is named `$const.D.0`. It ran with no arguments. Only bodies taking nothing run as constants now; a closure takes at least its environment. `constants/pure/generic.la` found it, once maps and boxes let it lower.
- **The interpreter's "read when it holds nothing" names the body** it happened in.
- **Results:** 362 of 498 cases lower, up from 349, and all 362 match. 148 MIR unit tests pass.
