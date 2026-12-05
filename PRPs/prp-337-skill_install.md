## FEATURE: `lughac skill --install` puts the skill where Claude Code finds it, for the user or for one project; a milestone of v18 (321)

**Status:** draft 2026-12-05, for review. Asked for by the user (2026-12-05): "can it also be installed automatically without the user having to upload to claude.ai".

## OBJECTIVE
One command, and Claude Code knows Lugha in every project:

```text
$ lughac skill --install
wrote /home/ann/.claude/skills/lugha (the skill for lughac 0.18.40)
$ lughac skill --install --project
wrote /home/ann/code/shop/.claude/skills/lugha (the skill for lughac 0.18.40)
```

After upgrading `lughac`, running it again replaces the old copy. claude.ai can't be installed into from a machine; `--export` stays for uploading there.

## CONTEXT
- **Read first:** `src/driver/skill.rs` (`export`), `src/driver/cli.rs` (`SkillRequest`), `tests/skill.rs` (`skill_exports_a_folder_once`); PRP-336 (the version marker in `SKILL.md`); where Claude Code reads skills: `~/.claude/skills/<name>/SKILL.md` for the user, `<project>/.claude/skills/<name>/SKILL.md` for a project.
- **Creates:** tests in `tests/skill.rs`.
- **Changes:** `lughac skill`'s options; `tools/lughac.md` (PRP-336's page) and README's command table; the spec (the `skill` command's row, §11 row 321, the change list); CHANGELOG.
- **Decisions:** none open. Depends on PRP-336 (the version in the installed `SKILL.md`).

## REQUIREMENTS

### Must Do
- **`--install`** writes the whole skill (as `--export` does) into `$HOME/.claude/skills/lugha/` (`%USERPROFILE%` on Windows); **`--install --project`** into `./.claude/skills/lugha/`, the current folder being the project.
- **Replacing an old copy:** a folder there that holds a Lugha skill (its `SKILL.md` has `name: lugha`) is replaced: its files removed, the new ones written. Anything else at that path (no `SKILL.md`, or another `name`) is left alone and the command fails: "`<path>` holds something that isn't the Lugha skill; move it away first".
- **The message** names the folder and the version, and when it replaced a copy for another version, that version: `replaced the skill for lughac 0.18.39`.
- **Errors** (no home folder, a folder that can't be written) are exit 2 with the reason, as `--export`'s are.
- **`--install` with `--export`, a page, `--list` or `--search`** is a usage error (exit 2); `--project` without `--install` too.
- **`lughac init`** prints one line after what it made: `tip: lughac skill --install teaches Claude Code Lugha`.

### Must NOT Do
- **Installing on its own** (from the release downloads, `lughac init`, the VS Code extension or any other command): writing into a home folder is the user's call, each time.
- **Pages served live** (a `SKILL.md` that runs `lughac skill <page>` for each page): an installed copy is the whole skill, readable without running anything; re-installing after an upgrade keeps it current, and the version in it says which it is.
- **Other assistants' folders** (Cursor, Codex, …): their formats differ; `--export DIR` serves them.
- **claude.ai:** nothing on a machine installs there.

## DESIGN
- **Where:** the home folder from `HOME` (or `USERPROFILE` on Windows), required absolute; `--project` from the current folder. The rest of the path is fixed: `.claude/skills/lugha`.
- **Replacing safely:** read `SKILL.md`'s `name` first; only `lugha` is replaced. The old files are removed by walking the folder (files, then folders), never following a link out of it: a symbolic link inside is removed as a link. The new copy is written into `lugha.new` beside it, then the old folder removed and the new renamed, so a failure halfway leaves the old copy or the new one, never half of each.
- **Security** (for the user's review: lughac writes and removes files outside the program's folder): only under `<home>/.claude/skills/lugha` or `./.claude/skills/lugha`; only replaces a folder whose `SKILL.md` names `lugha`; never follows links when removing; the path comes from the environment and the current folder, not from arguments.
- **Diagnostics:** none (CLI errors, exit 2). **Breaking:** none.
- **Decisions made in discovery (mine, for review):**
  1. **A whole copy, not a live pointer to `lughac skill`:** a skill is read as files; the version marker says how old it is.
  2. **Replace only what is recognisably ours:** the `name: lugha` check guards a folder someone else made at that path.
  3. **A tip from `init`, never an install:** discoverable without writing outside the project unasked.

## TESTS
- [ ] `tests/skill.rs`: `--install` with `HOME` set to a temporary folder writes every page under `.claude/skills/lugha/`; run again it replaces the copy (a stale page from an older copy is gone); a folder there without a Lugha `SKILL.md` is left as it was and the command fails; `--install --project` writes under the current folder; a symbolic link inside an old copy is removed, its target untouched; `HOME` unset or relative fails with exit 2; `--project` alone and `--install --export x` are usage errors.
- [ ] `lughac init` prints the tip (`tests/init.rs`).

## ACCEPTANCE
- [ ] The OBJECTIVE's two commands work as shown, the message naming the version.
- [ ] `cargo fmt --check` and clippy clean; `tests/skill.rs` and `tests/init.rs` pass.
- [ ] `tools/lughac.md`, README, the spec (the command row, §11 row 321, the change list) and CHANGELOG updated.
