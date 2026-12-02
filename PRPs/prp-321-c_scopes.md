## FEATURE: Scopes C opens and closes: C (or Kotlin) opens a scope, passes it to exported functions, which start tasks and actors in it that outlive the call, and closes it when done; a milestone of v18 (305)

**Status:** approved by the user (2026-12-02). Asked for by the user (2026-12-02), for Rapidkoi on Android: a running app must live from one tap to the next, owned by one task, while Kotlin holds only a way to reach it.

## OBJECTIVE
A library starts work that outlives the call that started it, inside a scope its host owns:

```lugha
enum Ask { Add(i64), Total(Sender<i64>) }

// Runs in C's scope until it's closed. `total` lives only here.
fun tally(asks: Receiver<Ask>) {
    let mut total = 0;
    for ask of asks {
        match ask {
            .Add(n) => { total += n; },
            .Total(reply) => reply.send(total),
        }
    }
}

extern fun tally_open(s: Scope): Held<Sender<Ask>> {
    let (tx, rx) = Chan<Ask>.new(0);
    s.spawn(tally(rx));
    Held.new(tx)
}

extern fun tally_add(t: Held<Sender<Ask>>, n: i64) { t.value().send(Ask.Add(n)); }

extern fun tally_total(t: Held<Sender<Ask>>): i64 {
    let (tx, rx) = Chan<i64>.new(0);
    t.value().send(Ask.Total(tx));
    rx.recv().expect("the tally answers while its scope is open")
}
```

```c
LughaScope s = lugha_scope_open();
LughaHeld t = tally_open(s);           // the task outlives this call
tally_add(t, 5);                       // from any thread
tally_add(t, 3);
printf("%lld\n", tally_total(t));      // 8
lugha_held_release(t);
char *why = lugha_scope_close(s);      // ends the task; NULL: nothing failed
free(why);
```

```kotlin
val s = Tally.openScope()              // a Long
val t = Tally.tallyOpen(s)
Tally.tallyAdd(t, 5)
Tally.closeScope(s)                    // null, or why a task failed
```

Today a task an export starts ends with the export's own scope, before the call returns: an export runs as a task with no scope that outlives it, and the root `Scope` is refused (E0485). So nothing a library starts can keep running between C's calls, and state that isn't sendable (a wasmtime store) can't be kept at all: `Held<T>` needs `T: Sendable`.

## CONTEXT
- **Read first:** the spec's section 8, "Exported functions" (milestones 284, 286, 300, 303); section 6, scopes (milestones 195, 198, 199, 201) and actors; section 9's `--shared`. `runtime/tasks/scopes.c` (a scope's record, failing, cancelling, waiting), `scope_policy.c` (the root scope, policies), `exports.c` (`lugha_rt_export_run`, the library's start), `held.c` (the handle table this follows), `callbacks.c` (`callbacks_stop`); `src/check/exports.rs` (E0485), `src/check/hostless.rs` (E0515), `src/codegen/exports.rs`, `src/driver/c_header.rs`, `src/driver/jni.rs`, `src/driver/jni_glue.rs`.
- **Creates:** `runtime/tasks/c_scopes.c` (open, close, the table of open scopes), `tests/c_scopes.rs`, cases in `tests/jni/`.
- **Changes:** the export checks (a `Scope` parameter is C's), the export codegen (takes the handle, finds the scope), the header and JNI writers (`lugha_scope_open`, `lugha_scope_close`, `openScope`, `closeScope`), the spec (sections 6, 8, 9, §11, the change list), E0485's and E0487's pages, CHANGELOG, the skill's C-interop page.
- **Decisions:** SCO-01 to SCO-09 (`docs/decisions/v18-ledger.md`) are followed: the scope reaches Lugha code only as an argument (SCO-02); its first failure cancels its other tasks (SCO-05). Decision 236 (capabilities for exports) stands: a `Scope` isn't a capability the runtime makes, but a value C passes. No open decision applies.

## REQUIREMENTS

### Must Do
**Opening**
- Every shared library exports `LughaScope lugha_scope_open(void);`, `typedef uint64_t LughaScope;` in the header. It starts the runtime if it isn't up (as an export's first call does) and gives a new, empty scope's handle, never 0. Any thread may open one; there is no limit on how many are open.

**Passing it**
- An exported function may take `Scope` parameters, any number, anywhere among its parameters. C passes each as a `LughaScope`; Kotlin and Java as a `Long`/`long`. In the body it is an ordinary scope handle: `s.spawn(work(x))` starts a task, `s.spawn(Counter { … })` an actor, both running until the scope is closed or they end. SCO-02 is unchanged: the body can't store, return, send or capture it beyond the call.
- A handle that isn't an open scope's (closed, made up, 0) panics in the call, `panic: this scope was closed, or isn't one`, before the body runs, as a held value's does.
- From Lugha (the program calling its own export) the parameter is passed as any `Scope` argument is.

**Its tasks**
- They run as a scope's tasks do (section 6): on the workers, cancelled at their next pause point, their `defer`s run.
- Its policy is all-or-nothing: the first failure (a task's panic or `Err`, an actor's panic) is kept and cancels every other task of the scope. The scope stays open, failed, until C closes it; a task started in it afterwards is cancelled at once.
- No body: nothing else is cancelled by a failure, and nothing in the scope waits for its tasks until C closes it.

**Closing**
- `char *lugha_scope_close(LughaScope s);` cancels every task of the scope still running (as leaving a scope early does, `.Parent`) and stops its actors, then waits for all of them, with C's thread blocked as in an export call. It answers `NULL` when nothing failed, else the first failure as a `malloc`ed text C frees, `task \`name\` panicked: message` or `task \`name\` failed: error`, as an `independent` scope prints it. The handle is then dead.
- Closing a handle that isn't an open scope's panics, `panic: this scope was closed, or isn't one`, as an export call's panic does: from C the process ends with exit 101; Kotlin and Java get `Panic`. Closing a scope from one of its own tasks (C, called by such a task, calling `lugha_scope_close` in place) panics, `panic: a scope can't be closed from one of its own tasks`, since it would wait for itself.
- Kotlin and Java: `openScope(): Long` and `closeScope(scope: Long): String?`. An export whose method would be named either is E0487.
- Values the scope's tasks hold are let go of as they end; the scope's record once it closes.

**Elsewhere**
- A WebAssembly module's export taking a `Scope` stays E0515 (it has no tasks); the module exports neither function.
- E0485's help for a `Scope` changes: it no longer says the root `Scope` is refused, since a `Scope` parameter is now C's to pass.

### Must NOT Do
- No scope the runtime makes on its own for a library (one living as long as the library): the runtime can't know when its work is done, and nothing would hear its failures. C, which knows both, owns it.
- No `independent` scopes, deadlines or `limit n` from C: the first user needs none; a later PRP can add `lugha_scope_open_with(…)`.
- No way for C to ask whether a scope has failed before closing it: the library's own exports can say so (a closed channel, an answer), as the example's does.
- No change to actors' sendable rule: an actor that builds its own state, so that it can own what isn't sendable, is the next PRP, separately.
- No change to `main`'s root scope or to a program's exit.

## DESIGN
**Decided in discovery (for review):**
- **Close cancels rather than waits.** A task a library leaves running usually waits for more work (a channel, as above), so waiting for it would hang until C released every sender, and C can't tell which values hold one. This is what leaving a scope early does, and Kotlin's `CoroutineScope.cancel()`. A library wanting a clean finish has an export for it, called before close.
- **Failures are reported at close,** as a scope's value is at its end; text, since C has no `Failure` type, in the form `independent` already prints.
- **The handle is a word in a table, as a held value's,** generation-checked, so C passing a stale or made-up number panics rather than reading freed memory. A separate table from held values', so neither kind can be passed for the other.
- **A scope with no owner fiber.** The runtime's scope record already allows a failure to cancel no owner (`cancel_fiber` ignores `NULL`); closing runs as a task, as an export call does, which becomes the owner for the wait. The record is allocated by the system allocator, not a frame, and freed after close.
- **The C type is `LughaScope`.** The runtime's own record keeps its name: the header and the runtime's sources never meet, so no rename is needed.

**Diagnostics:** none new. E0485 (its help and page), E0487 (the two method names) and E0515 (unchanged rule, the page names `Scope` parameters) change.

**Security:** C passes a number, checked against the table before use; nothing else from C is trusted. No `unsafe` in Rust beyond the existing glue's; no new dependency.

## TESTS
- [ ] `tests/c_scopes.rs` (a C program loading a library, as `tests/held.rs` does): the tally above, its total 8 from two threads; close answers `NULL` and ends the task (its `defer` runs, seen through a file or a counter C reads); a task that panics: close answers its message; an `Err`: close answers it; a failure cancels the scope's other tasks; a task started after a failure never runs its body; an actor started through an export lives across calls and is stopped by close; a closed handle passed to an export panics with the message; a made-up handle panics; closing twice ends the process with 101; two scopes open at once fail and close independently.
- [ ] `tests/jni/`: `openScope`, an export taking the scope as `Long`, `closeScope` answering `null` and a failure's text; E0487 for an export named `open_scope`.
- [ ] `tests/exports.rs`: the exported symbols now include `lugha_scope_open` and `lugha_scope_close`; the header declares them and `LughaScope`.
- [ ] Check tests: a `Scope` parameter type-checks; storing or returning it is still E0472; E0515 for a WebAssembly export taking one.
- [ ] 32-bit ARM (the handle is a 64-bit word there too): no armhf sysroot here, so checked on Rapidkoi's 32-bit phone through its PRP-082 instead of `tests/arm32.rs`.

## ACCEPTANCE
- [ ] The tally runs from C and from Kotlin as the objective shows.
- [ ] Rapidkoi's bridge can keep a running app in a task across Kotlin's calls (checked in Rapidkoi afterwards, not here).
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean
- [ ] Every `pub` item documented; spec, CHANGELOG, the skill and CLAUDE.md updated where they change
