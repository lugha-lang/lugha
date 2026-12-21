## FEATURE: a `Ref`'s debug form in `--via=mir` builds when its contents print through a hand-written `impl Debug`.

This becomes milestone 392.

## OBJECTIVE
A `Ref` whose contents reach a hand-written `impl Debug` stops the MIR's build:

```lugha
struct Item { n: i64 }
impl Debug for Item { fun debug(self): string = "{self.n}"; }
struct Node { items: Item[], me: Option<Ref<Node>> }

fun main(console: Console) {
    let r = Ref.new(Node { items: [Item { n: 1 }], me: None });
    console.println(r.debug());
}
```

```
$ lughac run --via=mir ref.la
error: unsupported in MIR: a hand-written `impl Debug`
```

The MIR writes a `Ref`'s debug form with its built-in debug form, which can't call Lugha partway. After this PRP it is written as the default build writes it: `Ref(<contents>)`, with the contents printed in Lugha, or `Ref(…)` for a box this task is already printing further out (a cycle). The runtime keeps the stack of boxes being printed, one per task.

**Measured before writing,** with a temporary patch (reverted):
- **The suite program** (`concurrency/printing/ref_cycles.la`, the last one the MIR didn't lower) builds from the MIR and matches at `-O0` and `-O2`, with nothing left live. Two tasks print cycles side by side, preempted partway.
- **A small program:** a cycle through a struct with a hand-written `Debug`, a `Ref` of such a struct, and `debug(…)` of one. It prints as the default build does in compiled code and in the interpreter.
- **The compiled sweep** (`tests/mir_build.rs`): 495 of 495 lowered programs compile from the MIR and match (494 before).
- **The interpreter sweep** (`tests/mir.rs`): all 508 programs now lower. 465 run and match, 7 are too long to interpret (this program is one) and 36 need the system.
- **`ref_cycles` at `-O2`:**

  | build | time | peak memory | size |
  |---|---|---|---|
  | default | 0.04 s | 8.9 MB | 254 KB |
  | MIR | 0.05 s | 11.3 MB | 246 KB |

  The MIR's build gets each box's contents with `ref_get`, which marks arrays inside as shared. Codegen's reads them in place, and the parts' forms are built in Lugha. A borrowed read is left for the measuring work that comes next.
- **The only failure** was the test of a build stopped by a gap (`tests/mir_build.rs`). It and `tests/emit_mir.rs`'s twin used this very gap.

## CONTEXT
- **Read first:**
  - `src/codegen/refs.rs` `show_box` and `src/codegen/from_mir/debug.rs` `boxed`: the runtime's `lugha_rt_show_enter`/`lugha_rt_show_leave` around a box's contents.
  - `runtime/text/print.c`: the stack, one per task.
  - `src/mir/lower_text.rs` (`own_debug`, `debug_item`, `reaches_own_debug`): the Lugha path for a debug form reaching a hand-written impl.
  - `src/mir/lower_methods.rs` `shape`: the refusal.
- **Changes:**
  - **Two runtime operations,** `Op::ShowEnter` (`(box)`, giving `bool`) and `Op::ShowLeave` (`()`). The interpreter keeps the stack per task, since a task can switch away partway. Compiled code calls the runtime's two functions.
  - **Lowering:** when a `Ref`'s contents reach a hand-written `impl Debug`, its debug form is written as these blocks:
    ```
    fresh = rt.show_enter(r)
    branch fresh -> show, cut
    show: c = ref_get r
          s = <c's form in Lugha>
          out = "Ref(" + s + ")"
          rt.show_leave()
    cut:  out = "Ref(…)"
    ```
    This form is used for `.debug()`, inside the prelude's derived blocks (an `Option<Ref<T>>` field, say), and for `debug(…)`.
  - **Dead code goes:** the checks for a `Console` struct (`lower_methods.rs`'s "the debug form of a `Console`", and `lower_calls.rs`'s `owner != CONSOLE`). Since `Console` became an interface value, they can't be reached.
- **Spec:** no language change. The spec gets a §11 row 392, a "Changes" line, and its `--via` row's milestones become 369–392.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none. No C, linking, lockdown or `unsafe`; the runtime functions are the ones codegen already calls.

## REQUIREMENTS

### Must Do
- With `--via=mir`, a `Ref` whose contents print through a hand-written `impl Debug` prints as in the default build, cycles cut at `Ref(…)`, in:
  - `.debug()`;
  - string interpolation of `.debug()`;
  - the parts of derived forms;
  - `debug(…)`.
- Each task has its own stack in both builds: the compiled one (the runtime's) and the interpreter.

### Must NOT Do
- No change to codegen, the checker, the runtime, the prelude or the default build.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Two runtime operations,** mirroring the runtime's two functions, rather than a new rvalue or statement. Operations already end a block, where the interpreter can switch tasks, and both builds already dispatch them.
  2. **The contents are read with `ref_get`,** as `r.get()` is, rather than with a new borrowed read. The output is the same. The cost is above, and it belongs with the measuring work that comes next.
  3. **Like codegen,** the box isn't popped if its contents' form panics. Codegen does the same, and a panic ends the task.
  4. **The gap tests:** with this PRP, no suite program, and no program I tried, reaches a MIR gap. The two end-to-end tests that a gap stops the build (exit 2, nothing built, the place named) can't use a real program any more. The driver's mapping from a gap to the error moves into a small function (`mir_gap`), unit-tested with a made-up gap. The `unsupported(…)` paths stay, as the place a new language feature lands until the MIR covers it.
  5. **The refusal in `shape`** stays as a guard. Its unit tests (`lower.rs`, `methods_tests.rs`) become tests that such a program runs.
- **File sizes:**
  - `src/mir/lower_text.rs`: 222 lines, about 290 after;
  - `interp_tasks.rs`: 468, about 486 after;
  - `codegen/from_mir/system.rs`: about 70 after.

  Each stays under 500.

## TESTS
- [ ] MIR tests (interpreter):
  - a cycle through a struct with a hand-written `Debug` prints `Ref(N { …, me: Some(Ref(…)) })`;
  - `Ref.new(P { … }).debug()`;
  - `debug(Ref.new(P { … }))`;
  - two tasks printing their own cycles side by side give the same lengths as printing alone.
- [ ] The printed MIR: `rt.show_enter`, the `Ref(…)` branch and `rt.show_leave`.
- [ ] `codegen/from_mir` unit test: the IR calls `lugha_rt_show_enter` and `lugha_rt_show_leave` around the Lugha call.
- [ ] `tests/mir_build.rs`: the cycle program at `-O0` and `-O2` matches the default build, with nothing left live.
- [ ] The driver: a made-up gap gives `unsupported in MIR: …` at its place and exit 2, and nothing is built. This replaces the two end-to-end gap tests.

## ACCEPTANCE
- [ ] Both sweeps pass:
  - every lowered program compiles from the MIR and matches;
  - all 508 programs lower.
- [ ] These pass:
  - `cargo test --lib codegen:: mir:: driver::`;
  - `--test mir_build --test mir --test mir_build_c --test mir_build_system --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Records updated:
  - the spec's §11 row 392, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- Measuring the MIR's builds against codegen's: speed, size, peak memory and retains, program by program. That includes the borrowed `Ref` read above and calling the real console directly.
