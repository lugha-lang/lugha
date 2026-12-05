## FEATURE: A workspace, a `lugha.toml` listing member packages, gives them one `lugha.lock` and one version of each git package; milestone 330

## OBJECTIVE

A repository of several packages keeps one lock, so every member builds against the same commit of each git package:

```toml
# rapidkoi/lugha.toml
[workspace]
members = ["packages/core", "packages/shell", "packages/testkit", "packages/tools", "platforms/android/bridge"]
```

```
rapidkoi/
├── lugha.toml            [workspace] members = […]
├── lugha.lock            ← the only lock: every member's git packages
└── packages/
    ├── core/lugha.toml   [package] …  [packages] wasmtime = { git = …, version = "0.2" }
    └── shell/lugha.toml  [package] …  [packages] wasmtime = { git = …, version = "0.2" }, core = "../core"
```

```
$ cd packages/shell && lughac run src/main.la        # reads and writes ../../lugha.lock
$ cd packages/core  && lughac test                    # the same lock: wasmtime at the same commit
```

Today rapidkoi has six locks, and two pairs already disagree (kivuli 0.69.1 against 0.69.2, wasmtime 0.2.0 against 0.2.1).

## CONTEXT

- Read first: the spec's section 6, "Package layout" (the program's manifest, the lookup stopping at `.git` or `$HOME`), "Git packages" and `lugha.lock` ("one lock serves every program of a package"); `src/modules/layout.rs` (`manifest_folder`), `mod.rs` (`load`, `lock_folder`), `fetch.rs` (`read_lock`, `resolve`, `lock_text`), `manifest.rs` (tables), `src/driver/update.rs`.
- New: `src/modules/workspace.rs` (finding the workspace, its members' requirements), `docs/errors/W0111.md`; tests in `src/modules/workspace_tests.rs` and `tests/workspace.rs`.
- Changes: `manifest.rs` (the `[workspace]` table), `layout.rs`/`mod.rs` (where the lock is), `fetch.rs` (keeping other members' entries, choosing a tag every member accepts), the spec (section 6, section 11's out-of-scope list and row 330), the skill's modules page, CHANGELOG.
- Decisions: 243 (this, the user's choice of 2026-12-06), 242 (folders), 180 (one lock per package). None open.

## REQUIREMENTS

### Must Do

- **The workspace manifest:** a `lugha.toml` whose only table is `[workspace]`, holding `members = ["a/b", …]`. It is a list of folders below it: relative, `/`-separated, no `..` or `.` part, not empty, each listed once. Each must hold a `lugha.toml`, else E0322 at the line. Anything else in it (another table or key, a member that is itself a workspace) is E0321.
- **Finding it:** after a build's own manifest is found as today, lughac keeps walking up from that folder's parent, with the same stops (a folder holding `.git`, checked first, then `$HOME`, then the top). It takes the first `lugha.toml` with `[workspace]`. If that workspace lists the build's manifest folder, the build is a member's; if not, the build has no workspace. A plain package manifest on the way up is passed over.
- **One lock:** a member's build reads and writes `lugha.lock` beside the workspace's manifest, never its own folder's. A member folder's own `lugha.lock`, if there is one, is not read and gets warning **W0111**, which names the workspace's lock and says to delete it.
- **Entries kept:** a member's build that writes the lock keeps every entry it didn't use, so other members' packages stay pinned. `[ffi]` records are kept as for any build. `lughac update` on a member's program re-resolves the entries that build uses and keeps the rest.
- **One version per package:** a fresh resolve of a git package (not locked, or `lughac update`) takes the highest tag that this build's requirement and every member manifest's own requirement on that package (same name, URL and folder) accept. If none does, it's E0325, naming the ranges and the members. A locked version still has to meet each requirement, as today (E0324).
- **Unchanged:** everything else about members. Each keeps its own `[package]`, `[packages]`, version, `lugha.api`, doors and `lughac test`/`fmt`/`api`. Imports stay non-transitive. The `ffi` grant is still only the program's own manifest's: a sibling member reached by `path` needs `allow = ["ffi"]` as today. A build outside any workspace behaves exactly as today.

### Must NOT Do

- A workspace manifest that is also a package, or holds `[packages]`, `[link]` or settings.
- Commands over every member in one run, workspace-aware language server or VS Code, `--package`, a default entry point, or two versions of one package. All stay out of scope (decision 243, "Not now").
- Moving or deleting members' old lock files. lughac warns and leaves them.

## DESIGN

**Calls my judgement settled (for review):**

- **A workspace manifest holds only `[workspace]`.** rapidkoi has no root manifest today, so it needs nothing more. A root that is also a package (honeywell's `turms`) is a later step if it's ever wanted. honeywell has no git packages, so it has no lock to share.
- **Membership is the list, not the folder.** A package below a workspace that isn't listed keeps its own lock, so a fixture or scratch project in the repository isn't pulled in. Explicit, as in Dart and Gleam.
- **The walk up goes past a member's own manifest** to find the workspace, with the existing stops, so a workspace above a repository's `.git` or in `$HOME` is never used.
- **Choosing a tag every member accepts** reads members' manifests' own git entries, which are lines in files lughac already parses. It needs no fetch and no full resolver. A deeper package's requirement is still checked by E0324 after loading, as today.
- **W0111, not an error, for a member's old lock.** It's the migration path: the build works, and the warning says which file to delete.
- **No new error codes.** A malformed workspace is E0321, a missing member folder or manifest E0322, and no tag for every member E0325, each saying what they already mean.

**Security.** None of the listed areas is touched. `git` runs as today. Finding the workspace reads `lugha.toml` files only inside the existing lookup boundary. Member folders are relative paths below the workspace with no `..`. The lock is written as today: temporary file, then rename.

**Breaking:** none for a build outside a workspace. Inside one, a member's own `lugha.lock` stops being read, which is what the workspace is for.

## TESTS

- [ ] `workspace_tests.rs` (in-memory files): a member's build finds the workspace and its lock folder; a non-member below it finds none; the walk stops at `.git` and `$HOME`; a workspace with another table, a bad member path, a member listed twice or a member that is a workspace is E0321; a missing member folder or manifest is E0322.
- [ ] Loader tests over the fake git (`fetch_tests.rs`): a member's build writes the workspace's lock and keeps another member's entry; a fresh resolve takes the highest tag both members accept (`0.2` and `0.2.0`-only gives `0.2.0`, not `0.2.1`); disjoint ranges are E0325 naming both; a member's own lock gets W0111 and isn't read.
- [ ] `tests/workspace.rs` (real `git`, `file://`): two members using one git package. The first member's build writes the root lock, the second builds `--offline` from it, and `lughac update` from one member keeps the other's entry.
- [ ] `tests/explain.rs` covers W0111's page.

## ACCEPTANCE

- [ ] rapidkoi's layout with the OBJECTIVE's manifest builds each member against one lock, with no member lock written.
- [ ] `cargo test --lib modules::` and `--test workspace` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [ ] Spec (section 6, section 11: workspaces off the out-of-scope list and row 330, the warning table, "Changes since v17"), the skill's modules page and `milestone:`, CHANGELOG (Added) updated.
