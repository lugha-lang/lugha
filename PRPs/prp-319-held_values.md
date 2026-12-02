## FEATURE: Lugha values C holds between calls: an exported function gives C a `Held<T>`, a handle to a Lugha value kept alive until C releases it, and takes it back in later calls; a milestone of v18 (303)

**Status:** approved 2026-12-02. Asked for by the user (2026-12-02), for Rapidkoi on Android: a running app must stay alive from one tap to the next.

## OBJECTIVE
A library keeps a Lugha value alive between C's (or Kotlin's) calls:

```lugha
struct Tally { name: string, start: i64 }

extern fun open(name: string, start: i64): Held<Tally> = Held.new(Tally { name: name, start: start });

extern fun describe(t: Held<Tally>, more: i64): string {
    let tally = t.value();
    "{tally.name}: {tally.start + more}"
}
```

```kotlin
val t = Tally.open("taps", 40)     // a Long
Tally.describe(t, 2)              // "taps: 42"
Tally.releaseHeld(t)              // the value is freed; using t again panics
```

C sees `LughaHeld open(const char *name, int64_t start);` and `void lugha_held_release(LughaHeld held);`, with `typedef uint64_t LughaHeld;`. Today an export keeps nothing: only C's own pointers cross as handles, constants are immutable, and every task the body starts ends with its scope, so a running WebAssembly guest (a struct of wasmtime handles) can't outlive the call that made it.

## CONTEXT
- **Read first:** the spec's section 8, "Exported functions" (milestones 284, 286, 300) and handles (`extern type`, `pinned`, milestone 214); sendable values (milestone 197) and shared marking (milestone 208), sections 4 and 7; `src/codegen/exports.rs`, `runtime/tasks/exports.c` (`lugha_rt_export_run`, `library_start`), `runtime/tasks/callbacks.c` (`lugha_rt_cb_pin`/`lugha_rt_cb_release`: the closest analogue, a value pinned for C and released by it once), `runtime/memory/rc.c` (`lugha_rt_rc_mark`, retain, release); `src/driver/c_header.rs`, `src/driver/jni.rs`, `src/driver/jni_glue.rs`; `src/check/exports.rs` (E0485), `src/check/hostless.rs` (E0515).
- **Creates:** `runtime/tasks/held.c` (the table), `src/check/held.rs`, `src/codegen/held.rs`, `src/prelude` additions for `Held<T>`, `tests/held.rs`, cases in `tests/jni/`.
- **Changes:** the export checks (a `Held<T>` crosses), the header and JNI writers (the release function), the spec (sections 4, 8, 9's `--shared`, §11, the change list), E0485's page, CHANGELOG, the skill's C-interop page.
- **Decisions:** decision 236 (capabilities for exports) and the `data`/`release` pin (the original callbacks decision) are followed. Rapidkoi's DECISION-112 asks for this. No open decision applies.

## REQUIREMENTS

### Must Do
**The type**
- `Held<T>` is a prelude type: a handle to a value of type `T` that C holds. `Held.new(v)` makes one, `h.value()` reads the value. `T` must be sendable (milestone 197): it may be read from any thread C calls in on; otherwise E0451, the existing bound error, at the type (built: a new E0518 said nothing E0451 doesn't).
- It is an ordinary value in Lugha (passed, stored, sent to tasks: it is sendable), and the one way a Lugha value crosses an export: as an exported function's parameter or result, and `Option<Held<T>>` (`None` is `NULL`, `0` in Kotlin).

**Keeping and releasing**
- `Held.new(v)` marks `v` shared (as a value sent to a task is) and puts it in the runtime's table of held values; the handle names its slot and a generation. The value lives until C releases the handle, even with no Lugha code holding it.
- Every shared library exports `void lugha_held_release(LughaHeld held)`, in the header; Kotlin and Java get `releaseHeld(held: Long)` on the generated class. Releasing drops the table's hold; a Lugha value still holding the handle sees it released.
- `h.value()`, a `Held<T>` parameter, and releasing check the slot and generation: a handle already released, never made, or of another type panics, `panic: this held value was released, or isn't one`, never reading freed memory. A `Held<T>` parameter whose handle was made as a `Held<U>` panics the same way (the table records the type).
- `Held<T>` in a WebAssembly module's export is E0515: such a module has no host to release it.

**Threads**
- C may call in from several threads at once, each call a task: the table is behind its own lock, and the value, being shared, is read safely from any of them. What a held value's own C handles allow across threads (a wasmtime store) is that library's business, as for any handle sent to a task today.

### Must NOT Do
- **Actors that outlive their call** (an export starting one in the library's root scope): a held value is plain sendable data; an actor in one still stops with the scope that started it. A later PRP if a host needs one.
- **Changing a held value in place**: `h.value()` is a shared copy; a value that changes between calls is held as a new `Held` (or keeps its changing part in C, as wasmtime does). No `Ref` in one (not sendable).
- **Releasing from Lugha** (`h.release()`): C made the hold by taking the handle, so C releases it; two owners would mean double releases.
- **A finalizer or garbage collection** of handles C forgets: a forgotten handle is a leak, as an unreleased `data` callback is.
- **Raw pointers to Lugha memory**: the handle is a slot number with a generation, not the value's address, so a wrong number from C can't read or free memory.

## DESIGN
- **Representation:** a `Held<T>` is a 64-bit word, `generation << 32 | slot + 1` (0 stays `NULL`/`None`). C sees `LughaHeld`, a `uint64_t` (not a pointer: on 32-bit targets a pointer couldn't carry the generation), Kotlin and Java a `Long`. In Lugha it is a plain `i64`-sized value, so it needs no counting of its own.
- **The table** (`runtime/tasks/held.c`): slots of `{ value pointer, type id, generation }`, a free list, grown by doubling, behind a lock, allocated with the system allocator (it outlives any worker's arena). `lugha_rt_held_new(value, type) -> u64` marks and retains the value; `lugha_rt_held_get(h, type) -> value` checks and returns it retained; `lugha_held_release(h)` checks, bumps the generation, frees the slot and releases the value. The type id is the value type's `lugha_type_<T>` identity, as interface tables use.
- **Checker:** `Held` is a prelude generic with `new` and `value`; `src/check/held.rs` types `Held.new`/`value()` (`T: Sendable` is the struct's bound, E0451) and lets `Held<T>`/`Option<Held<T>>` cross in `check/exports.rs`; `hostless.rs` refuses it for wasm32 (E0515).
- **Codegen:** `Held.new`, `.value` and the export conversions call the runtime; the header writes `typedef uint64_t LughaHeld;`, the JNI writer emits `releaseHeld` and its glue (calling `lugha_held_release`).
- **Diagnostics:** no new code: E0451 refuses a `Held` of what isn't sendable. E0485's and E0515's pages gain `Held<T>`.
- **Security:** a handle from C is untrusted: it is checked against the table before any use, so a stale, forged or mistyped number is a panic, never a read of freed memory. No new dependency.
- **Decisions made in discovery (mine, for review):**
  1. **A wrapper type, `Held<T>`, not any Lugha type crossing as itself:** the signature says C owns a release; no implicit conversion (section 4) is needed.
  2. **A table with generations, not the value's address:** JNI's `Long` is just a number; checking it is cheap, and a mistake panics instead of corrupting memory.
  3. **Sendable values only, read-only:** Lugha's existing rule for values more than one task sees; no new concurrency rules.
  4. **One release function per library** (`lugha_held_release`, `releaseHeld`), not one per type: the table knows the type.
  5. **Release only from C.**

## TESTS
- [ ] `src/check/held.rs`: `Held<Tally>` in an export's parameter and result, `Option<Held<Tally>>`, stored in a struct; `Held<Ref<i64>>` is E0451; an export of `Held<T>` for wasm32 is E0515.
- [ ] `tests/held.rs` (C host): open, read twice from two C threads at once, release; using a released handle panics (exit 101, the message); a handle made as `Held<A>` passed as `Held<B>` panics; `NULL` as `Option<Held<T>>` is `None`; 10 000 opens and releases leave the table's slots reused (no growth past the live count).
- [ ] `tests/jni/`: Kotlin opens, describes and releases a held value through the generated class, `releaseHeld` included.
- [ ] `tests/c_sized.rs`-style cross run: the C host on 32-bit ARM under qemu (handles are 64-bit words where pointers are 32).
- [ ] The header lists `LughaHeld` and `lugha_held_release`.

## ACCEPTANCE
- [ ] Rapidkoi's bridge can open a guest, return `Held<App>`, and run `handle`/`view` on it in later calls (checked from Rapidkoi, after release).
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Spec (sections 4, 8, 9, §11, the change list), E0485 and E0515 pages, CHANGELOG, the skill updated.
