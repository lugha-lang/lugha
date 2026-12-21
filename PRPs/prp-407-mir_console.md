## FEATURE: `Console` as an interface value in `--via=mir` builds: calls go through its table, so a program's own `Console` (a fake, or `console.stdout_only()`) works.

This becomes milestone 391.

## OBJECTIVE
The MIR treats every `Console` as the real one. `console.println(x)` prints directly, whatever the value is, so a program handing a function its own `Console` stops:

```lugha
struct Recorder { lines: Lines }
impl Console for Recorder { fun println(self, x: Display) { self.lines.add(x.show()); } … }

fun greet(console: Console, name: string) { console.println("hello, {name}"); }

fun main(console: Console, root: Scope) {
    greet(Recorder { lines: root.spawn(Lines { all: [] }) }, "fake");
}
```

```
$ lughac run --via=mir fake.la
error: unsupported in MIR: a program's own `Console`
```

After this PRP it runs as in the default build, which calls every `Console` method through the value's table.

**Measured before writing,** with a temporary patch (reverted):
- **The two programs** (`capabilities/console_fs/fake` and `capabilities/narrowing/narrowing`) build from the MIR and match their `.stdout` and `.exit`.
- **The compiled sweep** (`tests/mir_build.rs`): 494 of 494 lowered programs compile from the MIR and match. The narrowing case sets environment variables, which the sweep skips; it matches when run by hand.
- **The interpreter sweep** (`tests/mir.rs`): 465 programs lower and run, all matching, up from 464.
  - The retains it counts went from 314,033 to 315,553 (+0.5%): each printed value is boxed as a `Display`.
- **Speed and size,** with a program printing 2,000,000 numbers at `-O2`:

  | build | time | size |
  |---|---|---|
  | default | 0.25 s | 223 KB |
  | MIR before | 0.13 s | 213 KB |
  | MIR after | 0.24 s | 224 KB |

  The MIR's build was faster than the default one only because it printed without going through the table. After this PRP the two builds do the same work.
- **Tests:** 29 of 551 unit tests fail with the patch. Almost all of them print a body's MIR or count its retains, and a `println` there is now a call through a table.

## CONTEXT
- **Read first:**
  - `src/prelude/capabilities.la` (`Console`), `capabilities_real.la` (`$Console`, whose methods call the intrinsics `print`, `println`, `read_line`, `read_stdin_bytes` and `flush`), `narrow.la` (`OneStream`).
  - `src/mir/lower_types.rs`: `Console` and `$Console` are `Ty::Console`.
  - `src/mir/lower_expr.rs` (`print`) and `src/mir/lower_builtins.rs` (`console_call`): the direct paths.
  - `src/mir/system.rs`, `real_capabilities`: how `main`'s other capabilities get their table and their maker.
  - `src/codegen/from_mir/mod.rs`, `c_main`: hands `main` a zero pair for a `Console`.
- **Changes:**
  - **`Console` is a `Ty::Interface`,** and `$Console` an ordinary struct. `Ty::Console` and the interpreter's `Value::Console` go.
  - **Calls go through the value's table,** as every interface value's do. The direct `print` and `console_call` paths go.
  - **The prelude's intrinsics are lowered:**
    - `print(s)` and `println(s)` become the `Print` call on stdout, as `eprint`/`eprintln` already do on stderr;
    - `read_stdin_bytes()` becomes `Op::ReadBytes`;
    - `flush()` gives `()`, as `Console.flush` did.
  - **`main`'s `Console`** gets its table and maker as its other capabilities do:
    - compiled code calls `$console()`;
    - the interpreter boxes a `$Console` with that table, kept with the run's globals so it is let go of at the end.
  - **Counting:** a `Console` is counted like any interface value.
- **Spec:** no language change. The spec gets a §11 row 391, a "Changes" line, and its `--via` row's milestones become 369–391, with "a program's own `Console`".
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none. Lockdown and the capabilities `main` is given are unchanged; no C, linking or `unsafe`.

## REQUIREMENTS

### Must Do
- With `--via=mir`, a `Console` that isn't the real one runs as in the default build:
  - a program's own type implementing `Console`;
  - `console.stdout_only()` and `stderr_only()`;
  - one passed to functions, tasks and actors.
- The real console prints, reads lines and bytes, and flushes as now.
- The interpreter runs these programs too, with the same output.

### Must NOT Do
- No change to codegen, the checker, the runtime, the prelude or the default build.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Every `Console` call goes through the table, the real console's too,** as the default build does. This gives up the MIR's head start on printing (0.13 s against 0.24 s above). Keeping it would need a check of the table at every call (a direct path when it is the real one). That is an optimisation for both builds, which belongs with measuring the MIR against codegen, the next step after these gaps.
  2. **`Ty::Console` goes rather than staying beside the interface.** Two types for one interface would need every place that handles interface values to handle both.
  3. **The interpreter makes `main`'s console itself,** boxing `$Console {}` with its table, rather than running the prelude's `$console()`. The interpreter already makes `main`'s other arguments; `$console()` makes the same value.
  4. **The 29 unit tests change their expectations** to the forms the table gives, not their programs. `a_programs_own_console_is_unsupported` becomes a test that one runs.
- **File sizes:**
  - `src/mir/lower_expr.rs` shrinks by about 50 lines (`print` and its helper go);
  - `lower_builtins.rs` by about 15;
  - `interp_input.rs` grows by about 10.

  Each stays under 500.

## TESTS
- [ ] MIR tests, run in the interpreter and compared with the default build's output:
  - a program's own `Console`, passed to a function, printing and reading;
  - `console.stdout_only()` and `stderr_only()`;
  - the real console's `print`, `println`, `read_line`, `read_bytes` and `flush`, as now.
- [ ] The MIR's printed form of `console.println(x)`: a `Display` box and `call dyn _1.println(_)`.
- [ ] `codegen/from_mir` unit test: `main` gets its `Console` from `$console()`, and `println` calls through the table.
- [ ] `tests/mir_build.rs`: a program's own `Console` and `stdout_only()`, built at `-O0` and `-O2`, matching the default build, with nothing left live.
- [ ] The 29 unit tests that print MIR or count retains, updated to the new forms.

## ACCEPTANCE
- [ ] Both sweeps pass:
  - every lowered program compiles from the MIR and matches;
  - every program the interpreter runs matches.
- [ ] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir --test mir_build_c --test mir_build_system --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Records updated:
  - the spec's §11 row 391, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- A hand-written `impl Debug` inside a `Ref` (1 program).
- Then measuring the MIR's builds against codegen's: speed, size and retains. That includes calling the real console directly when a `Console` value holds it, in both builds.
