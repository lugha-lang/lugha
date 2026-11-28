## FEATURE: lughac on Windows — milestone 288

## OBJECTIVE

lughac itself builds and runs on Windows (x86-64 and ARM64), from source, as it does on Linux and a Mac: `build`, `run`, `test`, `check`, `fmt`, `lsp` and the VS Code extension all work there, and a program built on Windows runs on that PC.

```bat
:: once: Rust (rustup, MSVC host), zig 0.17+ on PATH, and LLVM 21's official archive unpacked
set LLVM_SYS_211_PREFIX=C:\llvm-21
cargo install --path .
lughac run hello.la                :: builds hello.exe with zig, runs it here
lughac test                        :: tests run as on Linux
lughac build app.la --target aarch64-apple-darwin   :: other targets through zig as before
```

The second of three steps the user chose (2026-11-27): lughac on a Mac from source (milestone 287), on Windows from source (this PRP), then prebuilt downloads. The user chose static LLVM on Windows (2026-11-28).

🔒 **Security-sensitive:** how lughac starts what it builds (`src/driver/emulate.rs`: Windows' own programs run directly) and how the C compiler runs (`src/link/`: zig for Windows' own builds). This needs your review before any code.

## CONTEXT

- **Read first:** `src/codegen/targets.rs` (`Target::native`), `src/driver/emulate.rs` (`choose`), `src/driver/linking.rs` and `src/link/compiler.rs` (`cc` for the native target, zig for others), `src/link/openssl.rs`, `src/modules/cache.rs` (the cache's folder), `src/driver/pipeline.rs` (exit codes from signals: `std::os::unix`), `src/driver/update.rs` (`HOME`), CI's `windows` job, `README.md`'s "Working on lughac", PRP-305 (the Mac's port, which this mirrors).
- **Spec:** section 9's `--target` row (the default target is the machine lughac runs on); the Draft's Part 9 (lughac on Mac and Windows last).
- **Decisions:** DECISION-005 (LLVM 21, shared library), amended here for Windows only (below). Nothing open.

## RESEARCH (summary)

- **LLVM 21 on Windows:** LLVM's releases ship `clang+llvm-21.1.x-x86_64-pc-windows-msvc.tar.xz` and an `aarch64-pc-windows-msvc` one, holding `llvm-config.exe` and static `.lib` files, no `LLVM.dll` that Rust can link (LLVM as one DLL on Windows is still experimental). inkwell's `-prefer-dynamic` falls back to static linking when no shared library is found, so the feature stays as it is. MSYS2's mingw `libLLVM-21.dll` is the only ready-made DLL, and would tie lughac to MSYS2. To check on CI first: whether the archive's `llvm-config --system-libs` names a library it doesn't ship (libxml2, zlib); if so the build links Windows' own or turns that off, and this PRP says which.
- **Rust host:** `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`, rustup's default on Windows, matching LLVM's archives. lughac itself is MSVC-built; the programs it builds stay MinGW (`*-pc-windows-gnu`, through zig), as today.
- **No `cc` on Windows:** zig already builds every Windows program on Linux; on Windows it builds them natively the same way.
- **What lughac assumes of Unix today:** `std::os::unix` in `pipeline.rs` (signal → 128 + N), `emulate.rs` (permissions), one test in `compiler.rs`; the cache under `$XDG_CACHE_HOME` or `$HOME/.cache` (Windows sets neither by default); `update.rs`'s `HOME`; tests that use `sh`, `/tmp`, Unix permissions, signals or Linux itself (about a dozen files beyond those already gated for Linux).
- **Sources:** the lexer already treats `\r\n` as a line end, so files checked out with Windows line endings compile.
- **CI:** `windows-latest` and `windows-11-arm` runners, already used by the `windows` job.

## REQUIREMENTS

### Must Do

**The native target**
- On Windows, `Target::native()` is `x86_64-pc-windows-gnu` on x86-64 and `aarch64-pc-windows-gnu` on ARM64. No `--target` builds `<name>.exe` for the PC lughac runs on, with zig (`zig cc -target …`), since Windows has no `cc`; `$LUGHA_CC` still overrides, as everywhere. Without zig, the existing error for a missing zig says to install it.
- `run` and `test` run a Windows build directly on Windows, the same CPU's only (no emulator; x86-64 builds on an ARM64 PC are refused rather than left to Windows' own emulation, so the rule is one rule everywhere). Every other target is refused with its own message ("runs only on Linux", "runs only on a Mac").
- A program's exit code is its own; Windows has no signals, so no 128 + N mapping there.

**OpenSSL for Windows' own builds**
- A TLS or crypto program built on Windows links the OpenSSL that `LUGHA_OPENSSL_X86_64_PC_WINDOWS_GNU` (or `…_AARCH64_…`) names, as a foreign Windows build does; there is no default place on Windows, so without it E0334 says to set it (and how: `tests/openssl.sh`).

**Where lughac keeps things**
- The cache: `$LUGHA_CACHE`, else `%LOCALAPPDATA%\lugha` on Windows (zig's choice there; Windows sets no `XDG_CACHE_HOME` or `HOME`); Linux and macOS unchanged.
- The manifest lookup stops at the home folder: `HOME`, else `USERPROFILE` on Windows.
- Git packages: `git` as on Linux (`modules/git.rs` unchanged; Git for Windows).

**What else runs there**
- `check`, `fmt`, `lsp`, `update`, `init`, `explain`, `skill`: unchanged, checked on CI's Windows. `fmt` writes `\n` line ends, as everywhere.

**lughac's own build**
- On Windows, LLVM is linked statically from LLVM's official archive (`LLVM_SYS_211_PREFIX`): DECISION-005 amended, "shared, except static on Windows, where LLVM ships no shared library Rust can link".
- The archive's `llvm-config --system-libs` names `libxml2s.lib`, which it doesn't ship and Windows doesn't have (found on CI, 2026-11-28): libxml2 is built static with vcpkg, no optional parts (`vcpkg install libxml2[core]:x64-windows-static`), and its `libxml2.lib` copied into LLVM's `lib\` as `libxml2s.lib` (and `xml2s.lib`, ARM64's archive's name for it). README gives the step.
- The archive is built for a few CPUs only, so inkwell's default `target-all` links functions it lacks (found on CI): inkwell's features become `llvm21-1-prefer-dynamic`, `target-x86` and `target-aarch64`, the two CPUs lughac emits for, on every system (no new crate).
- LLVM's archive is built against the static C runtime (the linker warned `LNK4098`, and code generation crashed): lughac on Windows is built with it too (`.cargo/config.toml`: `+crt-static` for MSVC), so `lughac.exe` also needs no Visual C++ runtime installed.
- lughac's temporary build folder passes over a name already taken (found on CI: Windows reuses process ids quickly and can't remove an executable still open), never reusing the folder.
- The language server reads and writes Windows `file:` URIs in VS Code's form (`file:///c%3A/…`), the drive letter upper-cased in paths; a canonical path's `\\?\C:\…` spelling gives the same URI (found on CI: go-to-definition on an included file). A `lugha.targets` entry rooted without a drive (`\x.la`) is "not a relative path", as `/x.la` is.
- The runtime's temporary source file passes over a name already taken, as the build folder does (found on CI: `could not run cc: The file exists`).
- `lughac init` spells the paths it prints with the system's separator throughout (it printed `shapes\src/lib.la`). Diagnostics name files in the system's spelling (`src\main.la` on Windows), as rustc does.
- The sweeps of every program (`programs`, `leaks`, `rc_check`) skip `tests/windows/known.txt`'s cases on Windows and run one case per CPU there, since starting and linking a program is several times slower than on Linux.

**Tests and CI**
- The Rust test suite builds and passes on Windows: tests needing Unix (a POSIX `sh`, Unix permissions or signals, `/tmp` paths) are compiled for Unix only (`#[cfg(unix)]`), each with a comment saying why; the rest pass unchanged or say why Windows differs.
- The program suite runs natively through `cargo test --test programs`, against `tests/windows/known.txt` (the same programs the zig-built suite runs there).
- CI gains a job, **lughac on Windows**, on x86-64 and ARM64: `core.autocrlf` off before checkout, LLVM 21's archive (cached) and zig, then fmt, clippy, the unit tests and the whole suite (cargo-nextest). The existing `windows` job (programs built on Linux) stays.

**Docs:** README's "Working on lughac" (Windows' steps), CLAUDE.md's stack, DECISION-005's amendment, the spec's `--target` row (Windows' default), §11 row 288, CHANGELOG, TODO (the Windows half of "lughac itself on Mac and Windows").

### Must NOT Do

- No prebuilt binary, installer, winget or Scoop package: step 3.
- No MSVC-built programs: lughac's programs stay `*-pc-windows-gnu`.
- No change to how programs behave on Windows: the same programs CI already runs there.
- No change on Linux or macOS beyond the shared code paths named above (the cache and home lookups gain a Windows branch).
- No emulation: an x86-64 build isn't run on an ARM64 PC.

## DESIGN

- **Files:** `src/codegen/targets.rs` (`native`), `src/link/compiler.rs` and `src/driver/linking.rs` (zig for the native target on Windows), `src/driver/emulate.rs` (Windows' runs), `src/driver/pipeline.rs` (exit codes), `src/modules/cache.rs`, `src/driver/update.rs`, the tests gated for Unix, `.github/workflows/ci.yml`, `README.md`, `DECISIONS.md`.
- **No new crate, no `unsafe` Rust.**
- **What a reviewer should check hardest:** that Windows runs only its own CPU's builds, directly; that zig is found as on Linux (`PATH`, no shell); that a test gated for Unix names why.

## TESTS

- [ ] Unit: `Target::native()` per host OS; `choose` on Windows: its own build runs, the other CPU's and every other system's are refused.
- [ ] Unit: the native compiler on Windows is zig with the target's triple; `$LUGHA_CC` overrides.
- [ ] Unit: the cache root from `LUGHA_CACHE`, else `LOCALAPPDATA` on Windows; the home from `HOME`, else `USERPROFILE`.
- [ ] Unit: exit codes without signals.
- [ ] CI's lughac-on-Windows job, both CPUs: fmt, clippy, unit tests, every integration test that runs on Windows, and the program suite against `tests/windows/known.txt`.
- [ ] Linux's and the Mac's CI unchanged.

## ACCEPTANCE

- [ ] On CI's Windows (x86-64 and ARM64): `cargo install --path .`, then `lughac run`, `lughac test` and the language server work, and the whole suite passes but its known cases.
- [ ] `cargo fmt --check`, clippy and the touched tests are clean on Linux, the Mac and Windows; each file at or under 500 lines.

## DECIDED HERE (for review)

1. **Static LLVM on Windows** (the user's choice), from LLVM's official archive, through the same inkwell feature, which falls back to static: DECISION-005 amended for Windows only.
2. **lughac is built for MSVC** (rustup's default, LLVM's archives), while the programs it builds stay MinGW: the two never link together.
3. **Windows' own builds use zig,** as every Windows build already does: Windows has no `cc`, and zig's MinGW is what CI's Windows programs are tested with.
4. **Both CPUs,** x86-64 and ARM64, as the Windows target already has both and CI has both runners.
5. **No running the other CPU's build:** one rule everywhere (a machine runs its own CPU's builds, or Linux's through qemu), though Windows on ARM64 could emulate x86-64.
6. **The cache in `%LOCALAPPDATA%\lugha`,** as zig and most Windows tools keep caches, since Windows sets neither variable Linux uses.
7. **OpenSSL only from the variable:** Windows has no standard place for it.
8. **Unix-only tests gated with `#[cfg(unix)]`,** not rewritten: each says what it needs. Porting them to Windows is later work if wanted.
9. **Built on CI's Windows only:** there's no Windows machine here, so CI's job (and probes) is how this is built and tested; the first probe checks the LLVM archive links before anything else.

## FOUND ON CI, OUTSIDE THIS PRP (for the user)

- **A program holding `Dir` without `Fs` can't write its own folder on Windows:** lockdown drops it to Low integrity, which writes only where Windows labelled a place Low. So `lughac test` on Windows fails a plain test that writes its fresh folder. Fixing it means lockdown labelling that one folder Low (`os/windows/lockdown.c`, security-sensitive), as Linux's lockdown already lets a test write its `LUGHA_TEST_DIR`. Until then the three tests are compiled for Unix only, saying why. The user chose (2026-11-28): its own PRP, right after this one (PRP-307, milestone 290).
- **`Proc` without `Fs` on Windows starts nothing from Git Bash:** the same Low integrity; the programs it starts fail to initialise (0xC0000142 on x64, 0xC0000005 on ARM64). The spec's "Processes" program and two skill examples are skipped on Windows; the `Dir` PRP should weigh it too.
- **A ring's two-writer check hangs on Windows** (`tests/rings.rs`, `two_writers_at_once_panic`) instead of panicking; cause unknown, ignored on Windows; in BUGS.md.
- **The object cache can delete an entry another build is about to link** (all systems, already on `main`): a build that missed installs its entry by removing the existing folder and renaming its own in, so a build that just hit that entry finds `object.o` gone (`codegen::split_struct_values_behave_as_whole_ones` on Linux CI). A fix: keep an existing entry that still hits instead of replacing it. A small fix of its own, after this PRP.
- **ARM64 Windows prints the smallest subnormal wrongly:** `5.0e-324` comes out as `3.3621031431120935e-4932` (the C library zig links). `tests/json.rs` accounts for it; in BUGS.md.
