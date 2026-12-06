//! `lughac diff` end to end: a package in a real git repository, compared
//! at a tag, at another commit and with the files on disk.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temporary git repository removed on drop.
struct Repo(PathBuf);

impl Repo {
    /// A repository holding package `shop`, committed and tagged `v0.1.0`;
    /// `None` when `git` can't be run here.
    fn new() -> Option<Repo> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-diff-{}-{n}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir is writable");
        let repo = Repo(dir);
        if !repo.git(&["init", "-q"]).status.success() {
            return None;
        }
        repo.write(
            "lugha.toml",
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nsource = \"src\"\n",
        );
        repo.write(
            "src/lib.la",
            "public import geometry;\npublic import util;\n",
        );
        repo.write(
            "src/geometry.la",
            "public struct Point { public x: i64, public y: i64 }\n\n\
             public fun area(w: i64, h: i64): i64 {\n    // the area\n    w * h\n}\n\n\
             public fun twice(p: Point): i64 = area(p.x, 2);\n",
        );
        repo.write(
            "src/util.la",
            "public fun trim(s: string): string = s;\n\n\
             public fun old_parse(s: string): i64 = 1;\n\n\
             public fun say(c: Console) {}\n\n\
             public fun greet(c: Console) {\n    say(c);\n}\n",
        );
        repo.commit("v0.1.0");
        Some(repo)
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Runs `git` here, free of the user's and the system's settings.
    fn git(&self, args: &[&str]) -> Output {
        Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(&self.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap_or_else(|e| Output {
                status: failed(),
                stdout: Vec::new(),
                stderr: e.to_string().into_bytes(),
            })
    }

    /// Commits every file and tags the commit `tag`.
    fn commit(&self, tag: &str) {
        for args in [
            &["add", "lugha.toml", "src"][..],
            &["commit", "-q", "-m", tag],
            &["tag", tag],
        ] {
            let out = self.git(args);
            assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
        }
    }

    /// The working tree's state, to see that `lughac diff` left it alone.
    fn status(&self) -> String {
        text(&self.git(&["status", "--porcelain", "--ignored"]).stdout)
    }

    /// The edits after `v0.1.0`: `Point` gains `z`, `area`'s parameters
    /// are renamed and its comment gone, `twice` changes a literal, `trim`
    /// becomes `strip`, `old_parse` goes, `say` prints and `shout` comes.
    fn edit(&self) {
        self.write(
            "src/geometry.la",
            "public struct Point { public x: i64, public y: i64, public z: i64 }\n\n\
             public fun area(width: i64, height: i64): i64 {\n    width * height\n}\n\n\
             public fun twice(p: Point): i64 = area(p.x, 3);\n",
        );
        self.write(
            "src/util.la",
            "public fun strip(s: string): string = s;\n\n\
             public fun say(c: Console) {\n    c.println(\"hi\");\n}\n\n\
             public fun greet(c: Console) {\n    say(c);\n}\n\n\
             public fun shout(c: Console) {\n    say(c);\n}\n",
        );
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn failed() -> std::process::ExitStatus {
    std::os::unix::process::ExitStatusExt::from_raw(1 << 8)
}

#[cfg(windows)]
fn failed() -> std::process::ExitStatus {
    std::os::windows::process::ExitStatusExt::from_raw(1)
}

fn lughac(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("lughac runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\\', "/")
}

/// The report's line for `key`, its spaces squeezed.
fn line(report: &str, key: &str) -> String {
    report
        .lines()
        .find(|l| l.split_whitespace().nth(1) == Some(key))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|| panic!("no line for {key} in:\n{report}"))
}

#[test]
fn the_working_files_against_a_tag() {
    let Some(repo) = Repo::new() else { return };
    repo.edit();
    let before = repo.status();
    let out = lughac(&repo.0, &["diff", "v0.1.0"]);
    let report = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{report}{}", text(&out.stderr));
    assert!(report.starts_with("shop 0.1.0 (v0.1.0, "), "{report}");
    assert!(report.contains("→ 0.1.0 (working files)"), "{report}");
    assert_eq!(
        line(&report, "shop.geometry.Point"),
        "changed shop.geometry.Point src/geometry.la:1 struct signature: breaking: \
         gained field z: i64: its literals outside shop no longer compile"
    );
    assert_eq!(
        line(&report, "shop.geometry.twice"),
        "changed shop.geometry.twice src/geometry.la:7 fun body"
    );
    assert_eq!(
        line(&report, "shop.util.trim"),
        "renamed shop.util.trim → shop.util.strip src/util.la:1 body unchanged; breaking"
    );
    assert!(line(&report, "shop.util.old_parse").ends_with("fun; breaking"));
    assert!(line(&report, "shop.util.shout").ends_with("fun; minor"));
    // Renamed parameters and a removed comment change nothing.
    assert!(!report.contains("shop.geometry.area"), "{report}");
    // `greet` is the same, but now reaches the console through `say`.
    assert!(line(&report, "shop.util.greet").starts_with("changed "));
    assert!(report.contains("now uses Console"), "{report}");
    // Every API change sits on its definition's line.
    assert!(!report.contains("also in the API"), "{report}");
    assert!(report.trim_end().ends_with("; breaking"), "{report}");
    assert_eq!(repo.status(), before, "the working tree is untouched");
}

#[test]
fn json_names_each_change() {
    let Some(repo) = Repo::new() else { return };
    repo.edit();
    let out = lughac(&repo.0, &["diff", "v0.1.0", "--json"]);
    let report = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(report.trim_start().starts_with('{'), "{report}");
    for part in [
        "\"verdict\":\"breaking\"",
        "\"renamed\":1",
        "\"commit\":\"",
        "\"name\":\"shop.util.trim\"",
        "\"to\":\"shop.util.strip\"",
        "\"kind\":\"renamed\"",
    ] {
        assert!(
            report.replace(": ", ":").contains(part),
            "{part} in {report}"
        );
    }
}

#[test]
fn two_revisions_compare_without_the_working_files() {
    let Some(repo) = Repo::new() else { return };
    repo.edit();
    repo.commit("v0.2.0");
    // A change on disk only: neither revision has it.
    repo.write("src/extra.la", "public fun extra(): i64 = 1;\n");
    let out = lughac(&repo.0, &["diff", "v0.1.0", "HEAD"]);
    let report = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(report.contains("(HEAD, "), "{report}");
    assert!(report.contains("shop.util.shout"), "{report}");
    assert!(!report.contains("extra"), "{report}");
}

#[test]
fn a_revision_git_doesnt_know_or_lughac_refuses_is_a_usage_error() {
    let Some(repo) = Repo::new() else { return };
    let unknown = lughac(&repo.0, &["diff", "v9.9.9"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(text(&unknown.stderr).contains("`v9.9.9` is not a commit"));
    let refused = lughac(&repo.0, &["diff", "HEAD:src"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(text(&refused.stderr).contains("is not a revision lughac reads"));
}

#[test]
fn a_side_that_doesnt_check_is_named() {
    let Some(repo) = Repo::new() else { return };
    repo.write("src/util.la", "public fun broken(): i64 = \"no\";\n");
    let out = lughac(&repo.0, &["diff", "v0.1.0"]);
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    assert!(err.contains("at working files:"), "{err}");
    assert!(err.contains("src/util.la"), "{err}");
}

#[test]
fn outside_a_package_is_a_usage_error() {
    let Some(repo) = Repo::new() else { return };
    std::fs::create_dir_all(repo.0.join("empty")).unwrap();
    std::fs::remove_file(repo.0.join("lugha.toml")).unwrap();
    let out = lughac(&repo.0.join("empty"), &["diff", "v0.1.0"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("folder with a `lugha.toml`"));
}

#[test]
fn a_folder_ending_in_a_slash_is_a_side() {
    let Some(repo) = Repo::new() else { return };
    repo.write(
        "old/lugha.toml",
        "[package]\nname = \"shop\"\nversion = \"0.0.9\"\nsource = \"src\"\n",
    );
    repo.write("old/src/lib.la", "public import util;\n");
    repo.write(
        "old/src/util.la",
        "public fun trim(s: string): string = s;\n",
    );
    let out = lughac(&repo.0, &["diff", "old/"]);
    let report = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        report.starts_with("shop 0.0.9 (old/) → 0.1.0 (working files)"),
        "{report}"
    );
    assert!(
        line(&report, "shop.geometry.Point").starts_with("added "),
        "{report}"
    );
}
