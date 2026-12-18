## FEATURE: `--via=mir` compiles scopes and tasks: `scope s { … }` and its settings, spawning, `join`, `cancel`, `name`, `sleep`, `yield_now`, `remaining`, preemption points, and a scope catching its body's panic.

This becomes milestone 377.

## OBJECTIVE
`--via=mir` builds 338 suite programs. The commonest gap left is "a value of type scope" (82 programs). Most of those also use channels (53) or actors (25), which stay for later slices. Scopes and tasks alone unlock about 30 programs, so about 368 in all.

```lugha
import std.task;

fun work(n: i64): i64 {
    task.sleep(n);
    n * 2
}

fun main(console: Console) {
    let r = scope s {
        let a = s.spawn(work(5));
        let b = s.spawn(work(1));
        a.join().unwrap_or(0) + b.join().unwrap_or(0)
    };
    console.println(r.debug());
    let failed: Result<i64, Failure> = scope s {
        let t = s.spawn(fun(): i64 { panic("boom") }());
        t.join().unwrap_or(-1)
    };
    console.println(failed.is_err());
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir scope.la
Ok(12)
true
rc: … 0 live
```

**Measured before writing:** with scopes, tasks, `Tick`, `Catch` and these operations taken off the gap list, 30 more programs have no gap left. Shields would add 4 more, and an `independent(f)` handler none on its own; both stay for a later slice. Behind them are channels (53), actors (25), the system's calls (`$os`, 8), `Weak` (5), stdin (6) and resources (7).

## CONTEXT
- **Read first:**
  - `src/mir/ops.rs`: `ScopeEnter`, `ScopeEnd`, `ScopeLeave`, `ScopeExit`, `Spawn`, `Join`, `Cancel`, `Name`, `Sleep`, `Yield`, `Remaining`;
  - `src/mir/mod.rs`: `Terminator::Tick` and `Catch`;
  - `src/mir/lower_tasks.rs`: how a scope and a spawn are lowered: a scope is entered, its body's cleanup chain ends in `catch`, then `scope_end` and `scope_exit`;
  - the interpreter's `interp_scopes.rs`, `interp_spawn.rs` and `interp_tasks.rs`;
  - codegen's equivalents, which this reuses:
    - `task_scopes.rs` (the record in the frame, `lugha_rt_scope_enter`, `_end`, `_leave`, `_caught`, `_exit`);
    - `scope_failures.rs` (`scope_settings`, `scope_failure`);
    - `tasks.rs` (`start_task`, `task_entry`, `preempt_point`);
    - `task_handles.rs` (`join` and its `Result<T, Stopped>`);
  - the runtime's `runtime/tasks/scopes.c`. `lugha_rt_scope_end` only waits, so calling it after `lugha_rt_scope_caught` (which waits too) is harmless, and a panic unwinds with `_Unwind_ForcedUnwind`, so cleanup pads are enough to stop it.
- **Changes:**
  - `src/codegen/from_mir/`: a new `tasks.rs` (the operations and `Catch`), `gaps.rs`, `types.rs` (`Ty::Scope`, `Ty::Task`), `body.rs` (`Tick`, the `Runtime` callee), `unwind.rs` (a `Catch` ending a cleanup chain), `mod.rs` (`main`'s root scope);
  - codegen's `join`, `scope_settings` and the end of `scope_expr` split into halves taking values, as PRP-389 split the number methods.
- **Spec:** no language change. The spec gets a §11 row 377, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Types:**
  - `Ty::Scope` is the prelude's `Scope<E>` handle, a struct holding the scope's record pointer, as codegen's.
  - `Ty::Task(T)` is codegen's task pointer, counted as codegen counts it.
  - `main` taking a `Scope` gets the root scope (`lugha_rt_scope_root`), as codegen's `$root_scope` gives it.
- **Entering and leaving a scope:**
  - `ScopeEnter` makes the 26-word record in the function's entry block and calls `lugha_rt_scope_enter` with the scope's name, policy, `limit`, and `within` or `until` deadline, as `scope_settings` passes them.
  - `ScopeEnd` is `lugha_rt_scope_end`; `ScopeLeave` is `lugha_rt_scope_leave`.
  - `ScopeExit` is `lugha_rt_scope_exit`, and its status gives `Ok(value)` or `Err(failure)` through codegen's `scope_failure`. After a catch there's no value, so it gives the failure.
- **Catching:** `Catch { scope }`, which ends a cleanup chain, calls `lugha_rt_scope_caught` on the scope's record and goes on to its next block instead of resuming. The chain's releases run first, as the MIR orders them.
- **Tasks:**
  - `Spawn { name, fails, error }` calls codegen's `start_task` with the MIR's closure pair, so the task entry, result size, marking and naming are codegen's own. The scope's error type is the task's `Err` type when it `fails`, converted through the named table when `error` gives one.
  - `Join` gives codegen's `Result<T, Stopped>`. `Cancel`, `Name`, `Sleep`, `Yield` and `Remaining` call the runtime as codegen's do.
- **Preemption:** `Tick` is codegen's `preempt_point`, the countdown only in a program that spawns. A cancelled task's unwind starts in `lugha_rt_task_preempt`, which the block's pad covers like any call.
- **Gaps stay gaps:**
  - shields (`ShieldEnter` and kin);
  - an `independent(f)` handler;
  - channels, `select`, actors, `$os` calls, stdin, `Weak` and resources;
  - `pinned`, which the MIR drops today, as its interpreter has one thread. A `pinned` scope stays a gap until the MIR carries it, so a program is never compiled without it.
- **The sweep** builds, runs and compares as now, with its counting and copy checks, at `LUGHA_WORKERS=1`.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, or anything a program prints. A split codegen helper keeps its IR byte for byte, which codegen's unit tests show.
- No change to the MIR, except listing `pinned` on `ScopeEnter` (judgement call 3). A difference between the two builds is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code, no new runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Reuse codegen's task machinery whole.** `start_task` takes a closure pair and the result type, and the MIR's `Spawn` gives exactly a closure pair, so the task entry, failure reporting and catching stay codegen's. A MIR task entry of its own would be a second copy of the most delicate code in the compiler.
  2. **A `Catch` is not a landing pad of its own.** Panics unwind with a forced unwind, so the MIR path's existing cleanup pads already reach every cleanup block. A `Catch` at the end of a chain calls `lugha_rt_scope_caught` and branches, which is codegen's scope pad in the MIR's order (releases, then the catch).
  3. **`pinned` stays a gap.** The MIR's lowering drops it (`("pinned", None) => {}`). This PRP adds a `pinned: bool` to `ScopeEnter`, which the interpreter ignores, and leaves it a gap here, so no program builds without its pinning. It's needed by no measured program on its own.
  4. **Shields and handlers in the next slice:** 4 programs, and their pads end differently (`ShieldCaught` gives back the unwind it held).
  5. **New code in its own file** (`from_mir/tasks.rs`). `body.rs` (462 lines) only dispatches the `Runtime` callee to it.
- **Security:** none. No `unsafe`, no dependency, no new input. The runtime's scopes and tasks run as they do now.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a scope's record is an entry-block slot passed to `lugha_rt_scope_enter`;
  - `spawn` calls `lugha_rt_task_spawn_in` with a `lugha_task_` entry;
  - `join` calls `lugha_rt_task_join_status`;
  - a body's panic reaches `lugha_rt_scope_caught` and doesn't resume;
  - `Tick` counts down in a program that spawns;
  - shields and a `pinned` scope are still gaps.
- [x] Integration tests (`tests/mir_build_counted.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 0, `0 live`;
  - a task cancelled by its scope's `limit` or by a sibling's failure: the default build's stdout, exit code and `0 live`.
- [x] Codegen's own unit tests for the split helpers pass unchanged; `--lib mir::` passes with `pinned` listed.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 368 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_counted --test mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 377, "Changes" line and `--via` row; CHANGELOG; TODO (scopes off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 368 programs build, as estimated, all matching at `-O0` and `-O2`. They allocate 5,435,898 objects against codegen's 5,443,952, and copy 385 shared arrays against codegen's 415.
- **Two more small MIR changes, both needed to reuse codegen's task entry:**
  - `Spawn` records `typed`: whether its scope is `scope<E>`, whose failure holds the task's error as it is. The MIR's scope handle carries no `E`, and codegen's entry needs it as the task starts. The interpreter ignores it.
  - Codegen's task entry reports an independent scope's failures through the prelude's `$report_failure`. A program that spawns now lists that body, `from_mir` puts it in codegen's function table under the same key, and a trapping stub stands in for `$keep_c_failure`, which only scopes C opens reach. To lower `$report_failure`'s body, the MIR now lowers the free `eprint(text)` and `eprintln(text)` too.
- **`pinned`** is printed on `rt.scope_enter` (`rt.scope_enter<s limit within pinned>`), and a MIR printer test pins it.
- **A scope's wait has no source place:** `lugha_rt_scope_end` is given the program's first place, as every MIR operation's panic is, so a deadlock report names `1:1` there.
- **Codegen's splits:** `join` takes the joined type and a source offset; the end of `scope_expr` is `scope_ended`. Codegen's IR for a scope program is byte-for-byte the same before and after.

## NEXT, NOT IN THIS PRP
1. Channels and `select` (53 programs), then shields and handlers, then actors (25).
2. The system's calls (`$os`), stdin, `Weak` and resources.
3. Handing a temporary iterator over instead of copying its box (both builds).
4. Extern C.
5. Panic places for the MIR's operations; then measure against codegen.
