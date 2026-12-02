## FEATURE: Exported functions take capabilities, which the runtime supplies when C calls them, as it does for `main`; a milestone of v18

**Status:** approved and built 2026-12-02 (milestone 300). Built as written, except the root `Scope`, which stays refused: it is `main`'s, and its tasks are waited for when `main` ends, which an export has no end for. Asked for by the user (2026-12-02), for Rapidkoi for Android: its core needs files, the network, the clock and randomness, and it runs as a library Kotlin calls.

## OBJECTIVE
An exported function names the capabilities it needs as parameters, as `main` does. C (and Kotlin) don't pass them: the runtime makes them when C calls in. C's signature lists only the other parameters.

```lugha
// notes.la, built with: lughac build --shared --jni com.example.Notes notes.la
extern fun save(fs: Fs, clock: Clock, folder: string, text: string): bool {
    match fs.dir(folder) {
        .Ok(d) => d.write_file("note.txt", "{clock.now_ms()} {text}").is_ok(),
        .Err(_) => false,
    }
}
```

```c
// notes.h
bool save(const char *folder, const char *text);
```

```kotlin
// com/example/Notes.kt
object Notes { @JvmStatic external fun save(folder: String, text: String): Boolean }
```

From Lugha, `save` is still called as any other function, with every argument. A plain `@test` can't take `Fs`, so a library keeps its exports thin: open the `Dir` there and hand it to functions tests can call with their own folder.

## CONTEXT
- **Read first:** the spec's section 8, "Exported functions" (milestone 284) and "Called from Kotlin or Java" (milestone 286); section 6's capabilities for `main` (milestone 180); `src/check/exports.rs` (E0485), `src/check/entry.rs` (`ENTRY_CAPABILITIES`, `maker`, the stand-ins tests get), `src/check/hostless.rs` (E0515), `src/codegen/exports.rs` (the C entry and its thunk), `src/codegen/lower.rs` (`entry_arguments`), the C header and JNI writers, `runtime/tasks/exports.c`.
- **Changes:** `check/exports.rs` (a capability parameter is accepted), `codegen/exports.rs` (the thunk makes it), the header and JNI writers (they leave it out), `check/hostless.rs` (refused for WebAssembly), `docs/errors/E0485.md`, the spec (section 8, §11, "Changes since v16"), the CHANGELOG, `skill/`.
- **Decisions:** DECISION-230 (PRP-303) left capabilities for exports to "a later PRP, with grants in `lugha.toml`" (`[library] allow`). This PRP proposes no manifest grant: see decision 2 below, for the user's review. No open decision applies.

🔒 **Security-sensitive:** this gives authority to code a host calls. The runtime still does nothing process-wide inside a host (no lockdown, no signal handlers): what's granted is checked by the language, not the kernel. This needs your review before any code.

## REQUIREMENTS

### Must Do
- **A capability parameter is accepted** on an exported function: `Console`, `Fs`, `Clock`, `Env`, `Proc`, `Entropy`, `Net` and `Scope`, the ones `main` may take (`ENTRY_CAPABILITIES`), each at most once, anywhere in the parameter list.
- **The runtime supplies them:** when C calls, the thunk makes each with the prelude function `main` uses (`$fs()`, `$clock()`, …), fresh for each call, then calls the Lugha function with them and C's arguments in their places.
- **C's side leaves them out:** the C header's prototype, the JNI glue and the Kotlin or Java method have only the parameters C passes, in their written order.
- **Lugha callers pass them:** calling the export from Lugha (another function, a test) is an ordinary call with every parameter. So a test gives it stand-ins.
- **What stays refused (E0485):** `string[]` (there are no command-line arguments in a host), `Dir` (`main` can't take one either; open it from `Fs`), and every type that isn't a capability or crosses from C. The capability help in E0485 goes; its page explains what may be taken.
- **A capability twice** (`fs: Fs, other: Fs`) is the error `main` gets for the same thing.
- **WebAssembly** (`--target wasm32-unknown-unknown`): a capability parameter is E0515, as the module has no host to give one.
- **Docs:** section 8 says exports may take capabilities and that a library's authority is granted by the host loading it and calling in; E0485's page; §11 row; CHANGELOG; the skill's page on exports.

### Must NOT Do
- **Lockdown or anything process-wide in a host.** The host's process isn't the library's to limit (PRP-303 decision 7 stands).
- **A manifest grant** (`[library] allow`): see decision 2.
- **Narrower capabilities from the host** (one folder, one host name): the host can't pass a Lugha `Dir`, and building one from C is its own design. Fs is all or nothing, as for `main`.
- **Test stand-ins for exports.** `lughac test` runs `@test` functions, which pass what they want.
- **Arrays or bytes across** (a separate gap).

## DESIGN
- **Checker:** `exports.rs`'s parameter check accepts a capability `maker(key, Entry::Main)` knows, except `Dir` and `string[]`; duplicates reuse `entry_params`' rule and error. The export's C parameter list (for the header, JNI and codegen) is its parameters minus capabilities, computed once and kept beside the export.
- **Codegen:** the thunk builds the capability values with the same calls `entry_arguments` makes (factored so both use one function), placing C's converted arguments around them in declaration order.
- **No new error code.** E0485 keeps its meaning (what C can't pass); E0515 already means "needs a host".
- **Decisions made in discovery (mine, for review):**
  1. **The signature is the grant.** Each capability is its own parameter, as `main`'s are: no context type bundling them, and a function that names none gets none, as today.
  2. **No manifest grant**, departing from DECISION-230's sketch. A program's `main` is granted by its signature alone; a library's export should be the same. A grant in `lugha.toml` would say again what the signature says, and the `ffi` grant exists for a different reason (a dependency can't give itself C).
  3. **Fresh capabilities per call:** they hold nothing (`$Fs {}`), so making them costs nothing, and no state lives between calls that the program didn't keep itself.
  4. **`Proc` is allowed,** as for `main`: inside an Android app, starting a program is the host's sandbox to allow or refuse.
  5. **`Console`** writes to the host's stdout and stderr, as the host set them (on Android, nowhere visible).

## TESTS
- [ ] `src/check/exports.rs`: an export taking `Fs` and `Clock` checks; one taking `Dir`, `string[]` or `Fs` twice is refused with its code; E0485's capability help is gone.
- [ ] `src/check/hostless.rs`: a WebAssembly export taking `Clock` is E0515.
- [ ] `tests/exports.rs`: a library whose export takes `Fs` and a path writes a file C's program names, and the header lists only the path; one taking `Clock` and `Entropy` returns values C prints; a capability between two C parameters keeps their order.
- [ ] `tests/jni.rs`: the Kotlin method leaves capabilities out, and a Kotlin call into an export taking `Fs` writes a file.
- [ ] An `@test(integration)` calling the export from Lugha with the real `Fs`; a plain `@test` calling one taking `Clock` and `Entropy` with its stand-ins.

## ACCEPTANCE
- [ ] The objective's library builds, its header and Kotlin object match, and a C program and a Kotlin program calling `save` write the file.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec, CHANGELOG, `docs/errors/E0485.md` and the skill updated.
