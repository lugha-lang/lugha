//! `[programs]` end to end: `lughac run`, `build`, `check` and `facts`
//! without a file, or with a program's name, from a package's folder.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temporary folder removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-progs-{}-{n}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).expect("temp dir is writable");
        Temp(dir)
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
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

/// A package `shop` with programs `server` (the default) and `admin`.
fn shop() -> Temp {
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"shop\"\n\n[programs]\nserver = \"cmd/server.la\"\nadmin = \"cmd/admin.la\"\n",
    );
    t.write(
        "cmd/server.la",
        "fun main(console: Console) {\n    console.println(\"server\");\n}\n",
    );
    t.write(
        "cmd/admin.la",
        "fun main(args: string[], console: Console) {\n    console.println(\"admin {args.len}\");\n}\n",
    );
    t
}

#[test]
fn run_takes_the_default_or_a_name_from_any_folder_of_the_package() {
    let t = shop();
    let run = lughac(&t.0, &["run"]);
    assert_eq!(text(&run.stdout), "server\n", "{}", text(&run.stderr));
    // The program's arguments follow `--`: one more than without them.
    let count = |o: &Output| -> usize {
        let out = text(&o.stdout);
        let n = out
            .trim()
            .strip_prefix("admin ")
            .and_then(|n| n.parse().ok());
        n.unwrap_or_else(|| panic!("{out}: {}", text(&o.stderr)))
    };
    let plain = count(&lughac(&t.0, &["run", "admin"]));
    assert_eq!(
        count(&lughac(&t.0, &["run", "admin", "--", "--dry"])),
        plain + 1
    );
    assert_eq!(count(&lughac(&t.0.join("cmd"), &["run", "admin"])), plain);
    assert_eq!(count(&lughac(&t.0, &["run", "cmd/admin.la"])), plain);
}

#[test]
fn build_names_the_output_after_the_program() {
    let t = shop();
    let built = lughac(&t.0, &["build", "admin"]);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let exe = if cfg!(windows) { "admin.exe" } else { "admin" };
    assert!(t.0.join("target/debug").join(exe).is_file());
    for command in ["check", "facts"] {
        let out = lughac(&t.0, &[command]);
        assert!(out.status.success(), "{command}: {}", text(&out.stderr));
    }
}

#[test]
fn an_unknown_name_is_a_usage_error_listing_the_programs() {
    let t = shop();
    let out = lughac(&t.0, &["run", "reports"]);
    assert_eq!(out.status.code(), Some(2));
    let err = text(&out.stderr);
    assert!(
        err.contains("no program `reports`") && err.contains("server, admin"),
        "{err}"
    );
}

#[test]
fn a_listed_file_that_is_missing_is_e0322() {
    let t = shop();
    std::fs::remove_file(t.0.join("cmd/server.la")).unwrap();
    let out = lughac(&t.0, &["run"]);
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    assert!(
        err.contains("E0322") && err.contains("server = \"cmd/server.la\""),
        "{err}"
    );
}
