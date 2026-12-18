## FEATURE: `--via=mir` compiles actors: `s.spawn(State { … })` and `s.spawn(State.new(…))`, messages that wait for a result and ones that don't, `stop`, `is`, a handle used as an interface value, and an actor's debug form.

This becomes milestone 379.

## OBJECTIVE
`--via=mir` builds 411 suite programs. The commonest gap left is "a value of type actor" (32 programs). Behind it are the system's calls and stdin (15), `Weak` (5), resources (7) and shields (4).

```lugha
actor Tally {
    seen: string[],
    fun add(mut self, word: string) { self.seen.push(word); }
    fun count(self): i64 = self.seen.len;
    fun last(self): Option<string> = self.seen.last();
}

fun main(console: Console) {
    let r = scope s {
        let t = s.spawn(Tally { seen: [] });
        for w of ["a", "b", "c"] {
            t.add(w);
        }
        console.println(t.count());
        console.println(t.last().debug());
        console.println(t.debug());
        t.stop();
        t.count()
    };
    console.println(r.is_err());
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir actor.la
3
Some("c")
<actor Tally>
true
rc: … 0 live
```

**Measured before writing:** with actor handles and the three operations taken off the gap list, 31 more programs have no gap left. An actor's debug form adds 1 more, so about 443 in all.

## CONTEXT
- **Read first:**
  - `src/mir/ops.rs`: `ActorSpawn`, `Message`, `ActorStop`;
  - `src/mir/lower_actors.rs` (spawning, messages, `stop`, `is`) and `lower_interfaces.rs`, `lower_wrappers.rs`: for a handle used as an interface value, the MIR builds its own slot bodies, each sending a `Message`;
  - the interpreter's `interp_actors.rs`: operands are borrowed, and the runtime holds what it keeps (the state or the closure that builds it, each argument of a message);
  - codegen's `actors.rs` (`spawn_actor`, `send`, `handler`) and `actor_start.rs` (`state_block`, `actor_build`, `actor_start`), which this reuses.
- **Changes:**
  - `src/codegen/from_mir/`: a new `actors.rs` (the three operations), `tasks.rs` (dispatch to it), `gaps.rs`, `types.rs` (`Ty::Actor`), `debug.rs` (an actor's debug form);
  - codegen's `spawn_actor` split into a half taking values, and `send` and `handler` made reachable from `from_mir`;
  - the MIR: `Ty::Actor` names its state's type (judgement call 2).
- **Spec:** no language change. The spec gets a §11 row 379, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Types:** an actor's handle is codegen's `Type::Actor(key, args)`, a counted pointer, as codegen counts it.
- **Starting an actor:**
  - `ActorSpawn` with a state: the state goes into codegen's counted block (`state_block`), held first, as the operand is borrowed.
  - `ActorSpawn` with `build`: the MIR's closure, held first, goes to `actor_build`, and the actor's task runs codegen's `actor_start`.
  - Either way the actor's loop starts as a task of the scope through codegen's `start_task_held`, with its mailbox size, as `spawn_actor` does.
- **Messages:**
  - `Message` goes through codegen's `send`: each argument held and stored in a counted argument block, marked shared.
  - It waits for a result (`lugha_rt_actor_call`) when the MIR says it `waits`; else `lugha_rt_actor_cast`.
  - The handler that runs it on the actor's task is codegen's `handler` around the method's compiled MIR body. Its argument types come from the operands, and its result type from the destination.
- **`ActorStop`** calls `lugha_rt_actor_stop`. Places for it and for a message come from the runtime call's source offset, as for channels.
- **`is`** on handles is `Rvalue::Same`, a pointer comparison, as for channel ends.
- **An actor's debug form** is `<actor Name>`, as codegen prints it.
- **A handle used as an interface value** needs nothing of its own: the MIR's slot bodies send `Message`s.
- **Gaps stay gaps:** the system's calls, stdin, `Weak`, resources, shields, `independent(f)` handlers, `pinned` scopes, and a task's debug form.
- **The sweep** builds, runs and compares as now (stdout, exit code, counting, copies, and the concurrency cases' stderr), at `LUGHA_WORKERS=1`.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, or anything a program prints. A split codegen helper keeps its IR byte for byte.
- No change to the MIR beyond judgement call 2. A difference between the two builds is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code, no new runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Reuse codegen's actors whole.** The runtime's actor loop calls a handler with a state block, an argument block and a result slot, all in codegen's element layout. Reusing `send`, `handler` and the start keeps one copy of that ABI.
  2. **`Ty::Actor` names its state's type, not just its short name.** Today `Ty::Actor("Store")` is the same for `Store<i64>` and `Store<string>`, so compiled code couldn't tell their handles' types apart. It becomes the state's MIR struct name (`Store<i64>`), from which `from_mir` finds the struct and makes `Type::Actor(key, args)`. The interpreter's `<actor Store>` and the printer show the short name as now.
  3. **One handler per message body.** A message names the MIR body to run, so its handler is named after the handle's type and that body. It calls the body's compiled function as codegen's handler calls a method. A `mut self` body gets the state block's address, as a lent place.
  4. **An actor's scope failure is an `Error`, as a task's is in the MIR build.** I checked that a typed scope (`scope<E>`) still fails and reports a task's panic the same as the default build. The failure is built and read in one layout inside the task's own entry, and the scope's own failure is built by the scope.
  5. **An actor's debug form in this slice:** one program needs it, and it's a constant string.
  6. **New code in its own file** (`from_mir/actors.rs`).
- **Security:** none. No `unsafe`, no dependency, no new input. The runtime's actors run as they do now.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - a literal state goes to `lugha_rt_actor_new` in a counted block, and the loop starts as a task of the scope;
  - a built state goes to `lugha_rt_actor_build` and starts with `$start`;
  - a message with a result calls `lugha_rt_actor_call`, one without calls `lugha_rt_actor_cast`, each through a `lugha_actor_` handler that calls the body;
  - `stop` calls `lugha_rt_actor_stop` with its place;
  - two generic actors' instances get handlers of their own;
  - a task's debug form is still a gap.
- [x] MIR tests: `Ty::Actor` names the state's instance, and the interpreter still prints `<actor Name>`.
- [x] Integration tests (`tests/mir_build_actors.rs`), each at `-O0` and `-O2` with the default build's stdout, exit code and `0 live`:
  - the OBJECTIVE's program;
  - an actor built by a call that panics, failing its scope; a message to a stopped actor panicking where it was sent; a generic actor; an actor used through an interface.
- [x] Codegen's own unit tests for the split helpers pass unchanged.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 443 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_actors --test mir_build_channels --test mir_build_counted --test mir --test comments --test emit_mir` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 379, "Changes" line and `--via` row; CHANGELOG; TODO (actors off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 443 programs build (the estimate was about 443), all matching at `-O0` and `-O2`. They allocate 5,928,883 objects against codegen's 5,937,641, and copy 24,421 shared arrays against codegen's 24,452.
- **Mailbox sizes:** codegen reads an actor's mailbox size from a global its own declarations make, which a build from the MIR never runs, so every actor got the default 1024 (`concurrency/deadlock/mailbox.la`'s report differed). The MIR's `mailbox` is passed instead: `spawn_actor_with` takes the name and mailbox as values.
- **`$report_failure` for actors:** a program spawning only actors lacked the prelude's `$report_failure` (an internal error); the MIR now lists it for an actor's spawn as for a task's.
- **A leak found on the way, from the scopes slice:** a `()` function ending in a scope (`scope s { s.spawn(work()); }`) moved the scope's `Result` into its `()` result, so a failed task's message leaked. A `()` function's last value is now left in its own local, released as any. Tested in `tests/mir_build_counted.rs`.
- **One case's stderr isn't compared, with the user's okay:** `concurrency/actors/panic_reaches_caller.la`'s `unwrap` reports `1:1` from the MIR, which passes no caller's place to a `@caller_location` function. It is listed in `tests/mir_build.rs` (`NO_CALLER_PLACE`) until the MIR's own panics get places (TODO).
- **Codegen's split:** `spawn_actor_with` (in `actor_start.rs`, as `actors.rs` would pass 500 lines) takes the state as a value or a building closure; `send`, `handler` and `actor_name` are shared. Codegen's IR is unchanged byte for byte for all 33 actor programs.

## NEXT, NOT IN THIS PRP
- The system's calls and stdin (15 programs), then shields and handlers, `Weak`, resources, the places of the MIR's own panics, then extern C.
