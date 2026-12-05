## FEATURE: `lughac init` starts a program as shared code in `src/` and its program in `cmd/`, so a second program is one more file; milestone 327

## OBJECTIVE

`lughac init notes` makes a program whose `main` sits in `src/main.la`. When the project grows a second program (an admin tool, a server beside a CLI), nothing shows where it goes or how both share code. The new program layout puts the shared code in the package (`src/lib.la`) and each program in `cmd/`, importing it:

```
notes/
├── lugha.toml          [package] name = "notes", version = "0.1.0", source = "src"
├── src/
│   ├── lib.la          public import greeting { hello };     (import notes;)
│   └── greeting.la     public fun hello(who: string): string
├── cmd/
│   └── main.la         import notes;  fun main(console: Console) { … }
├── test/
│   └── notes_test.la   import notes;  @test fun greets() { … }
└── .gitignore          /main
```

```
$ lughac init notes
created notes/lugha.toml
created notes/src/lib.la
created notes/src/greeting.la
created notes/cmd/main.la
created notes/test/notes_test.la
created notes/.gitignore
run it with: lughac run notes/cmd/main.la
test it with: lughac test notes
tip: lughac skill --install teaches Claude Code Lugha
$ cd notes && lughac run cmd/main.la
Hello, world, from notes!
```

A second program is one more file, `cmd/admin.la`, with `import notes;` and its own `main`; `lughac build cmd/admin.la` writes `./admin`. The library layout (`--lib`) is unchanged.

## CONTEXT

- Read first: `src/driver/init.rs` (the layouts and their texts), `tests/init.rs` (created, checked, run, tested, each refusal), the spec's section 9 `lughac init` table, section 6 on the implicit package (a file outside `source` uses the nearest `lugha.toml` above it and imports the package by name).
- Changes: `src/driver/init.rs` (the program layout and the "run it with" line), `tests/init.rs` (the program test's files, output and run), the spec's `lughac init` table and §11 row, `skill/concepts/13-modules-and-packages.md` (where programs go), `skill/tools/lughac.md` if its line needs it, CHANGELOG (Breaking).
- Decisions: none open applies. The user chose a new default over a flag (discovery, 2026-12-05). Workspaces, a default entry point and naming programs in the manifest stay out of scope (§11); this uses only what works today.
- Checked by hand before writing this: the layout above runs, builds `./main`, passes `lughac test`, is unchanged by `lughac fmt --check`, gives a `lughac api` with the package's module and its re-export, and a second file `cmd/admin.la` importing `notes` runs.

## REQUIREMENTS

### Must Do

- `lughac init [folder] [--name N]` without `--lib` writes, for package `N`:

  | File | Contents |
  |---|---|
  | `lugha.toml` | as today |
  | `src/lib.la` | a module doc (`N`: the code its programs share, `import N;`; other modules beside it in `src/`; each program a file in `cmd/`) and `public import greeting { hello };` |
  | `src/greeting.la` | `public fun hello(who: string): string`, giving `Hello, <who>, from N!` |
  | `cmd/main.la` | a comment (`N`: a Lugha program; run it with `lughac run cmd/main.la`), `import N;` and a `main` printing `N.hello("world")` |
  | `test/N_test.la` | `import N;` and `@test fun greets()` checking `N.hello("world")` |
  | `.gitignore` | `/main`, as today |

- It prints `run it with: lughac run <folder>/cmd/main.la` (or `cmd/main.la` in the current folder), then the test line and the tip as today.
- `src/main.la`, `src/greeting.la`'s old private `hello` and `test/greeting_test.la` are no longer written.
- Everything else stays: the name rules and hints, refusing a folder with a `lugha.toml`, keeping existing files byte for byte, exit codes, no `git`, no network, no questions.
- The library layout (`--lib`) is unchanged.

### Must NOT Do

- No `[program]` table, no `lughac run <name>`, no build of every program: a default entry point is out of scope (§11).
- No change to how imports resolve or to E0320.
- No migration of existing projects: `init` never touches a folder that has a `lugha.toml`.

## DESIGN

**Calls my judgement settled (for review):**

- **The program file is `cmd/main.la`, not `cmd/N.la`.** A file in `cmd/` named after the package is itself a module of that name, so `import N;` there is E0320 (`N` is both a package and a local module): tried by hand. `main` also keeps the executable's name, `./main`, and the `.gitignore` line as today. Further programs take any other name (`cmd/admin.la` → `./admin`); the skill says not to name one after the package.
- **One file per program in `cmd/`, not a folder per program (Go's `cmd/<name>/main.go`).** `lughac build` names the executable after the file, so `cmd/a/main.la` and `cmd/b/main.la` would both write `./main`.
- **`src/lib.la` re-exports `hello` from `src/greeting.la`** rather than holding it. The layout then shows both things a growing program needs: the package's door (`lib.la`) and a module beside it.
- **The test is `test/N_test.la` importing `N`,** as the library's is: a program's tests now test the package its programs share, never the file holding `main`, which a test can't import (E0304).
- **Breaking, listed under Breaking in CHANGELOG:** anything that scripted `lughac run src/main.la` after `init` changes. Existing projects are untouched.

**Security.** None of the listed areas is touched: `init` writes text files into a folder the user names, as today.

## TESTS

- [ ] `tests/init.rs` `a_program_is_created_checked_and_run`: the new file list, the printed lines, `lughac run cmd/main.la` printing `Hello, world, from notes!`, and `lughac test` passing and `fmt --check` clean (its existing helper).
- [ ] `tests/init.rs`, new: a second program added beside it, `cmd/admin.la` importing the package, runs; and `lughac build cmd/main.la` writes `main`, which `.gitignore` names.
- [ ] `tests/init.rs`: the current-folder, `--name` and kept-files tests follow the new file names.
- [ ] The unit tests in `src/driver/init.rs` still pass (names, hints, folder names).

## ACCEPTANCE

- [ ] `lughac init notes && cd notes && lughac run cmd/main.la` prints `Hello, world, from notes!`; `lughac test` passes; `lughac fmt --check` is clean.
- [ ] `--lib` writes exactly what it did before.
- [ ] `cargo test --lib driver::init` and `cargo test --test init` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Spec (section 9's `lughac init` table and text, §11 row 327, "Changes since v17"), CHANGELOG (Breaking), the skill's modules page and `skill/SKILL.md`'s `milestone:` updated.
