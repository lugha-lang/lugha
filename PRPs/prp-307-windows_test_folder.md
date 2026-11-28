## FEATURE: A test's own folder is writable on Windows — milestone 290

## OBJECTIVE

On Windows, a plain `@test` that takes `Dir` and writes its fresh folder passes, as it does on Linux and macOS:

```lugha
@test
fun counts_lines_in_a_fresh_folder(dir: Dir) {
    dir.write_file("notes.txt", "a\nb\n").unwrap();
    assert_eq(dir.read_file("notes.txt").unwrap().lines().len, 2);
}
```

```
> lughac test
test main.counts_lines_in_a_fresh_folder ... ok
```

Today it fails with `unwrap on Err: "Permission denied"`: lockdown drops a test without `Fs` to Low integrity, and a Low process can't write the Medium folder `lughac test` made for it. Nothing else changes: without `Fs`, every other file stays read-only.

## CONTEXT

- **Read first:** `runtime/os/windows/lockdown.c` (the Low integrity drop), `runtime/os/linux/lockdown.c` (`LOCK_TEST_DIR`: Landlock lets a test write beneath `LUGHA_TEST_DIR`), `src/driver/test.rs` (`run_one`: makes the folder, sets `LUGHA_TEST_DIR`, removes the folder afterwards), `src/check/entry.rs` (`lockdown_kinds`: bit 16 when the entry takes `Dir`), `tests/test_capabilities.rs` (two `Dir`-writing tests compiled for Unix only, saying why).
- **Spec:** §6's process lockdown ("Landlock … a test's own folder, read and written"; Windows: "Without `Fs`, files are read-only … writes only where Windows labels a folder Low"); §9's test running (`LUGHA_TEST_DIR`, a fresh folder per test). This makes Windows match Linux's stated rule; the Windows sentence gains the exception.
- **Decisions:** none open. Security-sensitive (process lockdown, `runtime/os/*/lockdown.c`): needs the user's review.

## REQUIREMENTS

### Must Do
- On Windows, when the entry takes `Dir` but not `Fs` (bits 16 set, 1 clear) and `LUGHA_TEST_DIR` is set, lockdown labels that folder Low integrity **before** the token drops, so the test (and programs it starts) can create, write, rename and remove files and folders beneath it. Every other place stays read-only.
- The folder is labelled only if it is: an absolute path; a directory, opened without following a reparse point (not a junction or link); and empty. Anything else leaves it unlabelled, and the test's writes fail as today.
- The label goes on through the open handle (no second lookup by path), with no-write-up and inheritance to what is created beneath.
- `LUGHA_LOCKDOWN=report` says what happened to the folder: `test folder writable`, or `test folder not writable (<why>)`.
- The three `tests/test_capabilities.rs` tests gated "Unix only for now: Low integrity…" run on Windows again, except the one using `ln -s` (Git Bash copies instead of linking, a platform difference that stays); the skill's `tasks/testing.md` example is no longer skipped on Windows.

### Must NOT Do
- Never label anything but that one folder; never raise the token, or leave Low for any part of the process.
- Never act without bit 16 (a test that doesn't take `Dir` gets nothing new), or with `Fs` (not lowered, nothing to do).
- No Rust `unsafe`, no new crate: lughac itself doesn't change.
- Not the `Proc` half (programs started by a Low process are Low, and Git Bash's MSYS tools can't start there): that is the stated rule, "started programs run at Low too", not a bug; see DECIDED HERE.

## DESIGN

- **Where:** `runtime/os/windows/lockdown.c` only, a new `lock_test_folder(void)` called from `lugha_rt_lockdown` before `lock_low_integrity`, as Linux's runtime reads `LUGHA_TEST_DIR` in its own lockdown. A Medium process may lower the label of a folder it owns; `lughac test` made it, as the same user.
- **How:** `CreateFileW` on the UTF-16 path with `READ_CONTROL | WRITE_OWNER | FILE_LIST_DIRECTORY`, `FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT`; `GetFileInformationByHandle`: a directory and not a reparse point; emptiness by `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)` (only `.` and `..`); then `SetSecurityInfo(handle, SE_FILE_OBJECT, LABEL_SECURITY_INFORMATION, …)` with a SACL of one `SYSTEM_MANDATORY_LABEL_ACE`: the Low SID, `SYSTEM_MANDATORY_LABEL_NO_WRITE_UP`, `OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE`. Links `advapi32` (already linked for the token).
- **Why empty:** a Low label on a folder holding files would let Low processes add beside them, and in some cases remove them; `lughac test` always hands over a fresh, empty folder, so anything else is a misuse refused.
- **Why it's safe to trust the variable:** whoever sets `LUGHA_TEST_DIR` already runs code as this user at Medium integrity, and could label a folder themselves; the label leaves with the folder, which `lughac test` removes after the test.
- **Report:** `lockdown: processes refused, files read-only, test folder writable, network not limited; …`; when it can't: `test folder not writable (not empty)`, `(a link)`, `(not a folder)`, `(Windows refused: error N)`.

## TESTS
- [ ] `tests/test_capabilities.rs`: `plain_tests_get_stand_ins_and_integration_tests_wait_for_the_flag` and `each_test_gets_its_own_folder_removed_afterwards_even_on_failure` run on Windows too (their `#[cfg(unix)]` dropped); `a_test_folder_is_confined_by_the_kernel_even_against_its_own_links` stays Unix only (`ln -s`). Its constant `TESTS` likewise.
- [ ] `tests/skill.rs`: the `tasks/testing.md` skip removed (the `env-and-processes.md` one stays: `Proc` without `Fs`).
- [ ] A Windows-only test in `tests/test_capabilities.rs`: a plain test taking `Dir` run with `LUGHA_LOCKDOWN=report` shows `test folder writable`.
- [ ] The refusals, by hand on CI (no test can reach them: `lughac test` always hands over a fresh folder, and its executable is removed with its temporary folder): the test executable, copied out while `lughac test` ran, started directly on a folder holding a file (`test folder not writable (not empty)`, the write refused) and on a junction (`(a link)`, not labelled). Done 2026-11-28 on both CPUs.
- [ ] Linux and macOS unchanged: `tests/lockdown.rs`, `tests/test_capabilities.rs`.
- [ ] Verified on CI's "lughac on Windows" jobs (started by hand), both CPUs, and the Windows suite jobs.

## ACCEPTANCE
- [ ] The OBJECTIVE's test passes under `lughac test` on Windows x64 and ARM64.
- [ ] Without `Fs`, a test still can't write outside its folder (an existing test's check, now on Windows).
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Spec §6's Windows lockdown sentence names the test folder; CHANGELOG; TODO's entry removed; `known.txt`, BUGS and PRP-306's note updated where they mention it.

## DECIDED HERE (for review)

1. **The runtime labels the folder, not lughac.** It mirrors Linux, where the runtime opens `LUGHA_TEST_DIR` in its own lockdown; doing it in `lughac test` would need Rust `unsafe` and a Windows API crate, or running `icacls` per test.
2. **Only an empty, real folder** (not a link, not a junction), checked and labelled through one handle, so nothing can swap it between the check and the label.
3. **The `Proc` half stays as it is.** Programs a Low process starts are Low by the stated rule (started programs inherit every limit, as Landlock's do on Linux). Git Bash's tools failing at Low is MSYS's limitation; Windows' own programs run. The examples that use Git Bash's tools stay skipped on Windows, each saying why.
4. **Milestone 290**, the next unused.
