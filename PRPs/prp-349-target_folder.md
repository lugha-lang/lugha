## FEATURE: a package builds into its own `target/` folder, debug and release apart, and `run` reuses a build when nothing changed; milestone 333

## OBJECTIVE

Today `lughac build admin` writes `./admin` beside the sources, and `lughac run` compiles from scratch into a temporary folder every time. After this, a package keeps what it builds in `target/`:

```
shop/
  lugha.toml                 [programs] server = "cmd/server.la", admin = "cmd/admin.la"
  cmd/server.la  cmd/admin.la  src/…
  target/
    debug/server             lughac build            (-O0, the default)
    debug/admin              lughac build admin
    release/server           lughac build -O2
    aarch64-unknown-linux-gnu/
      release/server         lughac build -O2 --target=aarch64-unknown-linux-gnu
```

```sh
$ lughac run              # compiles target/debug/server, then runs it
$ lughac run              # nothing changed: runs target/debug/server at once
$ lughac build
target/debug/server is up to date
$ lughac build -o server  # -o still wins
$ lughac run hello.la     # a lone file (no lugha.toml): as today
```

## CONTEXT

- Read first: `src/driver/pipeline.rs` (`run`, `TempDir`), `src/driver/build.rs` (output paths), `src/driver/linking.rs` (`default_output`, `shared_output`), `src/driver/programs.rs` (a name to a file), `src/driver/init.rs` (`gitignore`), `src/link/object_cache.rs` (`Fingerprints`, the compiler's version as a key), `src/driver/fmt.rs` (already skips `target/`); the spec's section 9 (the commands) and section 6, "Package layout"; `docs/research/mir.md` §6 (compile time).
- New: `src/driver/target_dir.rs` (where a build's output goes), `src/driver/freshness.rs` (a build's inputs and their fingerprint), `src/driver/run.rs` (`run`, `exit_code`, `TempDir` moved out of `pipeline.rs`, which is at 495 lines); tests beside each, `tests/target_dir.rs` end to end.
- Changes: `build.rs`, `pipeline.rs` (smaller), `init.rs` (`.gitignore`), the spec (sections 6 and 9, row 333), the skill (tools page), CHANGELOG, CLAUDE.md's commands.
- Decisions: 244 (`[programs]`: names give outputs their names), 243 (workspace members share nothing but the lock). A new entry, 246, records the user's choices of 2026-12-06: `debug`/`release` folders, and `run` reusing an unchanged build. None open.

## REQUIREMENTS

### Must Do

- **Which builds:** a program or library governed by a package's `lugha.toml` (found from its main file, as today), whether named by program or given as a file. A main file with no manifest builds exactly as today.
- **Where:** `<package>/target/<profile>/<name>`, where `<profile>` is `debug` for `-O0` and `release` for `-O2`, and a `--target` other than the machine lughac runs on adds a folder: `target/<triple>/<profile>/<name>`. `<name>` is the program's name from `[programs]`, else the main file's stem; with `.exe` on Windows; `--shared` gives the library's usual name there (`lib<stem>.so`, `.dylib`, `.dll`, `.wasm`), with `lib.h` and `--jni`'s files beside it. `-o` still wins and is never reused (below). The folders are created as needed.
- **Reuse:** `build` and `run` compute a fingerprint of everything the build reads (below) after the front end (so warnings still print every time). When `target/<…>/.fingerprint/<name>` matches and the output exists, they skip codegen and linking: `build` prints `<path> is up to date` and exits 0; `run` runs the existing program. Otherwise they build, then write the fingerprint.
- **The fingerprint covers:** lughac's own executable (path, size and modification time, which change with every build of lughac, prelude and std included); the command's flags (`-O`, `--cpu`, `--target`, `--shared`, `--jni` and its language); every source file the front end loaded, by contents (the package's, path packages', git packages' at their commit); every `lugha.toml` read and the `lugha.lock` used; each `[link]` C file and the headers it includes (the object cache's `Fingerprints`) and the `pkg-config` flags the build takes; the C compiler's `--version` text (as the object cache keys it); and the build-time variables `LUGHA_CC`, `LUGHA_RC_CHECK`, `LUGHA_CALL_COSTS`, `LUGHA_OPENSSL_*`, `LUGHA_LIBS_*`, `LUGHA_INCLUDE_*`, `ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT`, `PKG_CONFIG_*`. The fingerprint file lists each input with its own hash, so a person can see what changed.
- **Writes are whole:** the output and its fingerprint are written to temporary names in the same folder and renamed into place, fingerprint last, so a stopped or concurrent build never leaves a matching fingerprint over a half-written program.
- **`run` of a lone file** keeps today's temporary folder; `run` in a package builds into `target/` like `build`.
- **`lughac init`** writes `.gitignore` as `/target/` (programs and libraries alike).
- **Failures** are internal errors (exit 2) naming the path: `target/` can't be created or written. An unreadable or malformed fingerprint file just means "not fresh": the build runs and rewrites it.

### Must NOT Do

- No `lughac clean` and no `--release` flag: deleting `target/` forces a rebuild, and `-O2` already says release (calls below; easy to add later).
- No reuse for `test`, `check`, `facts` or `--emit`: `test` builds each test in its own process and keeps today's temporary folders (a later PRP if wanted).
- No caching of compiled functions or modules inside a build: this reuses a whole finished program or nothing.
- No shared `target/` for a workspace: each member keeps its own (decision 243: members share only the lock).
- No change to how `cc`, `zig`, `pkg-config` or the NDK run, nor to what they're given: this only decides whether a build runs, and where its output goes.
- No tracking of libraries outside the package (system `.so`/`.a` files a `[link]` names): like cargo, a changed system library is picked up by deleting `target/`.

## DESIGN

**Calls my judgement settled (for review):**

- **`debug` is `-O0`, `release` is `-O2`:** those are lughac's only two levels, and `-O0` is the default, as cargo's debug is. `--cpu` stays in the fingerprint, not the path: two CPU levels in one folder rebuild each other, which is rare.
- **The machine's own target has no triple folder,** whether `--target` names it or not: it's the same program, and `target/debug/server` is what people type most.
- **Inside a package, a file builds into `target/` too** (`lughac build cmd/admin.la` → `target/debug/admin`): where output goes depends on the package, not on how the program was named. This moves today's `./admin` (Breaking).
- **Fingerprint after the front end, not before:** reading the sources needs the loader anyway (imports decide which files count), checking costs ≈ 25 ms, and warnings keep showing on every `run`. The saving is codegen, LLVM and linking: ≈ 160 ms at `-O0`, ≈ 770 ms at `-O2` for wordfreq.
- **lughac's executable by size and time, not contents:** hashing a 100 MB binary on every run would cost more than it saves; any rebuild of lughac changes its time.
- **Runtime-only variables** (`LUGHA_WORKERS`, `LUGHA_RC_REPORT`, `LUGHA_RC_POISON`, `LUGHA_COPY_REPORT`, `LUGHA_SCHED`) are left out, so switching them never rebuilds; `LUGHA_RC_CHECK` counts because it changes the build too.
- **`-o` is never reused:** a path the user named might be anything, so it is always written; reuse is only for `target/`.
- **The fingerprint is a text file,** one `input hash` line each, hashed with the hasher `object_cache.rs` already uses (no new crate).

**Security:** no new external input beyond files lughac already reads; the fingerprint file is read only to compare it, never to decide which file to open. No `unsafe`, no new dependency, no change to how anything runs. Paths under `target/` are built from validated program names (`[programs]` names allow no `/` or `..`) and file stems.

**Breaking:** `lughac build` inside a package writes `target/debug/<name>`, not `./<name>`; scripts copying `./<name>` must change or pass `-o`.

## TESTS

- [ ] `target_dir.rs` unit tests: debug and release paths; a foreign target's triple folder; the default target named explicitly gives no triple folder; `.exe` on Windows; library names for `--shared`; a lone file gives no `target/` path.
- [ ] `freshness.rs` unit tests: equal inputs give an equal fingerprint; each kind of input changing (a source's text, a flag, `-O`, `--cpu`, a manifest, the lock, a `[link]` header, a build-time variable) changes it; a runtime-only variable doesn't; a malformed fingerprint file reads as not fresh.
- [ ] `tests/target_dir.rs` (end to end, a temporary package): `build` writes `target/debug/main`; a second `build` prints `is up to date` and leaves the file's time unchanged; editing a source rebuilds; `-O2` writes `target/release/main`; `run` twice prints the program's output both times and builds once (the output's time unchanged); `-o out` writes `out` and no fingerprint; a lone file still writes `./prog`; `lughac init` writes `/target/` into `.gitignore`.
- [ ] Existing tests that expect `./<name>` from a package build (`tests/programs_table.rs`, `tests/init.rs`) updated to `target/debug/<name>`.

## ACCEPTANCE

- [ ] `lughac run` twice in an `init`ed package: the second run starts without compiling.
- [ ] `lughac build` and `lughac build -O2` leave `target/debug/main` and `target/release/main` side by side.
- [ ] `cargo test --lib driver::target_dir driver::freshness driver::run`, `--test target_dir`, `--test programs_table`, `--test init` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; spec (sections 6 and 9, row 333, Breaking), skill, CHANGELOG (Breaking) and CLAUDE.md's commands updated.
