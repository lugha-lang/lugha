## FEATURE: zig inside the Windows downloads — milestone 293

## OBJECTIVE

A Windows user unzips lughac and builds a program, with nothing else installed:

```powershell
Expand-Archive lughac-0.18.24-x86_64-pc-windows-msvc.zip
$env:PATH = "$PWD\lughac-0.18.24-x86_64-pc-windows-msvc;$env:PATH"
lughac run hello.la        # builds hello.exe with the zig beside lughac.exe
```

Today the same command stops with "zig not found" until zig 0.17 is installed and on `PATH`.

## CONTEXT

- **Read first:** `src/link/zig.rs` (`check`: `zig version` from `PATH`, 0.17.0 or newer), `src/link/compiler.rs` (`for_target`: the program `zig`, its cache under lughac's), `src/link/openssl.rs` (`lughac_dir`: the folder holding lughac, links resolved, `\\?\` dropped), `.github/workflows/release.yml` (the Windows jobs already download and check zig 0.17.1 to run their checks).
- **Spec:** §9 step 6 ("zig must be on `PATH`") gains the zig beside lughac. No language change.
- **Decisions:** decision 231's "Not now: zig in the downloads" is reversed for Windows by the user's choice (2026-11-29). Nothing open.

## REQUIREMENTS

### Must Do
- **The Windows zips carry zig:** the whole of zig 0.17.1 for that CPU (the archive CI already pins by SHA-256), in `zig/` beside `lughac.exe`, its own `LICENSE` with it.
- **lughac uses it:** the zig it runs is `zig/zig.exe` (`zig/zig` elsewhere) in the folder holding lughac's executable when that file exists, else `zig` from `PATH` as today. `$LUGHA_CC` still overrides both. The version check (0.17.0 or newer) applies to either, and its message names which zig it ran.
- **A general rule**, as for OpenSSL: any lughac with a `zig/` beside it uses that zig; only the Windows downloads ship one.
- **The release proves it:** each Windows job runs hello and the crypto program from the unpacked folder with no zig on `PATH`.
- **README:** Windows needs nothing more; the zig line for Windows goes.

### Must NOT Do
- No zig in the Linux or Mac downloads (they have a C compiler; zig serves only builds for other systems there).
- No trimming of zig's files: lughac on Windows also builds for Linux and macOS through the same zig, which needs their C libraries.
- Never run a `zig` from the current folder or anywhere but those two places.

## DESIGN

- `zig::program() -> PathBuf`: `lughac_dir()/zig/zig(.exe)` if it is a file, else `"zig"`. `check` and `Compiler::for_target` use it; the object cache already keys entries by the compiler's words and `zig version`, so switching zigs recompiles rather than reusing.
- `lughac_dir` moves from `openssl.rs` to `link/mod.rs` (shared by both lookups).
- **Size:** zig's Windows archive is about 100 MB; each Windows zip grows from about 43 MB to about 140 MB.

## TESTS
- [ ] `src/link/zig.rs`: the zig beside lughac is chosen when its file is there, `zig` from `PATH` otherwise (a function taking the folder, tested with a temporary one).
- [ ] An integration test: a copy of lughac with a fake `zig/zig` script beside it, printing an old version, gets the version error naming that path (Unix; the script is a shell script).
- [ ] `release.yml` by hand: both Windows jobs pass their checks with no zig on `PATH`.

## ACCEPTANCE
- [ ] A release run's Windows zips hold `zig/`, and hello and the crypto program build from the unpacked folder with nothing on `PATH`.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] README, decision 231 (amended), spec §9 and §11 row 293, CHANGELOG, CLAUDE.md.

## DECIDED HERE (for review)

1. **The zig beside lughac wins over `PATH`:** it is the version the release was built and checked with. A user who wants another zig deletes the bundled `zig/` folder (README says so); `$LUGHA_CC` still overrides everything, as today.
2. **Whole zig, not trimmed:** trimming its other targets' C libraries would break builds for Linux and macOS from Windows, which lughac supports.
3. **A general rule, not Windows-only code:** one lookup, as with `openssl/<target>`.
4. **Milestone 293; decision 231 amended.**
