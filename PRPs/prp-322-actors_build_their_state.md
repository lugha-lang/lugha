## FEATURE: Actors build their own state: `s.spawn(Running.start(bytes))` runs `start` in the actor's task, so an actor can own what isn't sendable; a milestone of v18 (306)

**Status:** approved by the user (2026-12-02). Asked for by the user (2026-12-02), for Rapidkoi on Android: a running app (a wasmtime store, whose handles keep a `Ref`) must be owned by one actor, which Kotlin reaches through a held handle and a scope C opened (milestone 305).

## OBJECTIVE
An actor owns state that never leaves its task, so its fields may hold what can't cross:

```lugha
struct Store { closed: Ref<bool> }       // not sendable: a `Ref`

actor Running {
    store: Store,
    taps: i64,
    // Runs inside the actor: only `name` crosses.
    fun start(name: string): Self = Self { store: Store { closed: Ref.new(false) }, taps: 0 };
    fun tap(mut self): i64 { self.taps += 1; self.taps }
}

fun main(console: Console, root: Scope) {
    let app = root.spawn(Running.start("counter"));
    app.tap();
    console.println("{app.tap()}");
    app.stop();
}
```
```output
2
```

Today this is E0475 (`actor Running can't hold or exchange a Store`): `Running.start(…)` runs in the spawning task and its result crosses to the actor, so every field must be sendable. A task with a channel does the same by hand (Rapidkoi's fallback): its own loop, its own message enum, its own replies.

## CONTEXT
- **Read first:** the spec's section 4, actors ("Sharing nothing", "Generic actors"), section 6 (scopes and actors, milestone 201), the sendable rule (milestone 197). `src/check/actors.rs` (`shares_nothing`, the fields' E0475), `src/check/tasks.rs` (`spawned_actor`), `src/check/sendable.rs`, `src/codegen/actors.rs` (`spawn_actor`), `src/codegen/tasks.rs` (`spawn`, a call's arguments evaluated first and captured), `runtime/channels/actors.c` (`lugha_rt_actor_new`, `lugha_rt_actor_run`).
- **Changes:** the actor checks (fields checked where the state crosses, not at the declaration), spawn's codegen and the actor's start in the runtime, E0475's page, the spec (section 4's actors, section 6, §11, the change list), CHANGELOG, the skill's actors page. No new files beyond tests.
- **Decisions:** ACT-01 to ACT-04 and the sendable rule (milestone 197) are followed: everything that crosses between tasks is still sendable; only the state, which no longer crosses, is freed from it. The user chose (2026-12-02) that a constructor always runs inside, with no new syntax. No open decision applies.

## REQUIREMENTS

### Must Do
- **A call starts inside.** In `s.spawn(Running.start(a, b))`, as for a task, the arguments (and a receiver, if any) are evaluated by the spawning task and cross to the actor's (so they must be sendable, E0475 as for a spawned call); the call itself runs in the actor's task before its first message. The spawner gets the handle at once and doesn't wait for the call. Messages sent meanwhile queue, and run after it.
- **A literal crosses.** `s.spawn(Counter { count: 0 })` builds the state in the spawning task, as today, so the state's type must be sendable there: E0475 at the literal, its help naming the fix (build it in an associated function, `s.spawn(Counter.new(…))`).
- **Fields may hold anything** an ordinary struct may: a `Ref`, a closure, an interface value. The declaration no longer checks them.
- **Unchanged:** a message's parameters and a method's result must be sendable (E0475); a generic actor's type parameters are still bounded `Sendable` (E0475); the state still exists only inside the actor and in `spawn` (E0439).
- **A panic in the call** fails the actor's scope as the actor's panic does (`Failure.task` the actor's type); callers waiting on, or later calling, the actor panic in the caller as for a stopped actor (ACT-04).
- **Cancelled before it starts:** if the scope is cancelled before or during the call, the actor ends as a cancelled task does (its `defer`s run) and its callers learn it as for a stopped actor.
- **The state stays in its task:** the actor lets go of its state on its own task when it ends (as today), never on another's, so a `Ref` in it is only ever touched by that task.

### Must NOT Do
- No new syntax or reserved method name: the user chose that a constructor always runs inside.
- No constructor returning `Result<Self, E>` (an `Err` failing the scope): not needed yet; a library checks its input before it spawns. A later PRP can add it.
- No change to generic actors' `Sendable` bounds, though a type parameter used only in fields could drop it: a separate question, not needed here.
- No change to tasks, channels or `Held<T>`'s rule (`T: Sendable`): an actor's handle is sendable already, so `Held<Running>` works.

## DESIGN
**Decided while writing (for review):**
- **What counts as "a call":** the spawn operand being a call (`Running.start(…)`, `m.Running.start(…)`), the same shape `s.spawn(…)` already requires for a task; the actor's state is the call's result. Anything else (a literal) builds in the spawner. The parser already wraps the operand in a closure, as for a task, so the arguments are evaluated first and captured exactly as a spawned call's are.
- **The runtime:** `lugha_rt_actor_new` takes a NULL state for a call, and `lugha_rt_actor_build` the call's closure; the actor's task runs a generated entry, `lugha_actor_<state>.$start(actor)` (in a new `src/codegen/actor_start.rs`, since `actors.rs` is at its limit), which runs the call on the captured arguments, stores the state in the actor (under its lock), and then runs `lugha_rt_actor_run`. A literal's spawn is unchanged. The handle's visit already allows a NULL state.
- **Where the old error moves:** E0475's "actor `X` can't hold or exchange a `T`" stays for messages, results and type parameters; for a field the error now comes at a literal spawn: "`Counter { … }` is built here and crosses to the actor: `T` isn't sendable", help "build it inside the actor with an associated function, `s.spawn(Counter.new(…))`".
- **Marking shared (milestone 208):** values the state receives from messages are marked shared as today; what the constructor builds is the actor task's own and isn't marked, as a task's locals aren't. Checked under `LUGHA_RC_CHECK=1`.
- **Breaking, slightly:** an existing `s.spawn(Counter.new(10))` now runs `new` in the actor: a panic there fails the scope instead of panicking the spawner, and the spawner no longer waits for it. Recorded in the change list as breaking.

**Diagnostics:** none new. E0475's message and help for a literal spawn change; its page gains the case.

**Security:** none: no external input, no `unsafe`, no dependency. The soundness argument (a `Ref` never reaches a second task) rests on: the state built and dropped on one task; messages and results sendable; the state's literal or calls refused outside the actor (E0439). Tests cover each.

## TESTS
- [x] Check (`src/check/sendable.rs`, beside the sendable rule: `actors.rs` is at its limit): a `Ref` field with a constructor spawn type-checks; the same with a literal spawn is E0475 at the literal, with the help; a message parameter or result holding a `Ref` is still E0475; a constructor argument holding a `Ref` is E0475; a generic actor's unbounded type parameter is still E0475.
- [x] Programs (`tests/programs/concurrency/actors/`): the objective's program; a constructor that counts in a `Ref` across messages; messages sent before the constructor ends run after it, in order; a panic in the constructor fails the scope and a waiting caller panics; a scope cancelled while the constructor waits (on a channel) ends the actor, its `defer` runs; an existing literal spawn unchanged.
- [x] Leaks (`tests/leaks.rs` covers the folder): the state with a `Ref` freed when the actor stops, `0 live` under `LUGHA_RC_POISON=1 LUGHA_RC_REPORT=1`; and `LUGHA_RC_CHECK=1` finds no object reaching a second task.
- [x] C scopes (`tests/c_scopes.rs`): an export starting an actor with a `Ref` in its state in a scope C opened, called across exports through a `Held` handle, stopped by close.

## ACCEPTANCE
- [ ] The objective's program prints `2`.
- [ ] Rapidkoi's bridge can own a running app in an actor across Kotlin's calls (checked in Rapidkoi afterwards, not here).
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean
- [ ] Every `pub` item documented; spec, CHANGELOG, the skill and CLAUDE.md updated where they change
