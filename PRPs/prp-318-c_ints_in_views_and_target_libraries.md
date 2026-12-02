## FEATURE: Bindings that work on 32-bit Android: views of C's integer types (`View<c_size>`), and a folder of C libraries for each target (`LUGHA_LIBS_<TARGET>`); a milestone of v18

**Status:** built 2026-12-02 (milestone 302, decision 237); approved 2026-12-02. Asked for by the user (2026-12-02), after Rapidkoi ran lugha-wasmtime on a 32-bit Android phone and hit both.

## OBJECTIVE
**1. A view holds C's own integer types.** Reading a `size_t` C keeps in memory, at C's width on each target:

```lugha
extern fun wasm_functype_params(f: wasm_functype_t): CPtr; // a `const wasm_valtype_vec_t *`

fun count(vec: CPtr): i64 = vec.view(1, fun(v: View<c_size>): i64 = v[0]);
```

`v[0]` is an `i64`, read from 4 bytes on 32-bit ARM and 8 on 64-bit targets. Today `View<c_size>` is E0488, and `View<u64>` reads 8 bytes everywhere, wrong where C's `size_t` is 4.

**2. A build for another platform finds a package's C libraries.** lugha-wasmtime's manifest says `[link] libs = ["wasmtime"]`; building for Android, the `libwasmtime.so` built for Android lives in a folder of its own:

```sh
LUGHA_LIBS_ARMV7_LINUX_ANDROIDEABI=/home/me/wasmtime/armv7 \
  lughac build --target armv7-linux-androideabi --shared --jni app.rapidkoi.core.Core lib.la
```

Today that's E0331 ("unable to find library -lwasmtime"): the NDK's linker searches only Android's own libraries, and no setting names another folder for one target.

## CONTEXT
- **Read first:** the spec's section 8, "Views" (milestone 220) and "C's own integer types" (milestone 298); section 6's `[link]` table (milestone 87); section 9's builds for another platform (milestone 247) and Android (milestones 285, 299); `src/check/c_ints.rs` (E0488), the view checks (E0409, `src/check/errors/views.rs`), `src/codegen/views.rs`, `src/codegen/c_ints.rs`; `src/link/inputs.rs` (`-L`, `-l`), `src/link/openssl.rs` (`LUGHA_OPENSSL_<TARGET>`, the pattern this follows), `src/link/ndk.rs`.
- **Changes:** the checker's rule for where C's integer types may be written, view codegen (element size per target; widen on read, narrow on write), the link plan (one more `-L` source), the spec, two error pages, the CHANGELOG, the skill's C-interop page.
- **Decisions:** milestone 298 (decision 233) made C's integer types and left "arrays and views of these types" for later: this is that later, for views only. No open decision applies.
- **Found by:** Rapidkoi's spike (2026-12-02): lugha-wasmtime cross-built against wasmtime's C API for `armv7-linux-androideabi` ran a guest on a phone only after reading a `size_t` as `View<u32>` by hand, and linking through `LUGHA_CC` with an extra `-L`.

## REQUIREMENTS

### Must Do
**Views of C's integer types**
- `c_long`, `c_ulong`, `c_size`, `c_ssize`, `c_intptr` and `c_uintptr` may be a `View`'s or `MutView`'s element type, wherever a view may be written (the function given to `p.view`, a callback's parameter), and as a field of an extern struct a view holds (already allowed).
- Elements are C's width on the target (`Target::c_long_bytes`, the pointer width), and Lugha sees them as milestone 298 says: `i64`, or `u64` for `c_ulong` and `c_uintptr`. `v[i]` widens (sign- or zero-extends); `v[i] = x` on a `MutView` narrows, panicking when `x` doesn't fit, as an argument does; `to_array()` gives `i64[]` (`u64[]`); `copy_from` narrows each.
- `v.len` and slicing count elements, as for any view.
- Anywhere else, these types stay E0488; its page lists views.

**A callback's view count at C's width** (added 2026-12-02, approved: found while building)
- A callback's `View`/`MutView`/array parameter is C's `(T *, size_t)`; the count was declared `u64`, so on a 32-bit target the callback read its length (and every parameter after it) from the wrong registers. It is C's `size_t` on the target, widened to the `i64` Lugha counts in.

**A folder of C libraries for a target**
- When building for a target other than the machine lughac runs on, `LUGHA_LIBS_<TARGET>` (the triple in capitals, `-` as `_`, as `LUGHA_OPENSSL_<TARGET>`) names folders, separated by `:`, searched for every `[link] libs` library: each becomes a `-L` after the manifests' `paths`.
- Each must be an absolute path to a folder: otherwise E0340, naming the variable and the path, before anything is built.
- For the machine lughac runs on, the variable for its own triple is read too, so one setting works for `run` and `test` there; nothing else changes for native builds.
- `lughac build -v`/the link error (E0331) mention the variable when a library isn't found for a foreign target.

### Must NOT Do
- **Arrays of C's integer types** (`c_size[]`), or C's integer types in Lugha code outside views: Lugha keeps its fixed sizes; a view is C's memory, so it has C's widths.
- **Library paths in the manifest per target** (`[link.<target>]`): where a library was built for another platform is the machine's, not the package's.
- **Packaging libraries** (copying `libwasmtime.so` into an APK): the app's build does that.
- **Change native builds' search order** beyond the one variable.

## DESIGN
- **Checker:** `Type::CInt` becomes a valid view element (the E0409 rule's integer case), and the check that reports E0488 lets the type through inside `View<…>`/`MutView<…>`. The written view type keeps `CInt`, so codegen sees the width; the element's Lugha type (`v[i]`) is `c_ints::lugha_view`.
- **Codegen:** `element_size` for `CInt` is the target's width; `load_element` and the store through `view_assign`/`copy_from` reuse `c_int_in`/`c_int_out` (milestone 298's widen and checked narrow).
- **Link:** `src/link/target_libs.rs` (new): reads and checks the variable, returns its folders; `inputs.rs` appends them as `-L`. Parsing is a split on `:`; empty parts are refused (E0340), since an empty part reads as "the current folder" to some linkers.
- **Diagnostics:** E0340 "`LUGHA_LIBS_<TARGET>` names `<path>`, which isn't an absolute path to a folder"; page `docs/errors/E0340.md`. E0488's page gains views.
- **Security:** the variable only adds library search folders for the build, which `[link] paths` already does; nothing runs from them. No new dependency.
- **Decisions made in discovery (mine, for review):**
  1. **An environment variable per target,** not a manifest key: the folder is where this machine built the library, as with OpenSSL's `LUGHA_OPENSSL_<TARGET>`. A build script (Rapidkoi's Gradle task) sets it.
  2. **`:`-separated folders,** as `PATH` and `LIBRARY_PATH`, so a program using two C packages (wasmtime and sqlite) names both folders.
  3. **Views only** for C's integer types: a view is the one Lugha value that is C's memory, so it's the one place C's widths belong. Arrays would bring C's widths into Lugha.
  4. **One PRP for both:** each is small, and both are what a binding needs to work on 32-bit Android; the user asked for them together.

## TESTS
- [x] `src/check/c_ints.rs`: `View<c_size>`, `MutView<c_ulong>` in a closure and a callback check; `c_size[]` and a local `c_size` stay E0488.
- [x] `tests/c_sized.rs` (with the C-sized cases, not `tests/c_memory.rs`): a C buffer of `size_t`, `long` and `uintptr_t` read through views gives the numbers; a `MutView<c_long>` written from Lugha reaches C; on 32-bit ARM (`tests/c_sized.rs`'s cross runs, under qemu) the same program reads 4-byte elements; writing a value too big for a 32-bit `long` panics there.
- [x] `tests/c_sized.rs`: a callback taking `View<u32>` and a `u32` after it gets both whole, here and on 32-bit ARM.
- [x] `src/link/target_libs.rs`: the variable's name per triple; folders split; a relative path, a missing folder and an empty part are E0340.
- [x] `tests/android.rs`: a library with `[link] libs = ["x"]` and `LUGHA_LIBS_AARCH64_LINUX_ANDROID` naming a folder with a `libx.so` built by the NDK links; without the variable it's E0331.

## ACCEPTANCE
- [ ] lugha-wasmtime's `vec_size` written as `View<c_size>` runs on a 32-bit Android phone, and the probe builds with `LUGHA_LIBS_ARMV7_LINUX_ANDROIDEABI` and no `LUGHA_CC`.
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] Spec (sections 8 and 9, §11, the change list), E0340 and E0488 pages, CHANGELOG, the skill updated.
