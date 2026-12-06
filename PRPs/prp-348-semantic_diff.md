## FEATURE: `lughac diff OLD [NEW]` compares a package's definitions between two git revisions: moves, signature and body changes, and effects gained or lost; milestone 332

## OBJECTIVE

A text diff shows lines. `lughac diff` shows what changed in the program, one line per definition:

```
$ lughac diff v0.3.0
shop 0.3.0 (v0.3.0, 4e1c2a9) → 0.4.0 (working files)

changed   shop.parse.read_header          body
            now uses Fs: read_header calls load, which uses Fs
changed   shop.Point                      signature: breaking: field `z` added to a struct without `..`
moved     shop.area → shop.geometry.area  body unchanged
renamed   shop.util.trim → shop.util.strip  body unchanged
added     shop.cli.parse_flags            minor
removed   shop.legacy.old_parse           breaking

6 definitions: 2 changed, 1 moved, 1 renamed, 1 added, 1 removed; breaking
```

```
$ lughac diff main HEAD          # two revisions
$ lughac diff old/ ./            # two folders: an argument ending in `/`
$ lughac diff v0.3.0 --json      # for tools
```

Reformatting, comments and renaming locals change nothing: such a definition isn't listed.

## CONTEXT

- Read first: `docs/research/compiler-tooling/semantic-diff.md` (the primitives, the catalogue, the risks) and `report.md`; the spec's section 9 (`lughac facts`, `lughac api`); `src/check/facts/` (what each function takes, does, reaches), `src/check/api.rs` and `src/driver/api_diff.rs` (the API lines and their verdict), `src/driver/api.rs` (loading a package folder), `src/modules/git.rs` (how `git` runs).
- New: `src/check/identity.rs` (each definition's key and hashes), `src/driver/diff.rs` (the command), `src/driver/diff_render.rs` (human and JSON), `src/modules/git_read.rs` (reading a revision's files); tests beside each, `tests/diff.rs` (real `git`).
- Changes: `cli.rs` (`Diff`), `git.rs` (the new read-only commands), the spec (section 9, §11 row 332, "Changes since v17"), the skill's tools page, CHANGELOG.
- Decisions: 245 (this, the user's choice of a git revision, 2026-12-06), 241 (doors decide what is public API). None open.

## REQUIREMENTS

### Must Do

- **The command:** `lughac diff OLD [NEW] [--json] [--offline]`. `OLD` and `NEW` are each a git revision (`v0.3.0`, `main`, `HEAD~2`, a commit id) or, ending in `/`, a folder. `NEW` defaults to the files on disk. The package is the one whose `lugha.toml` the lookup finds from the current folder (as `[programs]` finds it); at a revision, the same folder of the repository at that commit. Both sides are loaded and checked as `lughac api` loads a package: every `.la` file under its `source` folder without `fun main`, its git packages from that side's `lugha.lock` (and the cache; `--offline` as for `check`).
- **Definitions:** each function, method, associated function, struct, enum, interface, `const` and `extern` declaration of the package's own modules, keyed by module path and name (`shop.parse.read_header`, `shop.Point.norm`). `impl` blocks count as part of their type.
- **Two hashes per definition**, from the checked program: a **signature hash** (its declaration without the body: parameters' and return types as resolved, generics and bounds, visibility, fields and variants) and a **body hash** (the body with parameters and locals renamed by their position, every name that refers to another definition written as that definition's full path, literals as their values; comments and layout never enter). Each "hash" is kept as its canonical text and compared whole, so two different definitions can never compare equal; only `lughac diff`'s matching uses them, nothing is stored.
- **Kinds of change**, per definition:
  - `added`, `removed`: in one side only, and not matched as a move.
  - `moved` (other module, same name) and `renamed` (same module, other name): one removed and one added definition of the same kind with equal signature and body hashes, when that pair is the only one with that body. Moved and changed in one go is shown as removed and added.
  - `changed … signature`: same key, different signature hash; for a definition `lughac api` lists, the verdict and reason from `api_diff` (breaking or minor), else "signature".
  - `changed … body`: same key, same signature, different body.
  - **Effects:** for a function listed as changed (or unchanged in body but reaching something new through its calls), each capability taken, effect done or effect reached that one side has and the other doesn't: `now uses Net: load calls fetch, which uses Net`, `no longer calls C`. This is `lughac facts`' data compared, with the new side's path.
- **The summary line:** the counts, and `breaking` / `minor` / `no API change`: the worst `api_diff` verdict among the changes, as `lughac api --check` would give between the two sides.
- **Output:** human text as above, definitions in module path order, a blank-line-separated block per kind; `--json` one document, `{"diff": 1, "old": {"rev", "commit", "version"}, "new": {…}, "changes": [{"kind", "name", "to", "what", "verdict", "effects": [{"change", "what", "path"}], "file", "line"}], "summary": {…}}`.
- **Exit codes:** 0 when both sides check (changes or not: a report, never a gate); 1 when either side has errors, printed with that side named (`at v0.3.0:` before the diagnostics), since an old revision written for older rules may not check today; 2 for a bad argument, a revision git doesn't know, no package found, or `git` failing.
- **Reading a revision** (`src/modules/git_read.rs`): `git -C <package folder> rev-parse --show-toplevel` for the repository's top; `git rev-parse --verify --end-of-options <rev>^{commit}` for its commit (40 hex digits, checked); `git ls-tree -r -z <commit>` once for the paths, modes and blob ids; `git cat-file blob <id>` for each file read, the id checked as 40 hex digits and taken from `ls-tree`'s output, never from input. The loader's `Read` callback answers from that tree for paths inside the repository (a folder of it is a folder; a symlink entry, mode `120000`, reads as not found; a submodule, mode `160000`, as an empty folder), and from the disk outside it (the cache).

### Must NOT Do

- No checkout, worktree, stash, fetch or write to the repository; no `git` command but the four above.
- No comparing of programs (files with `main`), no "can panic", no running tests, no size, IR or optimisation diffs, no capability lock, no `check --since`, no merge driver, no `--check` exit status, no language server (decision 245, "Not now").
- No tree diff inside a body: a changed body is reported as changed, with its line, not by which statements changed.

## DESIGN

**Calls my judgement settled (for review):**

- **Folders end in `/`.** A folder named `main` and a branch named `main` would otherwise collide; the trailing `/` is visible in what you type, like `.la` for files.
- **Hashes over the checked program, not text.** Renaming a local, reformatting or editing a comment must not list a definition. References are hashed by the definition they resolve to, so `area` calling `square` stays unchanged when `square` moves; a body whose callee changed is unchanged itself, and the callee is listed.
- **Moves and renames only when unique.** Two removed functions with one body (two empty functions) never pair up: they stay removed and added. Exact or nothing, as the research advises against similarity guesses.
- **The API verdict comes from `api_diff`,** run on both sides' API lines, so `lughac diff` and `lughac api --check` never disagree.
- **Effects come from `Facts`** for the package's own functions, compared as sets of `takes`, `does` (`what` and `by`) and `reaches` (`what`); a gained one prints the new side's path, a lost one the old side's.
- **Not a gate.** A report with exit 0; the API gate stays `lughac api --check`. A tool that fails builds on every change gets ignored (the research's first risk).
- **An old revision that doesn't check is exit 1 with its errors**, not a guessed diff: some verdicts can only be "unknown".
- **No hash function, no new crate.** The canonical texts are compared whole: nothing is saved between runs, so a short digest would only add a collision risk.

**Diagnostics:** none new: the diff is output, errors are each side's own diagnostics, and usage errors are exit 2 with a message.

**Security (needs your review before any code).** This adds `git` commands, a listed area:

1. **Four new read-only commands,** run like the existing ones (an argument list, never a shell; `GIT_TERMINAL_PROMPT=0`; hooks off; `core.fsmonitor=false`), plus `GIT_NO_LAZY_FETCH=1` and `GIT_ALLOW_PROTOCOL=` (empty) so a partial clone never reaches the network, and `--no-replace-objects` so `refs/replace` can't swap a blob. Run with `-C` on the package's folder, in the user's own repository.
2. **The revision** is the only user input passed to `git`. It is refused (exit 2) if empty, longer than 256 bytes, starting with `-`, or holding whitespace, control characters or `:`; it goes after `--end-of-options` and is resolved once to a checked 40-hex commit, which every later command uses.
3. **Blob ids and paths come from `ls-tree -z` output,** parsed strictly (mode, type, 40-hex id, path); a path with `..` or an absolute path is dropped. Symlinks are never followed: their entries read as missing, so a revision can't make lughac read outside the repository through a link.
4. **Nothing is written:** no checkout, no index or working-tree change, no temporary files. Reading the old revision runs no code from it; checking it runs only the checker, as `lughac check` does.

**Breaking:** none: a new command.

## TESTS

- [x] `identity.rs` unit tests: equal hashes after renaming a parameter or local, reformatting, editing a comment; a changed literal, operator or callee changes the body hash; a changed parameter type, bound, field or visibility changes the signature hash and not the body hash; a reference to a moved definition hashes by its new path.
- [x] `diff.rs` unit tests over two in-memory packages: added, removed, moved, renamed, signature with breaking and minor verdicts, body; a pair of equal bodies doesn't pair; an effect gained with its path and one lost; the summary's verdict; no change gives an empty report.
- [x] `git_read.rs` unit tests: `ls-tree -z` parsing (a symlink, a submodule, a `..` path dropped); a revision's refusals; the read callback's folder, file and not-found answers.
- [x] `tests/diff.rs` (real `git`): a repository tagged `v0.1.0`, then edited (a move, a body change gaining `Fs`, a field added); `lughac diff v0.1.0` from the package folder prints the expected lines; `--json` parses; `lughac diff v0.1.0 HEAD` the same after a commit; an unknown revision exits 2; an old revision that doesn't check exits 1 naming it; the working tree is unchanged afterwards (`git status --porcelain` empty).

## ACCEPTANCE

- [x] The OBJECTIVE's example, made in a test repository, prints its lines.
- [x] `cargo test --lib driver::diff modules::git_read` and `--test diff` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [x] Spec (section 9's command table and its page, §11 row 332, "Changes since v17"), the skill's tools page and `milestone:`, CHANGELOG (Added) updated.

## AS BUILT

- **Identity lives in `src/driver/diff_identity.rs`, not `src/check/identity.rs`:** each definition's signature and body are its lexer tokens, with each name written as what `check_partial` resolved it to (a local as `$n`, numbered by its declaration; another definition as its key; itself as `$self`). No AST walker, and the checker is unchanged. Tests in `diff_identity_tests.rs` and `diff_compare_tests.rs` (the comparison, `src/driver/diff_compare.rs`).
- **Verdicts on the lines:** each line carries the verdict of the `api_diff` changes naming its definition (`fun; breaking`; a changed signature with its reason). API changes no line carries (impls, re-exports) follow under `also in the API`.
- **The location** is its own column, after the name, so a long reason doesn't push it off the screen.
- **JSON:** `old`/`new` hold `rev`, `commit`, `label`, `version`; each change `kind`, `name`, `to`, `what`, `change`, `verdict`, `api` (the reasons), `effects` (`change`: `gained` or `lost`, `text`: the sentence with its path), `file`, `line`; then `api` and `summary` (the counts and the verdict).
- **`cli.rs` split** (at the 500-line limit, approved): the option values (`Format`, `CpuLevel`, `TargetArg`, `JniLang`, `Emit`, `opt_level`) moved to `src/driver/cli_values.rs`, re-exported.
- **Tests:** `tests/diff.rs` also covers a folder side and running outside a package.
