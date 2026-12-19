## FEATURE: `--via=mir` compiles the system's calls: the capabilities `main` takes (`Fs`, `Net`, `Clock`, `Env`, `Proc`, `Entropy`), the `$os` calls their methods and std make, resources (folders, sockets, hashers), and reading stdin.

This becomes milestone 380.

## OBJECTIVE
`--via=mir` builds 443 suite programs. The commonest gaps left are the system's calls and stdin (15 programs) and "a value of type resource", the folders, sockets and hashers those calls give (7 more). Behind them are `Weak` (5), shields (4) and a task's debug form (2).

```lugha
import std.random;

fun main(console: Console, clock: Clock, env: Env, proc: Proc, entropy: Entropy): i32 {
    let start = clock.monotonic_ms();
    console.println(clock.now_ms() > 0);
    console.println(env.get("HOME").is_some());
    match proc.run("echo", ["hi"]) {
        .Ok(out) => console.print(out.stdout),
        .Err(e) => console.eprintln(e),
    }
    console.println(entropy.bytes(16).len);
    let mut rng = random.from_entropy(entropy);
    console.println(rng.below(6) < 6);
    console.println(clock.monotonic_ms() >= start);
    0
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir objective.la
true
true
hi
16
true
true
rc: … 0 live
```

(`tests/programs/capabilities/clock_env_proc_entropy/objective.la`.)

**Measured before writing:** with `$os` calls, stdin's reads and resources taken off the gap list, 22 more of the programs the sweep runs have no gap left, so about 465. More programs use files and folders, but they need a scratch folder or environment variables, which the sweep doesn't give.

## CONTEXT
- **Read first:**
  - `src/mir/ops.rs`: `Os`, `ReadLine`, `ReadBytes`;
  - `src/mir/system.rs` (the real capabilities' tables), `lower_tasks.rs` (`$os` calls), `lower_builtins.rs` (`console_call`);
  - the interpreter's `interp_input.rs` (stdin);
  - the prelude's `capabilities_real.la` (`$Console.read_line`, `$fs()` and the other makers);
  - codegen's `os.rs`, `net.rs`, `io.rs` (`read_line`, `read_stdin_bytes`, `result`) and `lower.rs` (`entry_arguments`, `capability`), which this reuses.
- **Changes:**
  - `src/codegen/from_mir/`: a new `system.rs` (the `$os` calls, stdin's reads), `tasks.rs` (dispatch to it), `gaps.rs`, `types.rs` (`Ty::Resource`), `debug.rs` (a resource's debug form), `mod.rs` (`main`'s capabilities);
  - codegen's `os_call`, `net_call`, `read_line` and `result` split into halves taking values and the result's type;
  - the MIR: `main`'s capabilities and stdin (judgement calls 2 and 3).
- **Spec:** no language change. The spec gets a §11 row 380, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** the program's lockdown is unchanged: the MIR build's C `main` already locks the process down to the capabilities `main` takes, as codegen's does. No runtime change, nothing about how programs are started.

## REQUIREMENTS

### Must Do
- **Capabilities:** `main` taking `Fs`, `Net`, `Clock`, `Env`, `Proc` or `Entropy` gets the one the prelude's maker gives (`$prelude.$fs()` and kin), as codegen's start calls it. `Console` stays passed as nothing, as now.
- **`$os` calls:** each goes through codegen's own: the runtime function `lugha_rt_<op>`, its flag, its out-slots, and `Ok`/`Err` (or `Some`/`None`) built from them. Operands are borrowed, as codegen's are; the results are new.
- **Resources:** `Ty::Resource` is codegen's `$Resource` handle, a counted pointer whose release closes it, as codegen counts it. Its debug form is codegen's.
- **Stdin:** `console.read_line()` and `console.read_bytes()` give what the default build gives, a line not UTF-8 included (`line 2 is not valid UTF-8`).
- **Gaps stay gaps:** `$os.held_put` and `held_get` (values C holds), `Weak`, shields, `independent(f)` handlers, `pinned` scopes, a task's debug form, extern C.
- **The interpreter** still runs no system call, and prints and reads stdin as now.
- **The sweep** builds, runs and compares as now (stdout, exit code, counting, copies, the concurrency cases' stderr), at `LUGHA_WORKERS=1`, stdin given.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, lockdown, or anything a program prints. A split codegen helper keeps its IR byte for byte.
- No change to the MIR beyond judgement calls 2 and 3. A difference between the two builds is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code, no new runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Reuse codegen's `$os` calls whole.** Each runtime function writes its results through out-slots in codegen's element layout, so the slots and the `Result` built from them must be codegen's. The expression halves stay as they are.
  2. **`main`'s capabilities through the prelude's makers.** The MIR lists `$prelude.$fs` and kin among a program's bodies, instead of only their tables, so the C `main` built from the MIR calls them as codegen's calls them. Today it passes a zero for each, which would crash.
  3. **Stdin through the prelude's own `read_line`.** Today the MIR's `ReadLine` gives the finished `Result<Option<string>, string>`, so the interpreter does the UTF-8 check itself. Compiled code would need a second copy of that check and its message. Instead, `console.read_line()` calls the real console's body, `$Console.read_line`, lowered from the prelude, and `ReadLine` is the intrinsic it calls, giving `Result<Option<(i64, u8[])>, string>` (the line's number and its bytes), as codegen's does. The interpreter's `ReadLine` gives that too, and the prelude's `string_from_utf8` does the rest in both. `read_bytes` already gives what the intrinsic gives.
  4. **A resource's debug form in this slice:** three programs print one, and it's a constant string.
  5. **New code in its own file** (`from_mir/system.rs`).
- **Security:** see CONTEXT. No `unsafe`, no dependency, no new input path.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - `main` taking `Fs` calls `$prelude.$fs` and passes its value;
  - an `$os` call returning a `Result` calls its runtime function with out-slots and builds `Ok` or `Err`; one returning a plain value calls it directly;
  - `console.read_line()` calls `lugha_rt_read_line` inside the real console's body;
  - a resource is released through codegen's counting, and its debug form is a constant;
  - `$os.held_put` is still a gap.
- [x] MIR tests: `main`'s capabilities are listed with their makers; `console.read_line()` calls `$Console.read_line`; the interpreter reads lines (one not UTF-8 among them) and bytes as before.
- [x] Integration tests (`tests/mir_build_system.rs`), each at `-O0` and `-O2` with the default build's stdout, exit code and `0 live`:
  - the OBJECTIVE's program;
  - reading stdin line by line, a line not UTF-8, and bytes;
  - a file written, read and listed through `Fs` in a scratch folder, with `defer` closing a file.
- [x] Codegen's own unit tests for the split helpers pass unchanged.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 465 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_system --test mir_build_actors --test mir_build_channels --test mir_build_counted --test mir --test comments --test emit_mir` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 380, "Changes" line and `--via` row; CHANGELOG; TODO (the system's calls and stdin off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 465 programs build (the estimate was about 465), all matching at `-O0` and `-O2`. They allocate 5,994,895 objects against codegen's 6,006,066, and copy 24,431 shared arrays against codegen's 24,463. Left: `Weak` (5), shields (4), a task's debug form (2), an `independent(f)` handler (1).
- **`Held` is the MIR's own gap:** `$os.held_put` and `held_get` have no signature the MIR's `$os` calls know, so the MIR itself refuses a program using `Held` before the MIR build looks at it (exit 2, tested in `tests/mir_build_system.rs`); the build from the MIR needs no gap of its own for them.
- **The real console is the MIR's console:** the prelude's `$Console` lowers to the same type as `main`'s `Console`, so `console.read_line()` calls `$Console.read_line@Console` with the console it was given, which is passed as nothing, as before.
- **Codegen's split:** `os_values`, `net_values`, `read_line`, `read_stdin_bytes` and `result` take values and the result's type; `os_call` works out the arguments by the built-in's signature, then calls `os_values`. Codegen's IR is unchanged byte for byte for 647 of the 649 program cases emitted; the other two are `text/printing_anything/anything.la` and `more.la`, whose IR order already changes from run to run with one binary (TODO).

## NEXT, NOT IN THIS PRP
- Shields and handlers, `Weak`, a task's debug form, the places of the MIR's own panics, then extern C.
