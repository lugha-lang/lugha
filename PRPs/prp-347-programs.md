## FEATURE: `[programs]` in `lugha.toml` names a package's programs, so `lughac run` needs no file; milestone 331

## OBJECTIVE

Today every command takes the main file: `lughac run cmd/main.la`. After this, the manifest names the programs and the first is the default:

```toml
[package]
name = "shop"

[programs]
server = "cmd/server.la"     # the first is the default
admin  = "cmd/admin.la"
```

```sh
lughac run                # cmd/server.la
lughac run admin -- --dry # cmd/admin.la, with its arguments
lughac build admin        # writes ./admin
lughac check              # cmd/server.la
lughac run cmd/x.la       # a file, as today
```

```
$ lughac run reports
error: `shop` has no program `reports`
  = help: its programs, from shop/lugha.toml: server, admin; or give a file: `lughac run cmd/reports.la`
```

## CONTEXT

- Read first: the spec's section 6, "Package layout" (the manifest lookup, programs inside the package) and section 9 (the commands); `src/driver/cli.rs` (`Build`, `Run`, `Check`, `Facts`, `Update`), `src/driver/mod.rs` (where each command takes its file), `src/driver/init.rs`, `src/modules/manifest.rs` and `layout.rs` (`manifest_folder`).
- New: `src/modules/program_table.rs` (the `[programs]` lines, as `package_table.rs` and `link_table.rs`), `src/driver/programs.rs` (an argument to a file); tests beside them, `tests/programs_table.rs` (the commands, end to end).
- Changes: `manifest.rs` (the table), `cli.rs` (the file argument optional, a `PROGRAM` that is a file or a name), `init.rs` (writes the table), the spec (sections 6 and 9, §11's out-of-scope list and row 331), the skill (modules page, tools page), CHANGELOG.
- Decisions: 244 (this, the user's choices of 2026-12-06), 241 and 243 (doors, workspaces: unchanged). None open.

## REQUIREMENTS

### Must Do

- **The table:** `[programs]` in a package's `lugha.toml`, lines `name = "path"`. A name is letters, digits, `_` and `-`, not starting with `-` (it becomes a file name); a path is relative to the manifest's folder, `/`-separated, no `..`, ending in `.la`. A bad line, a name listed twice or a table twice is E0321 at the line. A workspace's manifest can't hold it (E0321, as any other table there).
- **The argument:** `build`, `run`, `check`, `facts` and `update` take `[PROGRAM]`. One ending in `.la` is a file, exactly as today. Any other is a program's name. None means the first program in the table.
- **Which manifest:** the one the lookup finds from the current folder, as for a main file there (stopping at `.git`, `$HOME`, the top, and passing over a workspace's manifest). The program then builds exactly as if its file were given: its manifest is found again from the file, which is the same one.
- **Its file** must exist: a name whose file is missing is E0322 at the table's line, before building.
- **Errors without a program** are usage errors (exit 2), each with help: no manifest found ("give a file, or add `[programs]` to a `lugha.toml`"); a manifest without `[programs]` (help shows the table, with the `cmd/*.la` files it finds as a start); an unknown name (help lists the names and the manifest); standing at a workspace's top ("its members have their own programs: run from one, or give a file").
- **`build`'s output** for a name is the name (`./admin`, `admin.exe` on Windows); `-o` still wins. For a file, unchanged.
- **`lughac init`** writes `[programs]\nmain = "cmd/main.la"` and says `run it with: lughac run`. `init --lib` writes no table.

### Must NOT Do

- No folder rule: a `cmd/` file that isn't listed is not a program to `lughac run` without a file.
- No program settings in the table (target, CPU, arguments, environment), no `[programs]` in a workspace manifest, no language server or VS Code support, no `--shared` or `--jni` by name (they keep their file): all out of scope (decision 244, "Not now").
- No change to `test`, `fmt` or `api`, which already default to folders.

## DESIGN

**Calls my judgement settled (for review):**

- **`.la` decides file or name.** It's visible in what you type: `lughac run admin` is a name, `lughac run admin.la` a file. A name can't end in `.la`, so the two never overlap. Paths without `.la` (`lughac run cmd/admin`) are names, which can't hold `/`, so they get the unknown-name error with a hint to write the file.
- **The table is `[programs]`, not `[package] main`:** a package often has several programs (`cmd/` from `init`), and one table serves one or many.
- **Usage errors, not diagnostics,** when there's no program to pick: the program isn't loaded yet, so there's no source span, and exit 2 is "bad CLI usage". Errors on the table's own lines are E0321/E0322 diagnostics, as for any manifest line.
- **The table is read by the driver,** through `modules::manifest`, before loading; loading itself is unchanged and still reports the table's line errors when it reads the manifest.
- **A dependency's `[programs]` is ignored:** only the manifest found from the current folder picks a program.

**Security.** None of the listed areas is touched. A program's path is relative with no `..`, so it names a file inside the package; it is built exactly as that file given on the command line would be.

**Breaking:** none. A file argument works as before; the argument only became optional.

## TESTS

- [ ] `program_table.rs` unit tests: lines parse in order; E0321 for a bad name, an absolute path or `..`, a path not ending in `.la`, a name twice, the table twice.
- [ ] `programs.rs` unit tests (in-memory files): no argument takes the first; a name takes its path; `x.la` is a file untouched; each usage error with its help (no manifest, no table, unknown name, a workspace's top); a missing file is E0322.
- [ ] `tests/programs_table.rs`: `lughac run` and `lughac run admin -- arg` from the package's folder and from a subfolder print each program's output; `lughac build admin` writes `./admin`; `lughac check` with no argument; an unknown name exits 2 with the names listed.
- [ ] `init`'s tests: the program layout's manifest has the table and `lughac run` runs it; `--lib` has none.

## ACCEPTANCE

- [ ] The OBJECTIVE's commands behave as shown.
- [ ] `cargo test --lib modules::program_table driver::programs driver::init` and `--test programs_table`, `--test init` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [ ] Spec (section 6's manifest, section 9's commands, §11: the default entry point off the out-of-scope list and row 331, "Changes since v17"), the skill's modules and tools pages and `milestone:`, CHANGELOG (Added) updated.
