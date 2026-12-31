//! A package's target folder end to end: `build` and `run` write into
//! `target/debug` or `target/release`, and reuse a build when nothing it
//! read changed; `-o` and lone files build as before.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

/// A temporary folder removed on drop, a git checkout's top so the
/// manifest lookup stops there.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-target-{}-{n}", std::process::id()));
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

/// `name` as the system names an executable.
fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

const MAIN: &str = "fun main(console: Console) {\n    console.println(\"one\");\n}\n";

/// A package `shop` whose one program, `main`, prints `one`.
fn shop() -> Temp {
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"shop\"\n\n[programs]\nmain = \"cmd/main.la\"\n",
    );
    t.write("cmd/main.la", MAIN);
    t
}

#[test]
fn build_writes_into_target_debug_and_then_reuses_it() {
    let t = shop();
    let built = lughac(&t.0, &["build"]);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let out = t.0.join("target/debug").join(exe("main"));
    assert!(out.is_file());
    assert!(
        !t.0.join(exe("main")).exists(),
        "nothing beside the sources"
    );
    let first = modified(&out);
    let again = lughac(&t.0, &["build"]);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(
        text(&again.stderr).contains(&format!("target/debug/{} is up to date", exe("main"))),
        "{}",
        text(&again.stderr)
    );
    assert_eq!(modified(&out), first, "a fresh build isn't redone");
    // A changed source builds again.
    t.write("cmd/main.la", &MAIN.replace("one", "two"));
    let changed = lughac(&t.0, &["build"]);
    assert!(!text(&changed.stderr).contains("up to date"));
    let ran = Command::new(&out).output().unwrap();
    assert_eq!(text(&ran.stdout), "two\n");
}

#[test]
fn release_builds_sit_beside_debug_ones() {
    let t = shop();
    for args in [&["build"][..], &["build", "-O2"]] {
        let built = lughac(&t.0, args);
        assert!(built.status.success(), "{}", text(&built.stderr));
    }
    assert!(t.0.join("target/debug").join(exe("main")).is_file());
    assert!(t.0.join("target/release").join(exe("main")).is_file());
}

#[test]
fn run_builds_once_and_runs_every_time() {
    let t = shop();
    let first = lughac(&t.0, &["run"]);
    assert_eq!(text(&first.stdout), "one\n", "{}", text(&first.stderr));
    let out = t.0.join("target/debug").join(exe("main"));
    let built = modified(&out);
    let second = lughac(&t.0, &["run"]);
    assert_eq!(text(&second.stdout), "one\n", "{}", text(&second.stderr));
    assert_eq!(modified(&out), built, "the second run reuses the build");
    // A build-time variable changes the build; a run-time one doesn't.
    let checked = Command::new(env!("CARGO_BIN_EXE_lughac"))
        .arg("run")
        .env("LUGHA_WORKERS", "1")
        .current_dir(&t.0)
        .output()
        .unwrap();
    assert_eq!(text(&checked.stdout), "one\n");
    assert_eq!(modified(&out), built, "LUGHA_WORKERS is only read running");
}

#[test]
fn each_route_builds_into_target_and_switching_routes_builds_again() {
    let t = shop();
    let up_to_date = format!("target/debug/{} is up to date", exe("main"));
    let first = lughac(&t.0, &["build", "--via=mir"]);
    assert!(first.status.success(), "{}", text(&first.stderr));
    let again = lughac(&t.0, &["build", "--via=mir"]);
    assert!(
        text(&again.stderr).contains(&up_to_date),
        "{}",
        text(&again.stderr)
    );
    // The other route's output is never the one reused.
    let other = lughac(&t.0, &["build", "--via=ast"]);
    assert!(other.status.success(), "{}", text(&other.stderr));
    assert!(
        !text(&other.stderr).contains("up to date"),
        "{}",
        text(&other.stderr)
    );
    let ran = lughac(&t.0, &["run", "--via=mir"]);
    assert_eq!(text(&ran.stdout), "one\n", "{}", text(&ran.stderr));
}

#[test]
fn an_output_path_and_a_lone_file_build_as_before() {
    let t = shop();
    let named = lughac(&t.0, &["build", "-o", "server"]);
    assert!(named.status.success(), "{}", text(&named.stderr));
    assert!(t.0.join("server").is_file());
    assert!(!t.0.join("target").exists(), "-o writes only where it says");
    let lone = Temp::new();
    lone.write("prog.la", MAIN);
    let built = lughac(&lone.0, &["build", "prog.la"]);
    assert!(built.status.success(), "{}", text(&built.stderr));
    assert!(lone.0.join(exe("prog")).is_file());
    assert!(!lone.0.join("target").exists());
}

#[test]
fn a_file_in_a_package_builds_under_its_stem() {
    let t = shop();
    t.write("cmd/admin.la", MAIN);
    let built = lughac(&t.0.join("cmd"), &["build", "admin.la"]);
    assert!(built.status.success(), "{}", text(&built.stderr));
    assert!(t.0.join("target/debug").join(exe("admin")).is_file());
}

/// A package whose `[link]` C file includes `factor.h`: a changed header
/// builds again, though no Lugha file changed.
#[cfg(unix)]
#[test]
fn a_link_header_is_an_input() {
    let t = Temp::new();
    t.write(
        "lugha.toml",
        "[package]\nname = \"shim\"\n\n[programs]\nmain = \"main.la\"\n\n[link]\nc = [\"shim.c\"]\ninclude = [\"inc\"]\n",
    );
    t.write("inc/factor.h", "#define FACTOR 2\n");
    t.write(
        "shim.c",
        "#include \"factor.h\"\nlong shim_times(long x) { return x * FACTOR; }\n",
    );
    t.write(
        "main.la",
        "extern fun shim_times(x: i64): i64;\nfun main(console: Console) { console.println(shim_times(21)); }\n",
    );
    let run = |t: &Temp| {
        Command::new(env!("CARGO_BIN_EXE_lughac"))
            .args(["build"])
            .env("LUGHA_CACHE", t.0.join("cache"))
            .current_dir(&t.0)
            .output()
            .unwrap()
    };
    let out = t.0.join("target/debug/main");
    let first = run(&t);
    assert!(first.status.success(), "{}", text(&first.stderr));
    let again = run(&t);
    assert!(
        text(&again.stderr).contains("up to date"),
        "{}",
        text(&again.stderr)
    );
    t.write("inc/factor.h", "#define FACTOR 3\n");
    let changed = run(&t);
    assert!(!text(&changed.stderr).contains("up to date"));
    assert_eq!(text(&Command::new(&out).output().unwrap().stdout), "63\n");
}
