## FEATURE: Prebuilt lughac downloads for Linux, Mac and Windows — milestone 292

## OBJECTIVE

Pushing a version tag (`v0.18.23`) makes a draft GitHub release holding a ready lughac for five systems, one self-contained archive each, with checksums and GitHub's build attestations. Once the user publishes it, anyone can install without Rust or LLVM:

```sh
# Linux (x86-64 or ARM64) and Mac (Apple Silicon)
curl -LO https://github.com/lugha-lang/lugha/releases/download/v0.18.23/lughac-0.18.23-x86_64-unknown-linux-gnu.tar.gz
curl -LO https://github.com/lugha-lang/lugha/releases/download/v0.18.23/SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS          # shasum -a 256 -c on a Mac
tar xzf lughac-0.18.23-x86_64-unknown-linux-gnu.tar.gz
export PATH="$PWD/lughac-0.18.23-x86_64-unknown-linux-gnu:$PATH"
lughac run hello.la
```

```powershell
# Windows (x64 or ARM64): unzip, add the folder to PATH, install zig 0.17
lughac run hello.la
lughac run https_get.la     # std.tls works: the OpenSSL for Windows comes in the zip
```

## CONTEXT

- **Read first:** `.github/workflows/ci.yml` (the "lughac on macOS" and "lughac on Windows" jobs: how lughac builds there; the build job's OpenSSL for Windows), `src/link/openssl.rs` (`find`: `LUGHA_OPENSSL_<TARGET>`), `Cargo.toml` (inkwell's `llvm21-1-prefer-dynamic`), README's "Working on lughac", DECISION-005, decision 226 (versions: "not now … a release process").
- **Spec:** §9's `--target` row and step 6 (where a foreign target's OpenSSL comes from) gain the folder beside lughac. No language change.
- **Decisions:** DECISION-005 amended (static LLVM for release builds everywhere); a new decision 231 (how lughac is released). Nothing open.
- **The user's choices (2026-11-28):** static LLVM everywhere; the Windows downloads bundle OpenSSL for Windows; unsigned for now, with checksums and attestations; archives only, no install script.

## REQUIREMENTS

### Must Do
- **`.github/workflows/release.yml`**, on a pushed tag `v*` (and by hand, `workflow_dispatch`, which builds and checks everything but publishes nothing): five jobs, one per system:
  - `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`, built in an Ubuntu 22.04 container (glibc 2.35, so it runs on Ubuntu 22.04+, Debian 12+, Fedora 36+ and their kin);
  - `aarch64-apple-darwin`, for macOS 14.4+;
  - `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`, as CI's "lughac on Windows" builds.
- **Static LLVM in every release build**, from LLVM 21.1.8's official archive for that system (SHA-256 pinned, as on Windows), only the static libraries unpacked, so inkwell's feature falls back to static as it does on Windows. Source builds keep shared LLVM on Linux and Mac (DECISION-005 as amended).
- **Self-contained:** each `lughac` needs only what every machine of its system has. Linux: glibc, and libstdc++ linked statically; nothing from LLVM, libxml2, zlib or zstd at run time (static, or not needed). Mac: system libraries only (`libSystem`, `libc++`, `libz`, `libxml2` ship with macOS). Windows: nothing (static C runtime, as today). Each job checks this: `ldd` / `otool -L` / `dumpbin /dependents` against an allowed list.
- **Before uploading, each job proves its binary:** `lughac --version` equals the tag; `lughac run` of a hello program prints `hello` (Linux in a bare `ubuntu:22.04` container with only `gcc`, not where it was built; Mac; Windows with zig); on Windows also a `std.crypto` program through the bundled OpenSSL. The tag must equal `Cargo.toml`'s version, or the workflow fails before building.
- **Archives:** `lughac-<version>-<triple>.tar.gz` (Linux, Mac) and `.zip` (Windows), each one folder of the same name holding `lughac` (`lughac.exe`), `LICENSE`, `README.md`; the Windows ones also `openssl/x86_64-pc-windows-gnu/` and `openssl/aarch64-pc-windows-gnu/` (`include/`, `lib/libssl.a`, `lib/libcrypto.a`) with OpenSSL's `LICENSE.txt`. Plus `SHA256SUMS` over the five archives.
- **Attestations:** each archive gets a build-provenance attestation (`actions/attest-build-provenance`), so `gh attestation verify <file> -R lugha-lang/lugha` proves it came from this repository's workflow at that tag.
- **The release is a draft:** the workflow creates it with the archives, `SHA256SUMS` and notes (a link to CHANGELOG at the tag, which keeps one Unreleased section, and how to check a download); the user reads it and publishes it.
- **OpenSSL beside lughac (all systems, used by the Windows downloads):** when `LUGHA_OPENSSL_<TARGET>` is unset, lughac looks for `openssl/<target>/` in the folder holding its own executable (symbolic links resolved), and uses it if it is a complete OpenSSL folder (the same checks as the variable's, E0336 if it exists but isn't one). The variable still wins. Only for a foreign-built OpenSSL's targets (those that take `LUGHA_OPENSSL_*` today): never the machine's own system OpenSSL on Linux, never in place of Homebrew's on a Mac unless the folder is there.
- **README:** a "Download" section first: the five archives, the three commands per system, checking `SHA256SUMS` and `gh attestation verify`, what each system still needs (Linux: a C compiler, `libssl-dev` for TLS; Mac: Xcode's command-line tools, `openssl@3` for TLS; Windows: zig 0.17), and getting past Gatekeeper (`xattr -d com.apple.quarantine lughac`) and SmartScreen ("More info → Run anyway").

### Must NOT Do
- No signing or notarization (the user's choice, for now); no install script; no package managers (Homebrew, winget, apt) yet.
- No zig in the downloads (about 50 MB per system, and Windows users install it once with `winget install zig.zig`).
- Never publish from the workflow: draft only. Never run on pull requests or branches.
- No change to source builds: `cargo build` on Linux and Mac still links shared LLVM.
- No Intel Mac download (decision 228), no musl or Android build of lughac itself.

## DESIGN

- **Workflow permissions:** `contents: write` (the draft release), `id-token: write` and `attestations: write` (attestations), given to the publishing job only; the build jobs read only. Actions pinned by commit hash, as in `ci.yml`.
- **Static LLVM on Linux and Mac:** unpack only `bin/llvm-config`, `include/` and `lib/*.a` from LLVM's archive; with no `libLLVM.so`/`.dylib` present, `llvm21-1-prefer-dynamic` links static. `llvm-config --system-libs` may name zlib, zstd and libxml2: linked statically from the container's `-dev` packages (`.a`) on Linux; on a Mac, from the system. libstdc++ by `-static-libstdc++` on Linux (a `RUSTFLAGS` link arg, release builds only).
- **The bundled OpenSSL** is the build job's (`tests/openssl.sh`, OpenSSL 3.5 LTS, SHA-256 pinned) for both Windows targets, so either Windows download can build for either Windows CPU.
- **Lookup beside the executable** (`src/link/openssl.rs`, security-sensitive: where lughac takes C libraries from): `std::env::current_exe()`, canonicalised; `<dir>/openssl/<triple>`; the folder checked by the existing `Folder` validation; a missing folder is "not there", not an error. A test with a fake `openssl/<triple>` beside a copied `lughac`.
- **Sizes:** about 60–100 MB per binary (LLVM's code generators for x86-64 and ARM64 only, as today's features select); archives compress to about a third.

## TESTS
- [ ] `src/link/openssl.rs`: unit tests for the lookup: the variable wins over the folder; the folder is used when the variable is unset; an incomplete folder is E0336 naming what's missing; no folder means not found.
- [ ] `tests/openssl_beside.rs` (or in an existing file): lughac copied into a temporary folder with a fake `openssl/<triple>/`; a `--target` build of a `std.crypto` program finds it (checked through `--emit` or the link line, without needing a real OpenSSL).
- [ ] The release workflow run by hand on a branch (`workflow_dispatch`): five archives built, each passing its own checks (version, dependencies, hello world, the Windows crypto program), `SHA256SUMS` correct; nothing published.
- [ ] Linux's archive run in a bare `ubuntu:22.04` and its ARM64 twin; the Mac's on CI's macOS runner; Windows' on both runners.

## ACCEPTANCE
- [ ] A hand-run of `release.yml` makes all five archives, every check green, no release published.
- [ ] Pushing a test tag on a probe makes a draft release the user can inspect (deleted afterwards), and `gh attestation verify` accepts its files.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] README's Download section; DECISION-005 amended; decision 231; spec §9 (OpenSSL beside lughac) and §11 row 292; CHANGELOG; CLAUDE.md's stack; TODO's entry removed.

## FOUND WHILE BUILDING (approved by the user, 2026-11-29)

- **The runtime didn't compile on Ubuntu 22.04**, on `main` already: `runtime/os/linux/lockdown.c` used `LANDLOCK_ACCESS_FS_REFER` (Linux 5.19) and `LANDLOCK_ACCESS_FS_TRUNCATE` (6.2) from the system's headers without a guard, and 22.04's are 5.15. They are now defined at their fixed kernel values when the headers lack them, so the runtime compiles there and still limits both wherever the running kernel knows them (the code already asks the kernel's Landlock version first). The release's run on a bare Ubuntu 22.04 is its test; reproduced locally by compiling against a header without the two names.
- **lughac's folder is resolved without `\\?\` on Windows**: resolving links there gives `\\?\D:\…`, which zig's compiler can't take headers from.

## DECIDED HERE (for review)

1. **Five systems**, the ones lughac builds and is tested on: Linux x86-64 and ARM64 (glibc), Mac Apple Silicon, Windows x64 and ARM64.
2. **glibc 2.35 baseline** (built in Ubuntu 22.04): old enough for every maintained mainstream distribution, new enough for LLVM's own archives, which are built on it.
3. **A tag triggers it, the release is a draft:** the user already okays every tag; publishing stays a person's step.
4. **The tag must equal `Cargo.toml`'s version**, checked first, so a release can't claim a version its binary doesn't print.
5. **OpenSSL beside lughac is a general rule** (`openssl/<triple>` next to the executable, for any foreign target), though only the Windows downloads ship one: one lookup rule, not a Windows special case, and a Linux user can drop a folder there too.
6. **Both Windows OpenSSLs in both Windows zips:** each lughac builds for both Windows CPUs; about 10 MB each.
7. **README and LICENSE in every archive, OpenSSL's licence beside its folder:** GPL-3.0 and Apache-2.0 both ask that the licence travel with the binary; the source is the tag's, linked from the release.
8. **Attestations, not signatures:** free, tied to this repository's workflow, and checkable with `gh`. They don't quiet Gatekeeper or SmartScreen; signing is a later PRP.
9. **Pre-release tags:** `v<version>-<label>` (`v0.18.23-rc.1`) is accepted too and drafted as a pre-release, for release candidates; it is how the workflow was tested on a real tag.
10. **Linux is linked by LLVM's own clang and lld:** LLVM's Linux archives hold bitcode (built with link-time optimisation), which the system's linker can't read. libstdc++, zlib, zstd and libffi come from static copies found first; libxml2, which only LLVM's Windows-manifest reader uses and lughac never calls, from an empty archive.
11. **Milestone 292; decision 231** ("How lughac is released"), closing decision 226's "not now: a release process".
