## FEATURE: Header folders per target: `LUGHA_INCLUDE_<TARGET>` names folders searched for the headers of `[link] c` files built for that target, the twin of `LUGHA_LIBS_<TARGET>`; a milestone of v18 (307)

**Status:** approved by the user (2026-12-02). Asked for by the user (2026-12-02), for Rapidkoi on Android: `lugha-sqlite`'s C shim includes `<sqlite3.h>`, which Android's NDK doesn't have, so nothing importing it builds for Android (E0330, "'sqlite3.h' file not found"). Rapidkoi's DECISION-115.

## OBJECTIVE
A package's C files find headers built for the target the program is built for, named by a variable as its libraries are:

```sh
export LUGHA_LIBS_ARMV7_LINUX_ANDROIDEABI=$HOME/sqlite-android/armeabi-v7a/lib
export LUGHA_INCLUDE_ARMV7_LINUX_ANDROIDEABI=$HOME/sqlite-android/armeabi-v7a/include
lughac build --target armv7-linux-androideabi --shared --jni app.Core src/lib.la
```

Today the second line has no effect and the build fails at `#include <sqlite3.h>` in the dependency's C file: the manifest's `[link] include` can't help, since where a library built for another platform lives is this machine's business, not the package's (milestone 302's reasoning for `LUGHA_LIBS_<TARGET>`).

## CONTEXT
- **Read first:** the spec's section 9, step 6 (Link) and `[link]` (section 8), milestone 302; `src/link/target_libs.rs` (the variable, its folders, E0340, the missing-library hint), `src/driver/linking.rs` (where the plan gets the target's library folders), `src/link/inputs.rs` (`Plan`, `CFile` and its flags: a package's `include` folders as `-I`), `src/link/c_files.rs` and `src/link/errors.rs` (a C file that doesn't compile: E0330 and its help).
- **Checked 2026-12-02:** an `armv7-linux-androideabi` build of a package importing `lugha-sqlite` fails at `c/shim.c:7:10: fatal error: 'sqlite3.h' file not found` (E0330); `LUGHA_LIBS_<TARGET>` is searched only for libraries (`-L`).
- **Changes:** `src/link/target_libs.rs` generalised to the target's folders of either kind (libraries `-L`, headers `-I`), `src/driver/linking.rs`, `src/link/inputs.rs` (the C files' flags), `src/link/errors.rs` (the hint), a new error page `docs/errors/E0341.md`, the spec (section 9's Link, the flags table's `--target` text, §11's E0341, the change list and milestone 307), CHANGELOG, the skill's C page. Tests in `tests/` (below).
- **Decisions:** milestone 302's are followed: a variable, not a manifest key; absolute folders separated by `:`; each checked before the build. No open decision applies.

## REQUIREMENTS

### Must Do
- **The variable.** `LUGHA_INCLUDE_<TARGET>` (the triple in capitals, `-` written `_`) names folders separated by `:`, each searched (`-I`) for the headers of every `[link] c` file compiled for that target, after that file's package's own `include` folders and before its `pkg-config` flags. Unset or empty adds nothing. It applies to any target, the machine's own included, as `LUGHA_LIBS_<TARGET>` does.
- **Checked first.** An empty part, a relative path or a path that isn't a folder is E0341 ("`LUGHA_INCLUDE_…` doesn't name folders of headers for …"), at the first `c` line of the manifests, before anything compiles; with no `c` line the variable isn't read.
- **The hint.** A C file that fails to compile for a foreign target because a header wasn't found (clang's and gcc's "file not found" / "No such file or directory" for an `#include`) gets E0330's help ending "a header built for <target> goes in a folder `LUGHA_INCLUDE_<TARGET>` names", as E0331's does for a library.
- **The runtime and the JNI glue are compiled as now:** the folders are for the packages' C files only.

### Must NOT Do
- **A manifest key** for per-target headers, or reading `CPATH`/`C_INCLUDE_PATH` for it.
- **Changing `LUGHA_LIBS_<TARGET>`** or `LUGHA_OPENSSL_<TARGET>`'s meaning.
- **Searching the folders for the runtime's own headers**, or adding them to WebAssembly's checks beyond what `[link] c` already allows there.

## DESIGN
- **One module for both kinds.** `target_libs.rs` becomes the target's folders of a `Kind` (`Libs`, `Include`): the variable's name, its parsing and refusals are shared, so the two can't drift; E0340 stays the libraries' and E0341 is the headers'.
- **Order.** A package's own `include` folders come first, so a package vendoring a header keeps it; then the target's folders; then `pkg-config`'s flags, as now.
- **Why `-I` and not `-isystem`:** a package's own `include` folders are `-I` already; the same lookup keeps a header found the same way whichever list names its folder.

## TESTS
- [ ] Unit (`src/link/target_libs.rs` or its renamed module): the variable's name for each kind; unset or empty names none; folders split on `:` in order; an empty part, a relative path and a missing folder are refused (E0340 for libraries, E0341 for headers).
- [ ] Unit (`src/link/inputs.rs`): a C file's flags are its package's `include` folders, then the target's header folders, then `pkg-config`'s.
- [ ] `tests/target_includes.rs`: on this machine's target, a package whose C file includes a header found only through `LUGHA_INCLUDE_<TARGET>` builds and runs; without the variable it fails with E0330 (no hint: the target is native); a bad folder is E0341.
- [ ] `tests/android.rs`: an `armv7-linux-androideabi` and an `aarch64-linux-android` build of such a package succeed with the variable and fail without it, E0330's help naming the variable.

## ACCEPTANCE
- [ ] `cargo test` passes, with `cargo clippy` and `cargo fmt --check` clean, and CI green.
- [ ] Rapidkoi's bridge, importing `lugha-sqlite`, builds for both Android ABIs with SQLite built for them and both variables set.
- [ ] The spec, E0341's page, the skill, CHANGELOG and DECISIONS (if any decision is new) say what's built.
