## FEATURE: `--via=mir` compiles shields, an `independent(f)` scope's handler, `pinned` scopes, and the debug form of tasks and channels.

This becomes milestone 381.

## OBJECTIVE
`--via=mir` builds 465 suite programs. Everything left but `Weak` (5 programs) is concurrency: shields (4), an `independent(f)` handler (1), and the debug form of a task or a channel (2). This slice compiles all of them, so `Weak` and extern C are all that's left.

```lugha
import std.task;

fun worker(console: Console) {
    defer {
        shield within 50 {
            task.sleep(10);
            console.println("cleaned up");
        }
    }
    task.sleep(10_000);
}

fun main(console: Console) {
    let (tx, rx) = Chan<string>.new(4);
    let r = scope s independent(fun(f: Failure) { tx.send("{f}"); }) {
        let w = s.spawn(worker(console));
        console.println(w.debug());
        console.println(rx.debug());
        task.sleep(5);
        w.cancel("stop");
        s.spawn(fail());
        1
    };
    tx.close();
    for line of rx {
        console.println(line);
    }
    console.println(r.debug());
}

fun fail(): Result<(), string> = Err("no");
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir objective.la
<task>
<chan>
cleaned up
task `fail` failed: no
Ok(1)
rc: … 0 live
```

(The printed lines are what the default build prints; the order of the failures' lines is the scheduler's, as in the default build.)

**Measured before writing:** with a temporary patch of this design, 470 of 477 programs build from the MIR, up from 465, and all match on stdout, exit code and counting. The 2 programs printing a task's debug form then stopped at a channel's, which the patch's last step covers, so about 472. The only stderr difference is `concurrency/deadlines/shield_panic.la`'s index panic, which reports `1:1` (judgement call 4).

## CONTEXT
- **Read first:**
  - `src/mir/lower_shields.rs` (a shield's block and its pad), `src/mir/ops.rs` (`ShieldEnter` … `ShieldEnd`), the interpreter's `interp_time.rs` (`shield_op`);
  - codegen's `shields.rs`, `task_scopes.rs` (`scope_cleanup`), `scope_failures.rs` (`scope_settings`), `spawned_callbacks.rs` (`scope_panic_handler`), `printing.rs` (debug forms of handles);
  - the runtime's `lugha_rt_shield_caught`, `_lost` and `_end` (`runtime/tasks/scope_time.c`), read only.
- **Changes:**
  - `src/codegen/from_mir/`: `tasks.rs` (the shield operations, the handler and `pinned` in `scope_enter`), `gaps.rs`, `debug.rs` (`<task>`, `<chan>`);
  - codegen's `POLICY_HANDLER` shared;
  - the MIR: a value shield's cut-off (judgement call 2);
  - `tests/mir_build.rs`'s list of cases whose stderr isn't compared (judgement call 4).
- **Spec:** no language change. The spec gets a §11 row 381, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none touched: no runtime change, no change to lockdown or to how programs start.

## REQUIREMENTS

### Must Do
- **Shields:** `shield within ms { … }`, in a task and in a `defer` while it unwinds, a panic inside one going on past it, a cut-off at the deadline, and a shield with a value. All go through codegen's runtime calls: `lugha_rt_shield_enter`, `_exit`, `_caught`, `_lost` and `_end`.
- **Handler:** `independent(f)` passes the handler's code and environment, and codegen's panic handler for callback tasks, as codegen's `scope_settings` does. Each failure reaches `f` through codegen's task entries, as now.
- **`pinned`:** the scope's flag is passed to `lugha_rt_scope_enter`.
- **Debug forms:** a task shows `<task>`, a channel end `<chan>`, as codegen's do.
- **The interpreter** runs shields as now, a value shield's cut-off ending the run with codegen's message.
- **The sweep** builds, runs and compares as now (stdout, exit code, counting, copies, the concurrency cases' stderr), at `LUGHA_WORKERS=1`.

### Must NOT Do
- No change to codegen's output, the default build, the runtime or anything a program prints.
- No change to the MIR beyond judgement call 2. A difference between the builds is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code, no new runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **A shield's pad is codegen's, unchanged in the MIR.** The MIR's pad asks `ShieldCaught` whether the code after the shield runs: only for a cut-off in the interpreter, which resumes any other unwind at once. The runtime instead holds every unwind at the shield's edge and gives an ordinary one back at `lugha_rt_shield_end`. So compiled code calls `lugha_rt_shield_caught` and always takes the "goes on" branch. The MIR's `ShieldEnd` call already unwinds to what lies outside the shield, so a panic carries on past it either way. Both builds then do the same thing, the default build included.
  2. **A value shield's cut-off becomes an operation.** Today the MIR's pad panics with "a shield with a value was cut off …" when it is cut off. Compiled code takes that branch for every unwind (call 1), so it needs codegen's check instead: a new `ShieldLost` operation, `lugha_rt_shield_lost` in compiled code, which ends the program only after a cut-off. It gives a stand-in value (zero, as codegen's phi gives) that is never used, so the result is assigned on every path. In the interpreter it ends the run with the runtime's message, which `shield_value_lost.la` prints.
  3. **The handler's environment needs no count of its own.** The MIR keeps the handler's closure in a local until the scope ends, as codegen keeps its temporary. The measured program frees everything under `LUGHA_RC_POISON`.
  4. **`shield_panic.la`'s stderr isn't compared yet.** Its index panic reports `1:1`, the same gap as the actor case the sweep already exempts: the MIR's own panics have no places yet (TODO). The list in `tests/mir_build.rs` is renamed from `NO_CALLER_PLACE` to `NO_PLACE`, holding both cases, with each case's reason, until that slice.
  5. **Debug forms of tasks and channels in this slice:** each is a constant string, and they unlock the last 2 programs outside `Weak`.
- **Found on the way, not fixed here:** in the default build, a panic in a shield's last expression skips the shield's own `defer`s and leaks (`let n = shield within 1_000 { …; defer …; xs[3] }`: 2 objects live, "shield: unwound" never printed); a panic in a statement inside the shield is fine. The MIR build runs the `defer` and frees all. It goes in BUGS.md, as a codegen bug for a fix of its own.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a shield calls `lugha_rt_shield_enter`, `_exit`, `_caught` and `_end`; a value shield calls `_lost`;
  - `independent(f)` passes the handler's code and environment and a panic handler; `pinned` passes 1;
  - a task's and a channel's debug forms are constants;
  - the old "not compiled yet" test is replaced; `Weak` is still a gap.
- [x] MIR tests: a value shield's pad calls `rt.shield_lost()`; the interpreter's cut-off of a value shield ends the run with the runtime's message.
- [x] Integration tests (`tests/mir_build_shields.rs`), each at `-O0` and `-O2` with the default build's stdout, exit code and `0 live`:
  - the OBJECTIVE's program;
  - a panic through a shield in a task, its `defer`s run;
  - a value shield cut off in a `defer` (exit 101, the runtime's message);
  - a `pinned` scope.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 472 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_shields --test mir_build_system --test mir_build_actors --test mir_build_channels --test mir_build_counted --test mir --test comments --test emit_mir` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the default build's IR is unchanged.
- [x] The spec's §11 row 381, "Changes" line and `--via` row; CHANGELOG; TODO (shields, handlers, `pinned` and debug forms off the list); BUGS.md (the value shield's `defer`); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 472 programs build (the estimate was about 472), all matching at `-O0` and `-O2`. They allocate 5,995,147 objects against codegen's 6,006,498, and copy 24,433 shared arrays against codegen's 24,465. Only `Weak` (5 programs) is left.
- **No `shield until`:** a shield takes only `within`; the line naming `until` was dropped.
- **The interpreter's cut-off of a value shield** is tested by `tests/mir.rs`'s sweep, which interprets `shield_value_lost.la` against its `.stdout` and `.exit`; `tests/mir.rs` is at its 500-line limit, so it gets no case of its own.
- **The codegen bug is narrower than first written:** only a panic in a shield's last expression skips its `defer`s; one in a statement runs them, and a scope's last expression is fine. Recorded in BUGS.md.
- **Docs fixed on the way:** `Op::ReadLine`'s comment still described the finished `Result<Option<string>, string>` from before the system's calls; it now gives the line's number and bytes.

## NEXT, NOT IN THIS PRP
- `Weak` (5 programs), the places of the MIR's own panics (then `NO_PLACE` goes), then extern C and `Held`.
