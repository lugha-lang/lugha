## FEATURE: A git entry may name a folder of its repository, versioned by tags `folder/vX.Y.Z`, and a fetched package's `path` entries stay inside its repository; milestone 329

## OBJECTIVE

One repository can hold several packages, and a program depends on one of them by folder, each with its own version line:

```
github.com/me/glow                     tags
├── core/  lugha.toml (name = "glow")  core/v1.4.0, core/v1.4.1
└── db/    lugha.toml (name = "glow_db", [packages] glow = "../core", [link] sqlite)
                                       db/v0.3.1
```

```toml
# a program's lugha.toml
[packages]
glow    = { git = "https://github.com/me/glow", folder = "core", version = "1.4" }
glow_db = { git = "https://github.com/me/glow", folder = "db", version = "0.3", allow = ["ffi"] }
```

`lughac run main.la` takes the highest `core/v1.4.x` tag for `glow` and the highest `db/v0.3.x` for `glow_db`. Each is a whole clone at its commit in the cache, read from its folder. `db`'s own `glow = "../core"` is the `core` folder of `db`'s commit, so it always matches `db`. The lock records each entry with its folder:

```toml
[locked]
glow_db = { git = "https://github.com/me/glow", folder = "db", version = "0.3.1", commit = "…" }
```

A fetched package's `path` entry that would leave its repository is refused:

```
error[E0343]: package `x`'s path entry `secrets` leaves the repository it was fetched from
 --> <cache>/git/…/lugha.toml:3:1
  |
3 | secrets = "../../../../home"
  | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^ `../../../../home` is outside the repository
  = help: a fetched package's path entries name folders of the same repository, at the same commit
```

## CONTEXT

- Read first: the spec's section 6, "Git packages" (URLs, resolving, `lugha.lock`, how `git` runs, what runs) and "Package layout"; `src/modules/git.rs` (`tags`, `clone_tag`), `fetch.rs` (`resolve`, `folder`), `cache.rs`, `lock.rs`, `inline.rs` and `manifest.rs` (entry keys), `packages.rs` (`read_manifest`, where an entry becomes a folder).
- New: `docs/errors/E0343.md`; tests in `src/modules/fetch_tests.rs` (or a new `folder_tests.rs` if that passes 500 lines), `src/modules/git.rs`'s tests, `tests/git_packages.rs` (real `git` over `file://`).
- Changes: the files above, the spec, the skill's modules page, CHANGELOG.
- Decisions: 242 (this, the user's choices of 2026-12-06), 97 (git packages' security design: unchanged except as listed under Security). None open.

## REQUIREMENTS

### Must Do

- **`folder`:** a git entry may have `folder = "a/b"`. It needs `git` (with `path`, or alone, E0321). It is relative, `/`-separated, each part letters, digits, `_` and `-`, not starting with `-`; no empty part, `.`, `..`, `\`, or leading or trailing `/` (E0321 at its line).
- **Tags:** an entry with `folder = "F"` resolves from tags `refs/tags/F/vMAJOR.MINOR.PATCH` only, the highest `version` accepts. An entry without `folder` keeps `vMAJOR.MINOR.PATCH` (a `F/v…` tag never matches it). No match is E0325 naming the tag form: ``no tag `db/vX.Y.Z` of https://… is 0.3.x``.
- **Clone and cache:** unchanged. The whole repository is cloned at the tag (`--branch F/vX.Y.Z`, the tag rebuilt from the checked folder and the parsed version), installed as `<cache>/git/<escaped URL>/<commit>`. The package's folder is that joined with `F`. It must be a folder there (E0325: ``db/v0.3.1 of https://… has no folder `db` ``). Two entries at one commit share one clone.
- **Lock:** a locked entry with a folder is written `{ git, folder, version, commit }`; an entry matches its lock line only with the same URL and folder. `--offline`, `lughac update` and E0326 for a moved tag work as for any git entry.
- **The repository bound:** every package reached from a git entry through `path` entries (its own, theirs, and so on) belongs to that entry's clone. Its `path` entries must resolve, after `.` and `..`, inside the clone's folder (`<cache>/git/<URL>/<commit>`), or the entry is E0343 at its line. This holds for entries with and without `folder`.
- **Siblings:** `db`'s `glow = "../core"` is the clone's `core` folder at `db`'s commit. If the program also lists `glow` from git at another commit, E0323 (one name, two folders) applies as today. Its help also says a fetched package's siblings come at its own commit.
- **Everything else as for any package:** names (E0327), versions (E0324), `ffi` grants (a grant on `glow_db` covers the sibling it brings in), doors, `include_bytes`/`include_str` confined to the package's own folder (`db/`, not the repository).

### Must NOT Do

- No workspace, no shared lock across packages, no sparse or partial clone, no search of a repository for a package by name (decision 242, "Not now").
- No plain `vX.Y.Z` tags for an entry with `folder`. There is one rule per entry, visible in its line.
- No other change to how `git` runs: the same commands, settings, environment, `--` placement and URL rules.

## DESIGN

**Calls my judgement settled (for review):**

- **The key is `folder`,** as the spec says "folder" throughout and `path` already means a local entry.
- **Folder names are a narrow alphabet** (letters, digits, `_`, `-`, joined by `/`). The folder becomes part of a tag passed to `git clone --branch`. A narrow alphabet is always a valid git ref name, never an option (no leading `-`), and never a path trick (`..`, `\`).
- **A tag prefix is the whole folder,** as in Go: `packages/db` uses `packages/db/v0.3.1`.
- **E0343 is new,** not E0322 (a folder that doesn't exist) or E0321 (malformed). A path that leaves a fetched repository is a different fault with a different fix, and it is the security check.
- **The bound is the clone, not the package's folder,** so siblings work (the user's choice). A fetched package still can't read files outside its own folder through `include_bytes`/`include_str`, and can't import a folder outside its repository.
- **The bound covers entries without `folder` too.** This is the gap found in discovery: today a fetched package's `path` entry is joined to its cache folder and used unchecked.

**Diagnostics:**
- E0321 for a bad or misplaced `folder`.
- E0325 for no matching tag or no such folder.
- **E0343** "package `x`'s path entry `name` leaves the repository it was fetched from", at the entry's line, with the label "`<path>` is outside the repository" and help "a fetched package's path entries name folders of the same repository, at the same commit". It gets a page `docs/errors/E0343.md`.

**Security (needs your review before any code).** This touches git packages, a listed area:

1. **How `git` runs changes in one way.** `clone_tag` is given `F/vX.Y.Z` instead of `vX.Y.Z`. The tag is still rebuilt by lughac from a checked folder and a parsed version, never copied from `ls-remote` output or the manifest as written, and passed as `--branch <tag>`, after `--` only for the URL and folder as today. `git::tags` takes the prefix and parses only `refs/tags/<F>/v<version>` lines. No new command, setting or environment variable.
2. **Reading stays inside the clone.** A folder entry reads `<clone>/F` only after the alphabet check. Symlinks are already checked out as plain files (`core.symlinks=false`), so `F` can't be a link out. The repository bound stops `path` entries escaping. Comparisons are on normalized paths.
3. **The gap closed.** A fetched package naming `path = "../../…"` could make lughac read and compile `.la` files and a `lugha.toml` from any folder the user can read. Those files get compiled into the program, and a `[link]` table there would be honoured if `ffi` were granted. After this, E0343.
4. **Unchanged:** URL rules, credentials (git's own helper), the cache layout and install by rename, `--offline`, and the lock's commit check.

**Breaking:** a fetched package whose `path` entries leave its repository no longer builds. None of your published packages has a `path` entry (checked: kivuli, lugha-gtk, lugha-sqlite, lugha-wasmtime, lugha-cbor, lugha-imagesize list only git entries).

## TESTS

- [x] `git.rs` unit tests: `tags` with a prefix takes only `F/vX.Y.Z` (not `vX.Y.Z`, not `other/v…`, not `F/x/v…`, not peeled `^{}`), without one only `vX.Y.Z`; the clone tag is built from the folder and version.
- [x] Manifest tests: `folder` accepted with `git`; E0321 with `path`, alone, empty, `..`, `.`, `\`, leading `-`, a leading or trailing `/`, other characters.
- [x] Loader tests over the fake git (`fetch_tests.rs`): a folder entry takes its own tag line and reads its folder; two folders of one repository at different versions; a missing folder is E0325; lock lines with `folder` round-trip and match only their folder; a sibling `path` entry resolves in the same clone; a `path` entry leaving the clone is E0343, with and without `folder`; E0323 when the program lists the sibling at another commit.
- [x] `tests/git_packages.rs` (real `git`, `file://`): a repository with `core/` and `db/`, tagged `core/v1.0.0` and `db/v0.1.0`, built from a program listing `db` by folder, `db` using `../core`; `lugha.lock` written with `folder`, then the build repeated `--offline`.
- [x] `tests/explain.rs` covers E0343's page.

## ACCEPTANCE

- [x] The OBJECTIVE's program builds and runs with each package at its own tag; the lock holds `folder`; the escaping `path` entry is E0343.
- [x] `cargo test --lib modules::` and `--test git_packages` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [x] Spec (section 6's git packages, lock and "How `git` runs", the error table, §11 row 329, "Changes since v17"), the skill's modules page and `milestone:`, CHANGELOG (Added, and Breaking for the bound) updated.
