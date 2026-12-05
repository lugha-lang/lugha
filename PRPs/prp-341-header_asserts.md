## FEATURE: the header `build --shared` writes asserts each struct's layout and C's integer widths, so C compiled with the wrong header fails to build

## OBJECTIVE

A shared library's header is right for the target it was built for. Used with another target's library, or by a C compiler that lays a struct out differently, it still compiles and the program reads the wrong bytes at run time. `lughac api` (milestone 324) records the layouts; the header now states them too, as static assertions C checks at compile time, so a mismatch is a compile error naming the target.

```lugha
public extern struct Span { public start: c_size, public end: c_size }
extern fun span_len(s: Span): c_size { s.end - s.start }
```

`lughac build --shared lib.la` on x86-64 Linux writes, after the struct's definition:

```c
LUGHA_LAYOUT(sizeof(Span) == 16 && LUGHA_ALIGNOF(Span) == 8, "Span");
LUGHA_LAYOUT(offsetof(Span, start) == 0, "Span.start");
LUGHA_LAYOUT(offsetof(Span, end) == 8, "Span.end");
LUGHA_LAYOUT(sizeof(size_t) == 8, "size_t");
```

C built with that header for 32-bit ARM stops at the first assertion, `size_t`'s, which follows the includes (zig's clang):

```
./lib.h:19:14: error: static assertion failed due to requirement 'sizeof(unsigned int) == 8': lib.h was written for x86_64-unknown-linux-gnu: size_t is laid out differently here
```

## CONTEXT

- Read first: `src/driver/c_header.rs` (the header; `declared`, shared with `lughac api`), `src/driver/linking.rs` (where the header is written, knowing the target), `src/codegen/c_layout.rs` (`c_layout`: size, alignment, offsets on a target, from codegen's own layout rules), the spec's section 8 (extern structs, C's own integer types, "Passing structs") and section 9's `build --shared` (the header).
- Creates `src/driver/c_header_asserts.rs` (the macros and assertions as text) and its tests. Changes `src/driver/c_header.rs` (where they go; `header` takes the target and the checker's struct tables), `src/driver/linking.rs` (passes them), `tests/exports.rs` (C compiled against the header still builds and runs, so this machine's C compiler agrees with lughac's layouts), `tests/c_sized.rs` (with zig: the same on 32-bit ARM and Windows, and a header from one target refused by another's compiler).
- Spec: section 8's header paragraph, section 9's `build --shared` row; a §11 row; "Changes since v16". No language rule changes.
- Decisions: none open applies. The research plan (`docs/research/compiler-tooling/`, tool 5, "layout assertions in generated headers").

## REQUIREMENTS

### Must Do

- The header defines, once, before any struct:
  ```c
  #if defined(__cplusplus) && (__cplusplus >= 201103L || (defined(_MSVC_LANG) && _MSVC_LANG >= 201103L))
  #define LUGHA_LAYOUT(ok, what) static_assert(ok, "<stem>.h was written for <triple>: " what " is laid out differently here")
  #define LUGHA_ALIGNOF(t) alignof(t)
  #elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
  #define LUGHA_LAYOUT(ok, what) _Static_assert(ok, "<stem>.h was written for <triple>: " what " is laid out differently here")
  #define LUGHA_ALIGNOF(t) _Alignof(t)
  #else
  #define LUGHA_LAYOUT(ok, what)
  #endif
  ```
  (no assertions for a compiler older than C11 or C++11, which has neither form; MSVC's C++ reports its standard in `_MSVC_LANG`, its `__cplusplus` staying at C++98's unless asked); `#undef`s both at the end.
- After each extern struct's definition: one assertion of its size and alignment, then one per field of its offset, from `c_layout` for the build's target.
- After the includes, one assertion per C integer type the header names (`long`, `unsigned long`, `size_t`, `ptrdiff_t`, `intptr_t`, `uintptr_t`, as `c_long`… are written), of its width on the target: a prototype taking `long` is wrong on another target even with no struct.
- Every target, wasm32 included; the text is otherwise unchanged (same order, same declarations).
- A header with no extern structs and no C integer types gets no assertions and no macros.

### Must NOT Do

- No assertion of handles (C's pointers, opaque), `LughaBytes`, `LughaHeld`, `LughaScope` (lughac's own, the same everywhere they are used).
- No per-target `#if` branches in one header: the header describes the library it sits beside, built for one target.
- No change to `lughac api`, to codegen's layouts or to the JNI door's files.

## DESIGN

- `c_header::header(stem, modules, (target, structs, enums))`: the structs' keys come from `declared` (it now keeps each struct's module path), their layouts from `codegen::c_layout`; C's integer types from the fields and prototypes as already written.
- The message names the file and the target by triple, and the struct or field, so the C programmer knows which header is wrong.
- **Size.** `c_header.rs` is 325 lines; the assertions add about 60. If it would pass 500, they move to `src/driver/c_header_asserts.rs`.
- **Security.** Writes the same one file as today; nothing new runs. No `unsafe`, no new dependency.

### Calls made for review (my judgement; say if any should change)

1. **Size and alignment in one assertion, each offset in its own:** the error names the field that moved.
2. **No assertions before C11/C++11** instead of tricks (negative array sizes): such compilers are rare, and a header that fails to parse on them would be worse.
3. **C integer widths asserted only when the header names them,** so most headers change only by their structs' lines.
4. **The message names the target by triple,** as `lughac api` does.
5. **Exercised by tests that already compile C against headers** on every CI runner (Linux, Mac, Windows, ARM), so lughac's layouts are checked against each real C compiler, not only against themselves.

## TESTS

- [x] `src/driver/c_header_asserts_tests.rs`: the macros and the assertions for a struct with `c_size` fields on x86-64 Linux and on 32-bit ARM; `long`'s width on Windows; a header with neither has no macros.
- [x] `tests/exports.rs`: its C hosts still compile and run against headers with assertions (structs by value included), with `cc`. `tests/c_sized.rs`: a header compiled as C++11 and C++98 when `c++` is there (`tests/exports.rs` was at its size limit).
- [x] `tests/c_sized.rs` (zig): headers built for 32-bit ARM, Windows and x86-64 Linux (glibc: musl has no shared libraries) compile with zig's C compiler for their own target and fail on another with the message naming the target they were written for.

## ACCEPTANCE

- [x] The OBJECTIVE's header lines and error, as shown.
- [ ] `cargo test --lib driver::c_header_asserts`, `cargo test --test exports`, `cargo test --test c_sized` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [x] Spec sections 8 and 9, §11 row, "Changes since v16"; CHANGELOG under Unreleased; the skill's page on C exports (what the assertions mean when one fails) and `milestone`.
