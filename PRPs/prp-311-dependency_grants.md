## FEATURE: A dependency's `allow` is ignored, not refused, so a library over a C package can be both tested and used (milestone 295)

**Status:** approved 2026-11-30 (with the security review); built. Asked for by Rapidkoi's port to v18.

## OBJECTIVE
A library that depends on a C package grants it in its own `lugha.toml`, so its own tests build:

```toml
# kivuli/lugha.toml
[packages]
gtk = { git = "https://github.com/kithinjibrian/lugha-gtk", version = "0.3.0", allow = ["ffi"] }
```

A program using that library builds too, and its own manifest alone decides who runs C:

```toml
# app/lugha.toml
[packages]
kivuli = { git = "https://github.com/kithinjibrian/kivuli", version = "0.69", allow = ["ffi"] }
```

Today the program's build stops at kivuli's line: `error[E0321]: bad lugha.toml line: only the program's lugha.toml grants permissions`. Without the line, kivuli's own tests stop with E0333. No manifest satisfies both, so no program can use kivuli 0.69.0 (found porting Rapidkoi to lughac 0.18.25). After this change, kivuli's line is ignored when kivuli is a dependency, and the program's grant covers `gtk`. A program that doesn't grant still gets E0333 at `gtk`'s first `extern`, exactly as today.

## CONTEXT
- Code: `src/modules/packages.rs` (the `granting` check, the only place E0321 is raised for `allow`); `src/modules/ffi.rs` (grants → coverage, unchanged); `tests/ffi_permission.rs` (`only_the_program_grants`).
- Spec: `Language v18 Specification.md` section 6, the manifest's `[packages]` line ("in the program's own manifest only (E0321 elsewhere)") and **The `ffi` permission**; the error table's E0321 row if it lists the case; §11 row 188.
- Decisions: PRP-220 (milestone 188) decided "only the root manifest grants; grants cover the dependency closure" and made a package's own `allow` E0321. This PRP keeps the first rule and replaces only the second: nothing PRP-220 decided about who is trusted changes.

## REQUIREMENTS

### Must Do
- In a manifest other than the program's own, `allow = ["ffi"]` is accepted and has no effect: it adds no grant, covers nothing, and is not written to the lock's `[ffi]` table.
- Any other `allow` value stays E0321 in every manifest (the key's syntax is checked the same everywhere).
- The program's own manifest grants exactly as today.
- Spec (section 6 lines above, §11 row 188 gains "(a dependency's `allow` is ignored, milestone 295)"), CHANGELOG (Changed), `docs/errors/E0321.md` if it shows the case.

### Must NOT Do
- No warning for an ignored grant: every program using a library tested this way would see one, on a line its author can't change.
- No change to coverage, E0333, the lock's `[ffi]` table, `lughac update`'s line, or when `[link]` input runs.

## DESIGN — for the security review
The trust decision is unchanged: only the program's manifest adds to `grants`, and E0333 still stops the build before any C is compiled or `pkg-config` runs. What changes is what happens to a line that already had no power: it was an error, it becomes nothing. The one thing lost is the hint E0321 gave a library author that their grant doesn't reach the program; the program's E0333 help (naming the entry to change) covers the person who can act on it.

### Decisions made in discovery (mine, for review)
1. **Silently ignored, no warning** (above).
2. **Only `"ffi"` is ignored;** an unknown permission is still E0321, so a typo in a library's manifest is caught when it is tested as the program.
3. **Milestone 295**: 294 is taken by PRP-310's draft (local callbacks).

## TESTS
- [x] `tests/ffi_permission.rs`: `only_the_program_grants` becomes `a_dependencys_grant_is_ignored`: sqlite's manifest grants zlib; a program granting sqlite builds and runs (the closure covers zlib).
- [x] Same file: a program that doesn't grant sqlite, whose sqlite grants zlib, is E0333 at sqlite (or zlib) with the help naming the program's `sqlite` entry; no E0321.
- [x] ~~The lock's `[ffi]` table~~: dropped. Path packages write no lock, and the table is built from the same `grants` list the E0333 test above shows a dependency's line never reaches.
- [x] Same file: `allow = ["net"]` in a dependency's manifest is still E0321.
- [x] ~~A unit test of `grants`~~: dropped for the same reason; the loader's list isn't reachable without loading packages, which the end-to-end tests do.

## ACCEPTANCE
- [x] A program depending by path on a copy of kivuli 0.69.0 (manifest unchanged) and granting `kivuli` passes `lughac check`.
- [x] `cargo test --lib` and `cargo test --test ffi_permission` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] Spec, CHANGELOG and `docs/errors/E0321.md` updated where they change.
