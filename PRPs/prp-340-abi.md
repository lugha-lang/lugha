## FEATURE: `lughac api` records the C ABI: each export's C signature and each C struct's layout on every target, with the verdict

## OBJECTIVE

`lugha.api` records what Lugha code compiles against. A library built with `lughac build --shared` has a second kind of user: C (and Rust, Python, Swift…) code compiled against its header. That code breaks differently. A changed field type the C compiler would catch on recompile, but a binary built against the old header just reads the wrong bytes. And the break can be on one target only: `c_size` is 8 bytes on x86-64 and 4 on 32-bit ARM, `c_long` 4 on Windows. lughac knows every target's layout without building anything, so `lughac api` writes them down beside the Lugha API, and `--check` says what changed, where.

```lugha
// src/lib.la of package `spans`, built with `lughac build --shared`
public extern struct Span { public start: c_size, public end: c_size }

extern fun span_len(s: Span): c_size { s.end - s.start }
```

```
$ lughac api --write && tail -n +4 lugha.api
module spans
  struct Span { start: i64, end: i64 }

abi c
  targets aarch64-apple-darwin aarch64-linux-android aarch64-pc-windows-gnu aarch64-unknown-linux-gnu aarch64-unknown-linux-musl armv7-linux-androideabi armv7-unknown-linux-gnueabihf armv7-unknown-linux-musleabihf wasm32-unknown-unknown x86_64-linux-android x86_64-pc-windows-gnu x86_64-unknown-linux-gnu x86_64-unknown-linux-musl
  export size_t span_len(Span)
  struct Span { size_t start; size_t end; }
  layout Span: 16 bytes, align 8; start at 0, end at 8
  layout Span on armv7-linux-androideabi, armv7-unknown-linux-gnueabihf, armv7-unknown-linux-musleabihf, wasm32-unknown-unknown: 8 bytes, align 4; start at 0, end at 4
```

The module's line shows `c_size` as Lugha code sees it, `i64`; only the `abi c` section knows it is `size_t`, 8 bytes on some targets and 4 on others. Someone changes `end` to `u64`:

```
$ lughac api --check
lugha.api is out of date: the public API changed
  breaking  spans.Span's field `end: i64` is now `end: u64`: code that uses it may no longer compile
  breaking  C: struct Span's field `size_t end` is now `uint64_t end`: C built against the old header reads it wrongly
  breaking  C: Span grew from 8 to 16 bytes (align 4 to 8) on armv7-linux-androideabi, armv7-unknown-linux-gnueabihf, armv7-unknown-linux-musleabihf, wasm32-unknown-unknown: C built against the old header passes and reads it wrongly there
verdict: breaking; spans 1.0.0 needs version 2.0.0
run `lughac api --write` to accept the change
```

## CONTEXT

- Read first: `PRPs/prp-339-api.md` (the file, its format and verdict rules, which this extends), the spec's section 8 ("C interop": the type table, extern structs and unions, C's own integer types, "Passing structs", functions C calls by name) and section 9 (`build --shared`, its header).
- Builds on: `src/check/api/` and `src/driver/api.rs`, `api_diff.rs` (`lughac api`); `src/driver/c_header.rs` (what the header declares: exports, the extern structs they reach, handles; C's type names); `src/codegen/structs.rs` (`layout`, the one source of sizes, used by every C calling convention) and `src/codegen/c_ints.rs` (C's integer widths settled per target); `src/codegen/targets.rs` (`Target`, every triple).
- Creates `src/driver/api_abi.rs` (the `abi c` section: the header's declarations without parameter names, layouts per target, grouped; reading it back and comparing it, target by target) with `api_abi_tests.rs`, `tests/api_abi.rs`, `Target::ALL`, and a small public entry in codegen giving a C struct's size, alignment and field offsets on a target (`src/codegen/c_layout.rs`), so the driver never repeats a layout rule. Changes `src/driver/c_header.rs` (its type and declaration helpers shared, its output unchanged), `src/driver/api.rs` (render the section), `src/driver/api_diff.rs` (read and compare it), `tests/api.rs`.
- Spec: section 9's `lughac api` row (the section and its rules), a §11 row, "Changes since v16". A tooling change; no language rule changes.
- Decisions: none open applies. The research plan (`docs/research/compiler-tooling/`, tool 1) asks for API and ABI snapshots "with a verdict per door and per target, computed without a build per target".

## REQUIREMENTS

### Must Do

- When the package's modules have functions C calls by name (`extern fun … { … }`), `lugha.api` gains, after the modules, a section `abi c` with:
  - `targets T1 T2 …`: every target lughac builds for, sorted, as the layouts below were computed for;
  - `export R name(T1, T2, …)` for each export, as the header declares it (its C symbol, C's type names, `LughaBytes`/`LughaHeld`/`LughaScope` as the header writes them, `(void)` for none), without parameter names; capabilities the runtime gives are left out, as in the header;
  - `handle Name` for each `extern type` an export or a struct reaches (C's `typedef struct Name Name;`);
  - `struct Name { C fields; }` as the header defines each extern struct the exports reach, field names kept (C code names them). (A union never crosses to C by value, nor does a struct holding one, so no export reaches one; `codegen::c_layout` lays unions out all the same, for a later door.)
  - `layout Name: S bytes, align A; f at O, g at O, …` for each of those structs and unions on each target, computed by lughac's own layout rules with C's integer widths settled for that target. Targets with the same layout share a line: the most common layout's line names no targets (it holds for every target the section's `targets` line lists and no other `layout` line of the struct names), every other line says `on T1, T2, …`.
- Lines in the section are sorted by kind then name, as module lines are. A package without exports has no `abi c` section.
- `--check` compares the section as it compares modules, and its changes count toward the same verdict:
  - **breaking:** an export removed, or its result or a parameter's C type changed, or a parameter added or removed; a handle removed; a struct's or union's C definition changed (a field added, removed, renamed, retyped or moved); a layout changed on a target both files list (size, alignment or a field's offset), reported once per change with the targets it changed on;
  - **minor:** an export, handle or struct added;
  - a target in only one of the files (lughac learned a new one, or dropped one) is no change.
- Each change line begins `C:` and says, for a breaking one, what C built against the old header meets.
- Nothing is compiled, linked or run: layouts come from the same function codegen lays structs out with.

### Must NOT Do

- No Kotlin/Java (JNI) door and no wasm-specific door: wasm32 appears only as one more target of the C door. Each later door is its own section and PRP.
- No `_Static_assert`s in the generated header (the plan's "layout assertions", its own PRP), no check against a real C compiler here.
- No calling-convention lines (which registers a struct travels in): a C compiler derives them from the same declaration and layout, so they add nothing a dependent's build can break on.
- No change to the header lughac writes, to building, or to any diagnostic. No new crate.

## DESIGN

- **One source of layouts.** `codegen::c_layout` (new, public) wraps `structs::layout` and `c_ints::settled_structs` for one struct on one `Target`, adding each field's offset as `layout` already computes it. The driver calls it once per target per struct. Codegen's own layout code is untouched.
- **One source of C declarations.** `c_header.rs`'s `c_type`, struct and prototype helpers take a flag to leave parameter names out; the header's output stays byte for byte the same (its tests unchanged).
- **What the section covers** is what the header would declare for this package's modules: exports, then the extern structs, unions and handles they reach, transitively.
- **Reading and comparing.** The section parses into the same `(section, key) → line` map as modules (`abi c` as the module name); `layout` lines are expanded to one entry per target before comparing, so a regrouping is never a change, and changes are regrouped by target set for the report.
- **Size.** `api_abi.rs` and its tests each well under 500 lines; `api_diff.rs` (349 lines) gains only the per-target expansion, or the layout comparison moves into `api_abi.rs` if it would pass 500.
- **Security.** Reads source only; no C compiler, `pkg-config` or `[link]` input is touched (`src/link/` unchanged). No `unsafe`, no new dependency.

### Calls made for review (my judgement; say if any should change)

1. **The C door only, every target in it.** wasm32 exports are the same C functions laid out for wasm32; JNI glue is Kotlin's own door, later.
2. **Layouts from lughac's rules, not a C compiler.** That is what the compiled library actually uses; if it ever disagreed with C, the header assertions PRP is where that gets caught, not here.
3. **Most common layout unqualified, the rest by target.** Usually one line per struct; the targets that differ are named exactly, by triple.
4. **Field names in, parameter names out.** C code writes `s.end`, so renaming a field breaks a C build; a parameter's name never does.
5. **A field moving is breaking even when sizes match,** since its offset changes for C code built earlier.
6. **New or dropped targets aren't changes.** Otherwise upgrading lughac would fail every package's `--check`. The `targets` line still changes the file, so `--check` fails with "its version or layout changed" and `verdict: none` until rewritten.
7. **ABI and API share one verdict and one version.** A package has one version; a C-only break needs a major as much as a Lugha one.
8. **The header's helper types (`LughaBytes`, `LughaHeld`, `LughaScope`) aren't recorded as items:** they come from lughac, not the package; their names in export lines are enough.

## TESTS

- [x] `src/driver/api_abi.rs` tests (grouping, reading back, comparing) and `tests/api_abi.rs` (what `lughac api` prints): an export's line (C names, no parameter names, capabilities left out, bytes as `LughaBytes`, `(void)`); a struct's definition and layout lines (a union's layout in `codegen::c_layout`'s tests); `c_size` and `c_long` fields giving the per-target groups (64-bit, Windows' 4-byte `long`, 32-bit); a handle; what no export reaches left out; grouping and its expansion round-trip.
- [x] `tests/api_abi.rs`: the OBJECTIVE's package's section exactly; `--check` silent after `--write`; each breaking change (an export removed, a parameter's type, a field retyped, a field moved, a layout changing on 32-bit targets only, named by triple) and minor one (an export added) with its line and verdict; a package without exports has no section; a `targets` line naming a target lughac doesn't know is no change but fails `--check` with `verdict: none`.
- [x] `src/driver/c_header.rs`' tests and `tests/c_header.rs` (if present) unchanged and passing.

## ACCEPTANCE

- [x] The OBJECTIVE's commands print what it shows.
- [ ] `cargo test --lib driver::api_abi`, `cargo test --lib codegen::c_layout`, `cargo test --test api` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [x] Every `pub` item documented; spec section 9's `lughac api` row, §11 row, "Changes since v16"; CHANGELOG under Unreleased; the skill's `tools/lughac.md` and `milestone`.
