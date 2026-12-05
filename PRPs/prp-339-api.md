## FEATURE: `lughac api`: a package's public API as a snapshot file, checked in CI, with a breaking-change verdict

## OBJECTIVE

A library's dependents compile against its `public` items. Today nothing records them, so a release can remove a function, add an enum variant (breaking every exhaustive `match`) or change a signature, and the author finds out from a dependent's broken build. `lughac api` writes the public API to a plain-text file committed beside `lugha.toml`; CI compares it with the code and fails when they differ, and the difference comes with a verdict (breaking, minor or none) and the version it needs. Reviewers see API changes as an ordinary diff of that file.

```
geo/
  lugha.toml        [package] name = "geo", version = "1.2.0", source = "src"
  src/lib.la        public fun area(w: i64, h: i64): i64 = w * h;
                    public enum Shape { Circle(f64), Square(f64) }
                    public struct Point { public x: f64, public y: f64 }
                    fun helper(): i64 = 1;
```

```
$ lughac api --write
wrote lugha.api: the public API of geo 1.2.0

$ cat lugha.api
lugha-api 1
package geo 1.2.0

module geo
  enum Shape { Circle(f64), Square(f64) }
  fun area(i64, i64): i64
  struct Point { x: f64, y: f64 }
```

Someone adds `Triangle(f64)` to `Shape`:

```
$ lughac api --check
lugha.api is out of date: the public API changed
  breaking  geo.Shape gained variant Triangle(f64): an exhaustive `match` on it no longer compiles
verdict: breaking; geo 1.2.0 needs version 2.0.0
run `lughac api --write` to accept the change
$ echo $?
1
```

## CONTEXT

- Read first: `docs/decisions/visibility.md` (which deferred `lughac api-diff`: "report when a release removes or narrows a `pub` item"), the spec's visibility rules (section 6, "Visibility": `private`, package, `public`; fields no more visible than their struct; variants share their enum's; E0318), packages and manifests (section 5: `[package] name`, `version`, `source`, the entry `lib.la`, a package's file as its module), re-exports (`public import`).
- Builds on `lughac facts` (PRP-338): `src/check/modules/entries.rs` (`sound`, a check entry returning something besides `Checked`), `src/driver/pipeline.rs` (`add_prelude`, `check_failure`, `loaded_all`, which `lughac test` uses to load several files of one package as its modules).
- Creates `src/check/api/` (collecting the API from the checker; tests beside it), `src/driver/api.rs` (finding the package, the file, `--write`, `--check`), `src/driver/api_diff.rs` and `api_diff_tests.rs` (the comparison and verdict), `tests/api.rs`; changes `src/check/modules/entries.rs` and `mod.rs` (the entry), `src/driver/cli.rs`, `src/driver/mod.rs`.
- Spec: section 9's command table and a description of `lugha.api` and the verdict rules; a §11 row; "Changes since v16". Not in the v18 Draft: a tooling command, as `lughac facts`, changing no language rule.
- Decisions: none open applies. The plan is `docs/research/compiler-tooling/` (tool 1, "now"). The C ABI half (exports' layouts on every target) is the next PRP, on this file format.

## REQUIREMENTS

### Must Do

- `lughac api [PATH] [--write | --check] [--offline] [--diagnostics=human|json]`. `PATH` is a package's folder or its `lugha.toml` (default: the current folder); its manifest must declare `[package] name` (else exit 2: "`lughac api` needs a package: a `lugha.toml` with `[package] name`").
- Load every `.la` file under the package's `source` folder (its folder without one) that doesn't declare `fun main`, as that package's modules, and check them as `lughac test` checks a package folder. Errors: printed, exit 1, nothing written.
- The API is every `public` item of those modules, and of each `public` struct the `public` fields, and of each `public` type the `public` methods and associated functions:
  - `fun name<T: Bound>(types…): ret` (parameter names left out: renaming one breaks nobody);
  - `extern fun …` and `extern type Name`;
  - `struct Name<T> { field: type, … }`, with `..` last when it has fields that aren't `public` (then nobody outside can write its literal);
  - `enum Name<T> { Variant(payloads), … }`;
  - `interface Name: Ancestors { fun item(self, types…): ret; … }`, an item with a default marked `default`;
  - `const NAME: type`;
  - `method Type.name(self, types…): ret`, `mut self` as written, and associated functions as `fun Type.name(…)`;
  - `impl Interface for Type` for each block where both are `public`;
  - `public import` re-exports, as `re-export X from a.b` (`re-export X as Y from a.b`, `re-export * from a.b`) and `re-export module a.b as v`.
  Types print as the checker prints them, always with the declaring module's path (`mathx.vec.Vec2`, `geo.Point` inside `geo` too), so an import's spelling never changes the file. A `with Eq` on a `public` type is its `impl Eq for T` line.
- `lughac api` prints the snapshot; `--write` writes it to `lugha.api` beside the manifest (through a temporary file and a rename) and says so; `--check` compares it with `lugha.api`: equal is exit 0 and silent; different, or no `lugha.api` yet, is exit 1 with the changes, the verdict and the command to accept them.
- The file: a first line `lugha-api 1`, then `package NAME VERSION` (the manifest's version, `0.0.0` when it declares none), then each module (`module geo.util`) in path order, its lines sorted by kind then name, one item per line, two spaces of indent, ending in a newline. Nothing in it depends on the machine, the order files were read in or the time.
- The verdict, item by item against the file's lines:
  - **breaking:** an item removed; a signature, field type, payload, bound or `mut self` changed; a variant added to or removed from an enum; a field added to a struct with no `..` (its literals no longer compile); a `public` field removed; an interface item added without a default, or removed; an `impl I for T` removed; a re-export removed;
  - **minor:** an item, method, `impl` or re-export added; a field added to a struct with `..`; an interface item added with a default;
  - **none:** the files are equal.
  The verdict is the worst change. The version it needs, from the file's version: breaking → the next major (`1.2.0` → `2.0.0`), or the next minor below 1.0 (`0.3.1` → `0.4.0`); minor → the next minor (`1.2.0` → `1.3.0`), or the next patch below 1.0. When the manifest's version already reaches it, `--check` says so.
- Each change line says what changed and, for breaking ones, what breaks for a dependent, in words.

### Must NOT Do

- No C ABI or export layouts (the next PRP), no wasm or JNI.
- No constant values, doc comments, parameter names, `private` or package-visible items in the file.
- `--write` never refuses: the version the verdict needs is reported, never enforced (enforcing at a release is a later choice).
- No change to checking, building, `lughac test` or any diagnostic.
- No new crate.

## DESIGN

- **Where it lives.** `src/check/api/mod.rs` builds `Api` (modules, each with sorted `ApiItem { kind, name, line }`) from the checker after a clean check of the package's modules, through a new entry `check_api(units, package)` beside `check_facts`, reusing `sound`; the package's modules are the units whose path starts with its name. The line text is made there, from the checker's types (signatures, struct and enum tables, interfaces, methods, visibility as registered). `src/driver/api.rs` finds the package, loads its files as `lughac test` loads a folder's, renders, writes and reads the old file back; `src/driver/api_diff.rs` (tests in `api_diff_tests.rs`) parses a `lugha.api`, compares line by line by item key (kind and qualified name, or the whole line for an `impl` or re-export), classifies each change and computes the version it needs.
- **Reading the old file** is input: a first line other than `lugha-api 1` is exit 2 ("`lugha.api` was written by a newer lughac, or isn't one"); unknown or malformed lines are compared as text, so a hand edit shows as a change, never a crash.
- **Writing:** `lugha.api.new` beside it, then a rename, as `lughac skill --install` does; never through a link (an existing `lugha.api` that is a link is exit 2).
- **Security.** Reads the package's files and writes one file in its folder; packages load as `check` loads them (`--offline` runs no `git`); starts nothing. No `unsafe`, no new dependency.

### Calls made for review (my judgement; say if any should change)

1. **One file per package, `lugha.api`, beside `lugha.toml`,** plain text, sorted: reviewable in any diff, and the C ABI joins it later as its own sections.
2. **Parameter names out, types canonical.** Renames and import spellings never churn the file.
3. **Adding a variant is breaking.** Lugha has no non-exhaustive enums, so every exhaustive `match` on it stops compiling.
4. **Adding a field to an all-`public` struct is breaking** (its literals need every field); to a struct with `..`, minor.
5. **The verdict needs a version, it doesn't enforce one.** Elm refuses to publish a wrong bump; Lugha has no publish step yet, so the report is the gate CI shows.
6. **`--check` is exit 1 when the API changed,** as `lughac fmt --check` is when a file would change.
7. **Below 1.0, one step down** (breaking → minor, minor → patch), as Lugha's version requirements read `0.x` (a `"0.3"` requirement accepts 0.3.x only).
8. **Constants by type only.** A changed value can break a dependent's meaning, not its build; recording values would churn the file for every tuning. Revisit with the semantic-review items.

## TESTS

- [x] `src/check/api/tests.rs`: each kind of item prints as specified (a generic function with a bound, a struct with and without `..`, an enum with payloads, an interface with a default item, a constant, methods with `self` and `mut self`, an associated function, `impl I for T`, re-exports); `private` and package items left out; a `public` struct's non-`public` fields left out and `..` added; types from another module printed with its path.
- [x] `tests/api.rs`: the OBJECTIVE package's `lughac api` output exactly; `--write` creates `lugha.api` and `--check` is then exit 0 and silent; each breaking change of the list and each minor one gives its line and verdict; the needed version for 1.x and 0.x; no `lugha.api` is exit 1; a folder without `[package] name` is exit 2; a package with an error is exit 1 and writes nothing; a `lugha.api` from a newer format is exit 2; a `lugha.api` that is a link is exit 2.

## ACCEPTANCE

- [x] The OBJECTIVE's commands print what it shows.
- [ ] `cargo test --lib check::api`, `cargo test --test api` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [x] Every `pub` item documented; spec section 9 (command table, `lugha.api`, the verdict rules), §11 row, "Changes since v16"; CHANGELOG under Unreleased; the skill's `tools/lughac.md` and `milestone`; CLAUDE.md's COMMANDS.
