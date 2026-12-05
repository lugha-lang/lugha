## FEATURE: A package's `lib.la` is its only door: other packages import it and the modules it re-exports whole, and nothing else; milestone 328

## OBJECTIVE

Today every `public` item in every module of a package is its API. Anyone can write `import kivuli.styles;` and lean on a module the author meant as plumbing. After this change the author says what is open, in one place:

```
kivuli/src/lib.la                      app/main.la (another package)

public import ui;                      import kivuli;          ✓ the entry
public import testing;                 import kivuli.ui;       ✓ a door
public import styles { Theme };        import kivuli.testing;  ✓ a door
                                       kivuli.Theme            ✓ an item lib.la re-exports
                                       import kivuli.styles;   ✗ E0342
```

```
error[E0342]: `kivuli.styles` is internal to package `kivuli`
 --> app/main.la:3:8
  |
3 | import kivuli.styles;
  |        ^^^^^^^^^^^^^ not one of kivuli's doors
  |
  = help: kivuli's lib.la opens: kivuli, kivuli.ui, kivuli.testing
  = help: to open it, kivuli's lib.la would need `public import styles;`
```

Inside `kivuli` nothing changes: its own modules, and its `test/`, `examples/` and `cmd/` programs, still import any module.

## CONTEXT

- Read first: the spec's section 6, "Package layout" (the entry, the implicit package, programs inside the package) and "Aliases and whole-module re-exports"; `src/modules/mod.rs` (`load`, where programs under the package's manifest take its name), `src/modules/packages.rs` (`resolve`, E0312 and E0320), `src/driver/api.rs` (what `lughac api` lists).
- New: `src/modules/doors.rs` (the check, run once every module is loaded), `docs/errors/E0342.md`, cases in `tests/programs/modules/doors/`.
- Changes: `src/modules/mod.rs` (calls the check), `src/driver/api.rs` and `api_diff.rs` (only doors are API), the fixtures whose packages have no `lib.la` (below), the spec, the skill's modules page, CHANGELOG (Breaking).
- Decisions: 241 (this rule, the user's choice, 2026-12-05). None open.

## REQUIREMENTS

### Must Do

- **A door of package `N`** is `N`'s `lib.la` (reached as `import N;`) and each of `N`'s own modules `lib.la` re-exports whole: `public import m;` or `public import a.b as v;` opens `N.m` and `N.a.b`.
- **From another package**, `import N.x…;` (with or without `{ … }`, `as`, `public`) for a module that isn't a door is E0342 at the import's path. "Another package" means a module whose package, after programs under a manifest take that manifest's name, isn't `N`: the root program with its own manifest, or any other listed package.
- **A package without `lib.la`** has no doors: every `import N.x;` from outside is E0342, with help to give it a `lib.la` (its `source` folder named) holding the `public import` line.
- **Unchanged:** `N`'s own modules, and programs whose manifest is `N`'s (`test/`, `examples/`, `cmd/`, `lughac test` on a package file), import any module of `N`; item visibility (`private`, package, `public`, E0313); named and glob re-exports (`public import styles { Theme };` makes `kivuli.Theme` reachable while `styles` stays internal); `std` and its modules; E0312, E0320 and E0328.
- **One step only:** a module re-exported by a door isn't itself a door. If `ui.la` has `public import widgets;`, `import kivuli.widgets;` needs `public import widgets;` in `lib.la`. This matches the rule that one re-export is followed.
- **The help** names the package's doors, in `lib.la`'s order (at most 8, then "and N more"), and gives the exact line its `lib.la` would need.
- **`lughac api`** lists `lib.la` and the door modules only. `lughac api --check` counts a module leaving the doors as breaking and a new door as minor, as for items.
- **The repository's own packages** follow the rule: each fixture and inline test package imported from outside gets the `lib.la` lines its importers need. No test changes what it checks.

### Must NOT Do

- No new syntax, manifest key or keyword: the doors are written with `public import`, which exists.
- No change to which items are visible, to re-export chains, or to `std`.
- No workspace, no shared lock and no `folder` key for git packages: those are steps 2 and 3, out of scope.
- No change to the user's other repositories. The cost is listed under DESIGN and in decision 241; they are fixed when they move to the new lughac.

## DESIGN

**Calls my judgement settled (for review):**

- **E0342 is a new code**, not E0313. E0313 is about an item's level; this is about which modules are open, and its help is different (the doors, the line to add).
- **The check runs after loading, in `src/modules/doors.rs`,** once every module and every `lib.la` is parsed and programs under a manifest have taken its name. Resolution stays as it is. The modules stage stays the only one that knows packages.
- **A package without `lib.la` is closed, not open.** If a package without `lib.la` stayed open, whether `import N.x;` works would depend on whether a file exists somewhere else, which a reader can't see in the import. This is the strict reading of the user's choice, and it is what costs most (below).
- **A door may be imported by its own path** (`import kivuli.ui;`) as well as through the entry (`kivuli.ui.X`). It is one module either way. Code written today keeps compiling once the door is opened, with no import rewritten.
- **The error points at the import's path,** like E0312, and fires once per import.
- **`lughac api` follows the doors,** because "internal" means callers can't reach it. A public item in an internal module that `lib.la` doesn't re-export isn't API any more.

**Cost.** I scanned the user's repositories for imports this would refuse:

| Repository | Packages without `lib.la` | Modules to open | Imports to rewrite |
|---|---|---|---|
| honeywell | 14 (`ledger`, `core`, `minds`, …) | 95 | none |
| rapidkoi | `core`, `tools` | 62 | none |
| firefly | (glowworm has one) | 2: `array`, `linalg` | none |
| rapidkoi → kivuli | (has one) | `ui`, `testing` | none |

Each is fixed by adding lines to a `lib.la`, never by changing an import. In this repository, the packages in `tests/programs/modules/` (`geo`, `mathx`) and the inline packages in `tests/*.rs` and `src/modules/tests.rs` gain a `lib.la` where something outside imports them.

**Diagnostic:** E0342, "`N.x` is internal to package `N`". The label is "not one of N's doors". The help gives N's doors and the line to add, or, without `lib.la`, "N has no lib.la: add `<source>/lib.la` with `public import x;`". There is a page in `docs/errors/E0342.md`.

**Security.** None of the listed areas is touched. No `git`, `cc` or `ffi` change. Hiding a module isn't a security boundary: C code and `ffi` grants are unchanged.

## TESTS

- [ ] `src/modules/doors.rs` unit tests: a door by its path; the entry; a whole re-export with `as`; a nested module (`public import core.render;`); an internal module is E0342 with the doors in the help; a package without `lib.la`; one-step-only (a door's own re-export isn't a door); a package's own modules and a program under its manifest import anything; `std` untouched.
- [ ] `tests/programs/modules/doors/`: `doors` (entry, a door, an item re-exported by name: prints), `e0342` (an internal module: `.stderr`, exit 1), `no_entry` (a package without `lib.la`: E0342 with the add-a-lib.la help), `inside` (a package's `test/`-style program importing an internal module: runs).
- [ ] `tests/api.rs` (or its area file): an internal module's public items aren't listed; closing a door is breaking; opening one is minor.
- [ ] Existing fixtures and inline packages updated so their tests check what they did before; `tests/explain.rs` covers E0342's page.

## ACCEPTANCE

- [ ] The OBJECTIVE's example gives exactly the error shown; adding `public import styles;` to kivuli's `lib.la` makes it compile.
- [ ] `cargo test --lib modules::` and the touched `--test` files pass; each new program case run by hand matches its files; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [ ] Spec (section 6's package layout and imports, the error list, §11 row 328, "Changes since v17"), the skill's modules page and `milestone:`, CHANGELOG (Breaking, with the fix: open the module in `lib.la`) updated.
