## FEATURE: The experimental MIR lowers actors: spawning one (a state, or `Counter.new(…)` built in its task), messages (calls and casts), `stop`, `is`, its mailbox, and its scope stopping or cancelling it.

This becomes milestone 359.

## OBJECTIVE
Actors were the MIR's biggest gap: 31 program cases stopped at "an actor". An actor is a task that takes messages one at a time, which the interpreter's scheduler can run itself, with each message's body run as an ordinary method on the state.

This program shows the whole of it:

```lugha
actor Counter mailbox 2 {
    count: i64,
    fun new(start: i64): Self = Self { count: start };
    fun add(mut self, n: i64) { self.count += n; }
    fun get(self): i64 = self.count;
}

actor Fragile {
    n: i64,
    fun poke(mut self): i64 {
        self.n += 1;
        if self.n > 1 {
            panic("poked twice");
        }
        self.n
    }
}

fun main(console: Console) {
    let r = scope s {
        let c = s.spawn(Counter.new(10));
        let d = c;
        for i in 0..5 {
            c.add(i);
        }
        console.println("{c.get()} {c.is(d)} {c.debug()}");
        c.stop();
        c.get()
    };
    console.println(r.is_err());
    let r = scope s {
        let f = s.spawn(Fragile { n: 0 });
        console.println(f.poke());
        f.poke()
    };
    match r {
        .Err(f) => console.println("{f.task} failed"),
        .Ok(n) => console.println(n),
    }
    let r = scope s {
        let c = s.spawn(Counter { count: 1 });
        c.add(2);
        c.get()
    };
    console.println(r.debug());
}
```

Compiled, on one worker, and interpreted, it prints this and exits with 0:

```
20 true <actor Counter>
true
1
Fragile failed
Ok(3)
```

## CONTEXT
- **Spec §6, Actors:**
  - The state is a struct, and the methods are its methods.
  - `s.spawn(Counter { … })` hands the state over. `s.spawn(Counter.new(…))` runs the call in the actor's task first.
  - A method with a result is a call that waits for it; one without is a cast, queued while the caller goes on.
  - `stop()` is a message after what is queued, and `is` compares handles.
  - A handle prints as `<actor Counter>`.
  - The mailbox holds 1,024 messages or `mailbox n`; a full one makes the sender wait, and `stop` is queued past the limit.
  - The scope stops its actors once its body and other tasks are done, and cancels them with them.
  - An actor's panic fails its scope as a task's does, with `Failure.task` the actor's name.
  - However an actor ends, a call to it panics in the caller: ``actor `Counter` has stopped at file:line:col`` or `… panicked at …`.
- **The runtime:** `runtime/channels/actors.c` (the loop, posting, `check_alive`, `scope_stop_actors`).
- **Codegen:** `codegen/actors.rs`.

## REQUIREMENTS
1. **Methods:** an actor's methods lower as its state's methods. The `impl` blocks marked `actor` are no longer skipped.
2. **Spawning:**
   - `s.spawn(Counter { … })` lowers to `rt.actor_spawn<Counter>(s, state)`.
   - `s.spawn(Counter.new(x))` lowers to `rt.actor_spawn<Counter build>(s, closure)`: the closure of the call, its arguments evaluated here, as a task's are.
   - The result is a handle, `Ty::Actor`: counted, and printed by its name.
3. **Messages:**
   - `h.m(args)` lowers to `rt.message<Counter.m>(h, args…)`, or `rt.message<Counter.m cast>` for a method without a result.
   - `h.stop()` lowers to `rt.actor_stop(h)`.
   - `h.is(o)` lowers to `same`.
   - `h.debug()` stays the debug form.
4. **The interpreter runs an actor as a task with no frames between messages:**
   - It runs the build closure first, if any.
   - Then it takes one message at a time, pushing a frame of its body with the state (moved in for `mut self`, written back as the frame returns or unwinds) and the arguments.
   - It answers the caller, or lets go of a cast's result.
   - It waits for mail when idle, and ends on `stop`.
5. **Ending:**
   - However an actor ends, its state is let go of.
   - The message it was handling and every queued one let go of their arguments.
   - Their waiting callers panic.
   - Senders waiting for room look again, and panic.
   - A cancelled idle actor ends at once.
6. **Scopes:**
   - A scope's actors are counted.
   - Once only actors still run while the body waits at its end, or while `main` waits for the root scope, each gets a `stop` after its mail.
7. **Out of scope:**
   - Actors as interface values (`impl I for Users`): a message through a table. This is three cases.
   - Rings.

## DESIGN
- **Types and ops:**
  - `Ty::Actor(String)`, counted, printed by name.
  - The ops `ActorSpawn { name, mailbox, build }`, `Message { body, waits, mutates, at }` and `ActorStop { at }`.
- **New `lower_actors.rs`:**
  - `spawn_actor`;
  - `mailbox`, read from the actor's declaration;
  - `actor_method`.
- **`lower_tasks.rs`:** `spawned_closure` is split out of `spawn`, so actors share it.
- **New `interp_actors.rs`:**
  - `Actor` (state, mail, capacity, queued, room, idle wait, the message handled, status, stopping);
  - `actor_op`, `actor_spawn`, `post`, `stop_actors`, `actor_resume`, `actor_next`, `actor_returned`, `actor_unwound` and `actor_ended`.
- **Hooks:**
  - `switch` runs an actor with no frames through `actor_resume`.
  - `Return` with no frame left goes to `actor_returned`.
  - `leave` calls `actor_unwound`.
  - `task_done` calls `actor_ended`.
  - Scopes count actors and stop them.
- **The heap:** `Contents::Actor(task)`.

My calls, for review:
- **An actor's task gets its own internal `Task` handle,** which nobody joins, so `task_done` stays one path for tasks and actors.
- **The panic location of a call to an ended actor** is the call's place, lowered into the op, as codegen passes `file, line, col`.
- **`tests/mir.rs` interprets each case by its path relative to the repository,** as the compiled programs are run, so a panic's place printed by the program matches.
- **A struct holding an actor handle holds counts.** The counting pass missed `Type::Actor`, which leaked a state built with a handle in it.

## TESTS
- **Unit** (`actors_tests.rs`):
  - the OBJECTIVE program, compared with compiled output;
  - a handle held by another actor, let go of with its state;
  - an idle actor cancelled with its failing scope;
  - printer pins for `rt.actor_spawn<A build>`, `rt.message<A.bump cast>`, `rt.actor_stop` and `fun A.bump(mut _1: A)`.
- **The sweep:** every case that lowers matches. The count goes up from 388.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **`h.debug()` on a handle** first went to the message path; it is the debug form.
- **`count.rs`:** `Type::Actor` holds counts. A struct holding a handle wasn't released, and leaked (`calling_actors.la`).
- **`tests/mir.rs`:** it interprets each case by its path relative to the repository, as the compiled runner runs it. Panic places printed by programs (`fails_scope.la`, `supervisor.la`) differed only by their path.
- **Results:** 416 of 507 cases lower, up from 388, and all 416 match. Actors no longer appear among the gaps. 163 MIR unit tests pass.
