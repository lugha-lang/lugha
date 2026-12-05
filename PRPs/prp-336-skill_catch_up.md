## FEATURE: The skill catches up with what shipped since it was written, records the milestone and version it covers, and CI keeps it from falling behind; a milestone of v18 (320)

**Status:** draft 2026-12-05, for review. Asked for by the user (2026-12-05): "the skill might be also missing a lot of features that have shipped since then. can the skill record the version it was written against".

## OBJECTIVE
The skill says what it covers, and a feature can't ship without the skill being looked at:

```yaml
---
name: lugha
description: Write, read, fix, explain and teach programs in Lugha, …
metadata:
  lughac: "0.18.40"
  milestone: "320"
---
```

`lughac skill` prints the overview with those lines; an assistant reading an exported or installed copy knows which compiler it describes. When a later milestone lands in the spec's §11 table and the skill still says `320`, `tests/skill.rs` fails with "the skill covers milestone 320, and the spec has 321: teach what 321 changed (or nothing, if it changes nothing a Lugha writer sees), then set `milestone: "321"`".

## CONTEXT
- **Read first:** the spec's §11 table (the milestones), rows 238–319 (shipped since the skill was written as milestones 230–237); `skill/SKILL.md` and the page shapes `tests/skill.rs`, `tests/skill_library.rs` and `tests/skill_tasks.rs` enforce; `src/skill.rs` (`PAGES`); the Agent Skills format (`name`, `description`, optional `metadata`, a map of strings).
- **Audit (done in discovery):** of the 82 milestones since, most user-facing ones were taught by their own PRPs. Missing or thin: an unnamed socket pair needing no `Net` (238); a process's output as bytes (245); building for other platforms in general, `--target` and its list (247, 251–293: only WebAssembly is shown); running another CPU's build under qemu (248); 32-bit ARM (296); contextual `in` and `of` (317); the old built-in names freed (318); `@caller_location` (taught nowhere). The overview's "Rules that surprise newcomers" predates copy-on-write's cost, arms that leave being blocks, and locals hiding modules.
- **Creates:** `skill/tools/lughac.md`, `skill/tools/mistakes.md`; their shape test in `tests/skill_library.rs`.
- **Changes:** `skill/SKILL.md` (metadata, the rules, a Tools table), the pages named below, `src/skill.rs`, `tests/skill.rs`; the spec (§11 row 320, the change list); CLAUDE.md's "After shipping" (the skill's marker); CHANGELOG.
- **Decisions:** none open.

## REQUIREMENTS

### Must Do
- **The marker.** `SKILL.md`'s front matter gains `metadata:` with `lughac` (the version, as `Cargo.toml` has it) and `milestone` (the last §11 milestone the skill was reviewed against), both strings.
- **Kept honest by tests** (`tests/skill.rs`): `milestone` equals the last row of the spec's §11 table, else the failure above; `lughac` equals `Cargo.toml`'s version (a release bumps both, in its one commit).
- **The overview's rules** brought up to date: copies are free until written, and a write while another copy is alive copies it all (with `LUGHA_COPY_REPORT=1` to see where); an arm that leaves is a block (`.None => { return 0; }`); a local may share a module's name and hides it; `in` and `of` are names outside a `for` header.
- **`tools/lughac.md`:** every `lughac` command a writer uses (`check`, `run`, `build`, `test`, `fmt` with the trailing-comma rule, `explain`, `skill`, `init`, `update`, `lsp`), `--diagnostics=json`, `-O0`/`-O2`, `--target` with every target and what each needs (zig, the NDK, qemu, wine, wasmtime) and which run here, `--shared`, `--jni`, and the reports (`LUGHA_RC_REPORT`, `LUGHA_RC_POISON`, `LUGHA_COPY_REPORT`, `LUGHA_WORKERS`).
- **`tools/mistakes.md`:** the mistakes writers and assistants make most, each the error it gives, the wrong code and the fixed code, checked by the examples test: a missing capability (E0471), a variant without its dot in a pattern (E0212), an arm that leaves without a block (E0201), a collection after `in` (E0201), a narrowing `as` (E04xx as the checker says), a `Result` left unused, `==` without `with Eq` (E0451), a missing `mut` (E0501), a local named like a type (E0311), a value kept alive across a write (no error; the copy report). Each code as `lughac` prints it today.
- **The gaps:** `library/net.md` the unnamed socket pair; `library/env-and-processes.md` output as bytes; `concepts/02-functions.md` `@caller_location` (a helper whose panics point at its caller); `concepts/10-capabilities.md` that a program may name its own `read_line` or `println`; `concepts/01-values-and-types.md` (or wherever loops are taught) that `in` and `of` are names elsewhere.
- **Every example** on the new and changed pages compiles and prints what the page says (the existing examples test).

### Must NOT Do
- **Rewriting pages that are right:** changes go where the audit found a gap.
- **Platform internals** (lockdown details, CI, the runtime's OS layer): `tools/lughac.md` says what a writer types and needs, not how lughac does it.
- **History in pages:** no versions or milestone numbers in the text (`tests/skill.rs` forbids them); the marker lives only in the front matter.

## DESIGN
- **Reading the spec in the test:** the last §11 row is the highest `| N |` in the table under the spec's §11 heading; the newest spec file is found as `editors/vscode/test/spec_keywords.test.ts` finds it.
- **The marker isn't history** in the pages' sense: it is front matter, which the no-history test skips (as it skips `name` and `description`).
- **`tools/` pages** take the library pages' shape (`## Overview`, `## Reference`, `## Examples`, a `title` and `summary`), checked in `tests/skill_library.rs`; `SKILL.md` gains a "Tools" table linking them.
- **Diagnostics:** none. **Breaking:** none. **Security:** none.
- **Decisions made in discovery (mine, for review):**
  1. **The milestone as the marker that CI checks, the version beside it for people:** the milestone moves with every merge, so the test catches a feature the moment it lands; the version moves only at releases.
  2. **A failing test, not a warning:** a skill that silently lags is what happened; the fix is one line when a milestone changes nothing a writer sees.
  3. **Two `tools/` pages, not a longer overview:** the overview stays a short index (under 500 lines, as the format asks).

## TESTS
- [ ] `tests/skill.rs`: the marker test (milestone equals the spec's last row; version equals `Cargo.toml`'s); a unit of the row reader on a small table.
- [ ] `tests/skill_library.rs`: `tools/` pages have their shape.
- [ ] The examples test runs every block of the new and changed pages.
- [ ] `lughac skill --list` lists the two new pages; `lughac skill mistakes` prints one.

## ACCEPTANCE
- [ ] The audit's gaps are each taught on the page named; the overview's rules are current.
- [ ] `tests/skill.rs`, `tests/skill_library.rs`, `tests/skill_tasks.rs` pass locally; `cargo fmt --check` and clippy clean.
- [ ] Spec (§11 row 320, the change list), CLAUDE.md's after-shipping list and CHANGELOG updated.
