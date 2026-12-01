## FEATURE: 32-bit ARM Linux, and 4-byte pointers throughout lughac: milestone 296

## OBJECTIVE

Lugha programs build for 32-bit ARM Linux and run there exactly as on every other target, with tasks, channels, files, sockets, processes, panics and lockdown included:

```sh
lughac build --target=armv7-unknown-linux-gnueabihf hello.la    # Raspberry Pi OS 32-bit, Debian armhf
lughac build --target=armv7-unknown-linux-musleabihf hello.la   # a static executable
lughac run --target=armv7-unknown-linux-gnueabihf hello.la      # under qemu-arm: Hello, world!
```

To get there, lughac stops assuming 8-byte pointers: every layout follows the target's pointer size. This is the groundwork WebAssembly needs (PRP-312, wasm32), proven by the whole program suite running at 4-byte pointers.

## CONTEXT

- **Read first:**
  - `src/codegen/targets.rs` (the `Target` table, "all have the same scalar sizes");
  - `src/codegen/emit.rs` (the LP64 assertion, `initialize_*`);
  - `src/codegen/split_leaves.rs` (`byte_size`: pointers are 8), `src/codegen/structs.rs` (`layout`);
  - `src/codegen/c_abi*.rs` (calling rules per system), `src/codegen/unwind.rs` (the personality);
  - `src/link/zig.rs` and `src/link/runtime_parts.rs`, `src/driver/emulate.rs` (qemu);
  - `runtime/os/linux/aarch64.c` (a CPU's switch), `runtime/os/linux/lockdown.c` (the seccomp architecture check), `runtime/tasks/stacks.c` (stack reservations on a small address space);
  - `tests/arm.rs`, `tests/platform_suite.rs`, `tests/suite.sh`, and CI's ARM jobs.
- **Spec and Draft:**
  - Part 9: a target changes where a program runs, not what it means (PRT-01);
  - zig builds foreign targets (9.1);
  - the task switch per CPU and OS, stack overflow per OS (9.2 rule 4);
  - lockdown where the kernel allows (rule 5).
  - §8 lists targets.
  - No language change.
- **Decisions:** decision 229 listed "32-bit ARM" as not now. The user chose it (2026-12-01) as the way to prove 4-byte pointers before wasm32, so it's reversed by a new decision, 232. Nothing open.

## REQUIREMENTS

### Must Do

- **Two targets:**
  - `armv7-unknown-linux-gnueabihf` (glibc, dynamic);
  - `armv7-unknown-linux-musleabihf` (musl, static, zig's libunwind), as ARM64 has both.
  - Both are built through zig (`arm-linux-gnueabihf.2.34`, `arm-linux-musleabihf`, from the fixed table) for zig's baseline: ARMv7-A with NEON and hard float.
  - `--cpu` stays x86-64's flag. It's refused for these targets, as it is for ARM64.
- **4-byte pointers:**
  - **The size comes from the table.** The `Target` table states each target's pointer size, and the LP64 assertion checks the machine against it.
  - **Codegen:** `byte_size`, struct, enum, closure, frame and object layouts, array element sizes, and the hand-written offsets all come from it.
  - **The runtime's C:** its `_Static_assert`s, size classes and the layouts generated code shares with it are checked at 4 and 8 bytes.
  - **Unchanged:** the object header stays 16 bytes (the visit word and count, both 64-bit), and integers keep their sizes.
- **The runtime on ARM32:**
  - `os/linux/arm.c`: the thread pointer (`TPIDRURO`), the task switch (AAPCS's callee-saved `r4`–`r11`, `lr`, `d8`–`d15`, and `FPSCR`), a new task's entry, and running on another stack;
  - stacks and the allocator's region sized for a 3 GiB address space;
  - time and file offsets 64-bit on glibc (`-D_TIME_BITS=64 -D_FILE_OFFSET_BITS=64` for every C file of the build, glibc 2.34 or newer), so dates past 2038 and files over 2 GiB work; musl's already are.
- **Lockdown:** seccomp checks `AUDIT_ARCH_ARM` and refuses ARM32's own numbers for the same calls. Landlock is unchanged, since its calls are the same on every architecture.
- **Panics unwind** through ARM's own unwinding tables (`.ARM.exidx`), whose personality and forced unwind libgcc and zig's libunwind provide under the same names.
- **`extern struct` by value** follows AAPCS (VFP variant): homogeneous float aggregates of up to 4 in VFP registers, other structs of up to 4 bytes in `r0`, larger ones by memory, as clang lowers them.
- **`run` and `test`** start these builds under `qemu-arm` (glibc's with `QEMU_LD_PREFIX=/usr/arm-linux-gnueabihf`, as ARM64's).
- **CI** runs `tests/arm32.rs` and the whole program suite for ARMv7 under `qemu-arm` (GitHub's ARM64 runners can't run 32-bit code). The suite's known failures go in `tests/arm32/known.txt`, each with its reason.

### Must NOT Do

- **No ARMv6 or soft float.** The Pi Zero and Pi 1 are left out.
- **No 32-bit Android** (decision 229 stands for Android).
- **No lughac itself on ARM32:** no download, since it builds programs only.
- **No change for 64-bit targets:** their objects are byte-for-byte the same, and a test checks it.
- **No WebAssembly** here (PRP-312).
- **No new crate.** inkwell's `target-arm` feature is turned on, which is the same crate.

## DESIGN

- **`Target::pointer_bytes()`:** 8, or 4 for the ARM32 pair (and wasm32 later). Codegen asks the target data layout (`get_pointer_byte_size`) wherever it builds a type, and `byte_size` takes it as an argument, so no `8` stands for a pointer anywhere. Found with grep, each reviewed: `const_int(8`, `* 8`, `size_of`, and "8 bytes" in comments.
- **Stacks:** a 32-bit address space starts at the smallest stack the runtime gives, 1 MiB (the stack check keeps 256 KiB in reserve, so 768 KiB is left for Lugha code), about 2 500 at once. The suite's cases holding 10 000 and 100 000 tasks at once, and its three deepest recursions, are on `tests/arm32/known.txt`.
- **The allocator's region** is reserved from 1 GiB down to 64 MiB on 32-bit (64 GiB to 1 GiB on 64-bit): the 64-bit sizes don't fit `size_t` there.
- **The main thread's stack** is read from `/proc/self/maps` (its top) and the stack limit, on every Linux: musl's `pthread_getattr_np` probes a page at a time, which under qemu-arm crossed a gigabyte and took 20 s per program.
- **Lockdown is security-sensitive (user review).** It's the same filter, with the architecture constant and ARM32's numbers: `socket`, `socketpair`, `execve`, `execveat`, `fork`, `vfork`, `clone`, `clone3` and `io_uring_*` all exist as direct calls on ARM EABI, with no `socketcall` in the new ABI. A kernel built to run old-ABI programs numbers their calls as the new ABI's, under the same architecture, so the filter sees them too; the one it adds, `socketcall` (102), is refused without `Net`. Lockdown can't be tested under qemu (it never applies there); checking it on a Raspberry Pi is in TODO.
- **Codegen:** `Arch::Arm`, AAPCS VFP struct passing in `c_abi_arm32.rs` (`c_abi_arm.rs` stays AAPCS64's), and the personality `__gcc_personality_v0` (libgcc's EHABI variant).
- **No new diagnostics.** Unsupported flags reuse the existing CLI errors.

## TESTS

- [ ] `src/codegen/targets.rs`: both triples, their zig names, and pointer sizes 4 and 8.
- [ ] Codegen units:
  - layouts of a struct, an enum, a closure environment and an array of pointers at 4 and 8 bytes;
  - AAPCS32 struct classification (a homogeneous float aggregate of up to 4, small ints, memory);
  - a 64-bit target's IR for a sample program is unchanged.
- [ ] `tests/arm32.rs` (new, like `tests/arm.rs`; skips without zig, qemu-arm or `libc6-armhf-cross`, fails with `LUGHA_CROSS_TESTS=required`):
  - hello, glibc and musl;
  - tasks and channels on several workers;
  - a panic unwinding through `defer`s;
  - an `extern struct` round trip with C;
  - a date past 2038 (glibc and musl; a 2 GiB file is too slow under qemu);
  - `run` and `test` under qemu-arm.
  - Lockdown isn't tested: it never applies under qemu.
- [ ] The suite: `LUGHA_SUITE_TARGET=armv7-unknown-linux-gnueabihf`, run under qemu-arm, matches `tests/arm32/known.txt`.
- [ ] Native targets unchanged: `cargo test --lib`, `--test programs`, `--test spec`, `--test arm`, `--test musl`.

## ACCEPTANCE

- [ ] The objective's commands work on Linux.
- [ ] CI's ARM32 job passes the suite under qemu-arm.
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Documentation updated:
  - the spec (§8 targets, §11 row);
  - the Draft's Part 9 (a step for ARM32 before WebAssembly);
  - decision 232; decision 229's "Not now" amended;
  - README's targets, CHANGELOG, TODO and CLAUDE.md (Targets, the tests' needs: `qemu-arm` and `libc6-armhf-cross`).

## DECIDED HERE (for review)

1. **ARM32 proves 4-byte pointers before wasm32.** This is the user's choice (2026-12-01): the whole suite, tasks included, runs at 4 bytes, which wasm32's exported calls can't show.
2. **ARMv7-A with NEON, hard float, glibc 2.34+ and musl** (NEON because zig's baseline, which the runtime is compiled for, has it):
   - Debian's armhf and Raspberry Pi OS 32-bit on a Pi 2 or newer;
   - both C libraries, as ARM64 has;
   - ARMv6 (Pi Zero and Pi 1) would need soft-float helpers and an older atomics path, for the fewest machines.
3. **64-bit time and file offsets on glibc.** A program's dates and file sizes shouldn't depend on the target.
4. **1 MiB task stacks on a 32-bit address space** (changed while building: 256 KiB would leave nothing past the stack check's 256 KiB reserve). 8 MiB stacks would allow only about 380 tasks; 1 MiB allows about 2 500. Deep recursion overflows sooner here, and the panic says so, as on any target.
5. **The object header stays 16 bytes,** so only pointers change size and the runtime's counting code is untouched.
6. **No lughac download for ARM32.** Programs are built there from another machine.
7. **Decision 232:** 32-bit ARM Linux, and 4-byte pointers, ahead of WebAssembly. PRP-312 becomes decision 234 and depends on this.
8. **Found while building, for review:** C's `size_t` and `long` are 4 bytes here, so a binding that declares them `i64` (the suite's `strlen` case) is wrong on 32-bit. That needs a language answer, recorded as open decision 233; this PRP changes no language.
