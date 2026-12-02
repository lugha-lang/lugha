## FEATURE: 32-bit Android (`armv7-linux-androideabi`): milestone 299

## OBJECTIVE

Lugha programs and libraries build for 32-bit Android phones, as for 64-bit ones:

```sh
lughac build --target=armv7-linux-androideabi hello.la
adb push hello /data/local/tmp/ && adb shell /data/local/tmp/hello    # Hello, world!
lughac build --shared --jni com.example.Words --target=armv7-linux-androideabi words.la
```

The program runs on a phone whose system is 32-bit only, such as the Galaxy A03 Core on Android 13 Go, with tasks, channels, panics, files, sockets, C structs by value and lockdown as on 64-bit Android. The `--jni` library goes into an app's `lib/armeabi-v7a/`.

## CONTEXT

- **Read first:**
  - `src/codegen/targets.rs`, `src/link/ndk.rs` (Android through the NDK's `clang`), `src/link/systems.rs` (Android's runtime parts);
  - `src/codegen/c_abi_arm32.rs` (AAPCS with floats in VFP registers, Debian's armhf);
  - `runtime/os/linux/arm.c` and `os.c`, `runtime/os/linux/lockdown.c` (seccomp for ARM), `runtime/os/android/`;
  - `src/driver/emulate.rs` (Android builds never run here), `src/driver/jni.rs`;
  - `tests/android.rs`, `tests/android_run.sh`, `tests/android/known.txt`, `tests/platform_suite.rs`, CI's `cases-android` job.
- **Spec and Draft:** Part 9 (a target changes where a program runs, not what it means); section 8 (C's calling rules per target, `c_long` and kin); the spec's Android paragraph and `--target` row.
- **Decisions:** 229 (Android through the NDK, Android 10+), 232 (32-bit ARM, 4-byte pointers), 233 (C's own integer types), 235 (this one). None open.

## REQUIREMENTS

### Must Do

- **The target `armv7-linux-androideabi`:** ARMv7-A with NEON and VFP (every `armeabi-v7a` phone on Android 10+), API 29, built by the NDK's `clang` (`--target=armv7a-linux-androideabi29`). Programs (PIE executables) and `--shared` libraries, `--jni` included.
- **C's calling rules:** Android's `armeabi-v7a` passes `f32` and `f64` in core registers and on the stack (`softfp`, AAPCS's base variant), never in VFP registers, so an `extern struct` of floats goes as words, and a float or double result comes back in `r0`/`r1`. LLVM's triple chooses it for Lugha's own calls; `c_abi_arm32.rs` gets the base variant beside the VFP one.
- **The runtime:** Linux's ARM32 code (`os/linux/arm.c`: the thread pointer `TPIDRURO`, the task switch, which keeps `d8`–`d15` and FPSCR, as VFP has them) with Android's parts (the folder walk, no Landlock). `-D_FILE_OFFSET_BITS=64` for every C file, so files past 2 GiB work. 1 MiB task stacks, as on any 32-bit target.
- **Lockdown:** seccomp as for 32-bit ARM Linux (`AUDIT_ARCH_ARM`), Landlock never, as on 64-bit Android.
- **C's own integer types:** `c_long` and the pointer-sized ones are 4 bytes, as on any 32-bit target.
- **`run` and `test`** refuse it as they refuse 64-bit Android ("runs only on Android: … `adb shell`").
- **The phone's checks:** `sh tests/android_run.sh <folder> [known]` takes the known-failures file as a second argument (64-bit Android's by default), and `tests/android32/known.txt` lists what fails there, each with why: the 2038 dates first.
- **CI** builds the cases and the suite for the target in `cases-android` and keeps them as an artifact, `android32-programs`, for a run on a phone. Nothing runs them in CI.
- **Docs:** the spec (the `--target` row, the Android paragraph, the change list, §11), the Draft's Part 9, README, CHANGELOG, TODO and CLAUDE.md, and how to run the checks on a phone.

### Must NOT Do

- **No Android older than 10,** whose bionic has no thread-locals of its own (decision 229).
- **No ARMv6 (`armeabi`),** which no Android 10 phone needs.
- **No fix for 2038 on 32-bit Android:** bionic's `time_t` is 32 bits there and can't be widened. A date past it is listed in `known.txt`, not worked around.
- **No apps:** packaging an APK stays out of scope (decision 229).
- **No CI runner** for it: GitHub's Android emulators can't run 32-bit ARM.

## DESIGN

- **Target:** `Target::Armv7Android`, `Arch::Arm`, pointer 4 bytes, `is_android()`. Its LLVM triple is `armv7-unknown-linux-androideabi29`, whose default float ABI is `softfp`; the CPU stays "generic" with `+neon`, as Debian's armhf.
- **C's structs by value:** `classify_arm32` takes whether floats go in VFP registers; under `softfp` there's no homogeneous-float case, so floats are words like anything else, and a result of up to 4 bytes is in `r0`, else `sret`.
- **The NDK:** `ndk::args` already puts the API level after the triple; the table gains `armv7a-linux-androideabi` for this target, whose `clang` name differs from the triple's (`armv7a`, not `armv7`).
- **Runtime parts:** Android's, unchanged; `os/linux/arm.c` is already among them.
- **No new diagnostics.** Nothing security-sensitive changes: the same lockdown filter and the same NDK `clang` invocation.

## TESTS

- [ ] `src/codegen/targets.rs`: the triple, `Arch::Arm`, 4-byte pointers, `is_android()`, the LLVM triple.
- [ ] `c_abi_arm32.rs`: under `softfp` a float pair, a double and a struct of 4 floats go as words, a `float` result is `i32`; the VFP variant is unchanged.
- [ ] `src/link/ndk.rs`: the NDK's target name for it.
- [ ] `tests/android.rs`: the cases build for the target (with an NDK); an `extern struct` of floats round-trips with C compiled by the NDK, checked on the phone.
- [ ] `tests/platform_suite.rs`: the suite builds for the target; `tests/android32/known.txt` is checked like the others.
- [ ] `tests/c_sized.rs` and `tests/jni.rs`: the library builds for the target.
- [ ] **On the phone** (by hand, `adb`): `sh tests/android_run.sh android32 tests/android32/known.txt` passes: the cases and the whole suite.
- [ ] Every other target is unchanged: `cargo test --lib`, `--test arm32`, `--test android`.

## ACCEPTANCE

- [ ] The objective's commands work, run on the Galaxy A03 Core.
- [ ] The suite passes on the phone, but `known.txt`'s cases.
- [ ] CI builds the target's cases and suite.
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Docs updated as listed.

## DECIDED HERE (for review)

1. **The name `armv7-linux-androideabi`,** as Rust names it, beside `aarch64-linux-android`.
2. **ARMv7-A with NEON:** every `armeabi-v7a` device on Android 10+ has NEON (the NDK has assumed it since r21).
3. **`softfp` as Android's ABI requires,** a second variant of the ARM32 rules rather than a separate file.
4. **2038 is a known limit** on 32-bit Android, listed with why, since bionic can't widen `time_t` there.
5. **Checked on a real phone by hand, built in CI;** the phone's results are reported with the merge.
6. **Decision 235** reverses 229's "not now" for 32-bit Android.

## CHANGED WHILE BUILDING (for review)

1. **The LLVM triple is the NDK's own,** `armv7a-unknown-linux-android29` (what its `clang` normalizes `armv7a-linux-androideabi29` to), so LLVM reads the Android version and uses bionic's thread-locals.
2. **A TLS bug on 32-bit, fixed (security-sensitive file, for review):** `runtime/openssl/tls.c` and `tls_keys.c` made each connection's and context's handle with `(int64_t)(intptr_t)pointer`, sign-extended, so on a phone, whose heap lies above 2 GiB, every handle was negative and `std.tls` took the connection for closed. They are `(int64_t)(uintptr_t)` now. Only the cast changes; nothing about TLS itself. Under qemu and the x86-64 emulator addresses stayed low, which hid it.
3. **`tests/android32/known.txt`** lists, beyond the 32-bit address space's five: no `perl` on Android (as 64-bit), the local time at `i64.MAX` (past 2038), and `size.la`'s FIFO (SELinux, as 64-bit) and its 5 GiB file, which the phone's own 32-bit `truncate` makes 1 GiB.
4. **The phone's run:** the Android cases and the whole suite on a Galaxy A03 Core (Android 13 Go), reported with the merge.

