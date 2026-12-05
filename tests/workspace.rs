//! Workspaces end to end: two members of one workspace using git packages
//! from real `file://` repositories, sharing the lock beside the
//! workspace's manifest.

// Unix only, as the other tests over real `git` repositories.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temporary folder removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-ws-{}-{n}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir is writable");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository `name` whose module `name` has `n()` returning `n`,
/// tagged `v1.0.0`: its `file://` URL.
fn repository(t: &Temp, name: &str, n: i64) -> String {
    let repo = t.0.join("repos").join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(
        repo.join(format!("{name}.la")),
        format!("public fun n(): i64 = {n};\n"),
    )
    .unwrap();
    std::fs::write(repo.join("lib.la"), format!("public import {name};\n")).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["tag", "v1.0.0"]);
    format!("file://{}", repo.display())
}

/// A member `name` of the workspace in `root`, using the git packages
/// `uses` (name and URL) and printing the sum of their `n()`.
fn member(root: &Path, name: &str, uses: &[(&str, &str)]) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut manifest = String::from("[packages]\n");
    let mut main = String::new();
    for (package, url) in uses {
        manifest.push_str(&format!(
            "{package} = {{ git = \"{url}\", version = \"1\" }}\n"
        ));
        main.push_str(&format!("import {package}.{package};\n"));
    }
    let sum: Vec<String> = uses.iter().map(|(p, _)| format!("{p}.n()")).collect();
    main.push_str(&format!(
        "fun main(console: Console) {{ console.println({}); }}\n",
        sum.join(" + ")
    ));
    std::fs::write(dir.join("lugha.toml"), manifest).unwrap();
    std::fs::write(dir.join("main.la"), main).unwrap();
    dir.join("main.la")
}

fn lughac(t: &Temp, file: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(args)
        .arg(file)
        .env("LUGHA_CACHE", t.0.join("cache"))
        .output()
        .expect("lughac runs")
}

fn stdout(out: &Output) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn members_build_from_one_lock() {
    let t = Temp::new();
    let (geo, dots) = (repository(&t, "geo", 1), repository(&t, "dots", 20));
    let root = t.0.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("lugha.toml"),
        "[workspace]\nmembers = [\"a\", \"b\"]\n",
    )
    .unwrap();
    let a = member(&root, "a", &[("geo", &geo)]);
    let b = member(&root, "b", &[("geo", &geo), ("dots", &dots)]);
    assert_eq!(stdout(&lughac(&t, &a, &["run"])), "1\n");
    assert_eq!(stdout(&lughac(&t, &b, &["run"])), "21\n");
    let lock = std::fs::read_to_string(root.join("lugha.lock")).expect("the workspace's lock");
    assert!(lock.contains("geo =") && lock.contains("dots ="), "{lock}");
    assert!(!root.join("a/lugha.lock").exists() && !root.join("b/lugha.lock").exists());
    // Both build from it without fetching.
    assert_eq!(stdout(&lughac(&t, &a, &["run", "--offline"])), "1\n");
    assert_eq!(stdout(&lughac(&t, &b, &["run", "--offline"])), "21\n");
    // An update from `a` keeps `b`'s package.
    stdout(&lughac(&t, &a, &["update"]));
    let updated = std::fs::read_to_string(root.join("lugha.lock")).unwrap();
    assert!(updated.contains("dots ="), "{updated}");
    // A member's old lock is left alone, with a warning.
    std::fs::write(root.join("a/lugha.lock"), "[locked]\n").unwrap();
    let warned = lughac(&t, &a, &["check", "--offline"]);
    let err = String::from_utf8_lossy(&warned.stderr);
    assert!(warned.status.success() && err.contains("W0111"), "{err}");
    assert!(root.join("a/lugha.lock").exists());
}
