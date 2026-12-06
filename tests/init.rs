//! `lughac init` end to end: the program and library
//! layouts are created, then checked, run and tested, including the
//! `test/` folder; a second program beside the first; each refusal; kept
//! files.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// An empty temporary folder, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lugha-init-{}-{n}", std::process::id()));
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

/// `lughac <args>` run in `cwd`, with the temp folder as `$HOME` so the
/// manifest lookup is bounded the same way on every machine.
fn lughac(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .output()
        .expect("lughac runs")
}

/// The output, with paths spelled with `/` as Windows spells them with `\`.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\\', "/")
}

fn files(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("readable") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).expect("inside root");
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn a_program_is_created_checked_and_run() {
    let t = Temp::new();
    let out = lughac(&t.0, &t.0, &["init", "oyster"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "created oyster/lugha.toml\n\
         created oyster/src/lib.la\n\
         created oyster/src/greeting.la\n\
         created oyster/cmd/main.la\n\
         created oyster/test/oyster_test.la\n\
         created oyster/.gitignore\n\
         run it with: cd oyster && lughac run\n\
         test it with: lughac test oyster\n\
         tip: lughac skill --install teaches Claude Code Lugha\n"
    );
    assert_eq!(
        files(&t.0.join("oyster")),
        [
            ".gitignore",
            "cmd/main.la",
            "lugha.toml",
            "src/greeting.la",
            "src/lib.la",
            "test/oyster_test.la"
        ]
    );
    let manifest = std::fs::read_to_string(t.0.join("oyster/lugha.toml")).unwrap();
    assert!(
        manifest.contains("[package]\nname = \"oyster\"\nversion = \"0.1.0\"\nsource = \"src\"\n"),
        "{manifest}"
    );
    assert!(
        manifest.ends_with("\n[programs]\nmain = \"cmd/main.la\"\n"),
        "{manifest}"
    );
    // From inside the package, `lughac run` needs no file.
    let plain = lughac(&t.0.join("oyster"), &t.0, &["run"]);
    assert_eq!(
        text(&plain.stdout),
        "Hello, world, from oyster!\n",
        "{}",
        text(&plain.stderr)
    );
    let check = lughac(&t.0, &t.0, &["check", "oyster/cmd/main.la"]);
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stderr));
    assert_eq!(text(&check.stderr), "");
    let program = std::fs::read_to_string(t.0.join("oyster/cmd/main.la")).unwrap();
    assert!(program.contains("import oyster;\n"), "{program}");
    let run = lughac(&t.0, &t.0, &["run", "oyster/cmd/main.la"]);
    assert_eq!(
        text(&run.stdout),
        "Hello, world, from oyster!\n",
        "{}",
        text(&run.stderr)
    );
    assert_eq!(run.status.code(), Some(0));
    passes_its_test_and_is_formatted(&t, "oyster");
}

#[test]
fn a_second_program_is_one_more_file_in_cmd() {
    let t = Temp::new();
    let out = lughac(&t.0, &t.0, &["init", "notes"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let dir = t.0.join("notes");
    std::fs::write(
        dir.join("cmd/admin.la"),
        "import notes;\n\nfun main(console: Console) {\n    console.println(notes.hello(\"admin\"));\n}\n",
    )
    .unwrap();
    let manifest = std::fs::read_to_string(dir.join("lugha.toml")).unwrap();
    std::fs::write(
        dir.join("lugha.toml"),
        format!("{manifest}admin = \"cmd/admin.la\"\n"),
    )
    .unwrap();
    let run = lughac(&dir, &t.0, &["run", "admin"]);
    assert_eq!(
        text(&run.stdout),
        "Hello, admin, from notes!\n",
        "{}",
        text(&run.stderr)
    );
    // Each program builds to its name, in the target folder `.gitignore` names.
    for exe in ["main", "admin"] {
        let built = lughac(&dir, &t.0, &["build", exe]);
        assert_eq!(built.status.code(), Some(0), "{}", text(&built.stderr));
        let named = if cfg!(windows) {
            format!("{exe}.exe")
        } else {
            exe.to_string()
        };
        assert!(dir.join("target/debug").join(&named).is_file(), "{named}");
    }
    let ignored = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
    assert!(ignored.lines().any(|l| l == "/target/"), "{ignored}");
}

/// `lughac test` on the new package runs its one test, and `lughac fmt`
/// would change none of the files `init` wrote.
fn passes_its_test_and_is_formatted(t: &Temp, folder: &str) {
    let test = lughac(&t.0, &t.0, &["test", folder]);
    assert_eq!(test.status.code(), Some(0), "{}", text(&test.stderr));
    assert!(
        text(&test.stdout).contains("1 test: 1 passed, 0 failed"),
        "{}",
        text(&test.stdout)
    );
    let fmt = lughac(&t.0, &t.0, &["fmt", "--check", folder]);
    assert_eq!(fmt.status.code(), Some(0), "{}", text(&fmt.stdout));
    assert_eq!(text(&fmt.stdout), "");
}

#[test]
fn a_library_is_created_and_its_example_runs() {
    let t = Temp::new();
    let out = lughac(&t.0, &t.0, &["init", "shapes", "--lib"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "created shapes/lugha.toml\n\
         created shapes/src/lib.la\n\
         created shapes/examples/hello.la\n\
         created shapes/test/shapes_test.la\n\
         created shapes/.gitignore\n\
         run the example with: lughac run shapes/examples/hello.la\n\
         test it with: lughac test shapes\n\
         tip: lughac skill --install teaches Claude Code Lugha\n"
    );
    assert_eq!(
        files(&t.0.join("shapes")),
        [
            ".gitignore",
            "examples/hello.la",
            "lugha.toml",
            "src/lib.la",
            "test/shapes_test.la"
        ]
    );
    let run = lughac(&t.0, &t.0, &["run", "shapes/examples/hello.la"]);
    assert_eq!(
        text(&run.stdout),
        "Hello, world, from shapes!\n",
        "{}",
        text(&run.stderr)
    );
    // From inside the package too.
    let inside = lughac(&t.0.join("shapes"), &t.0, &["run", "examples/hello.la"]);
    assert_eq!(
        text(&inside.stdout),
        "Hello, world, from shapes!\n",
        "{}",
        text(&inside.stderr)
    );
    // The library module is checked through its example, and alone.
    let check = lughac(&t.0, &t.0, &["check", "shapes/examples/hello.la"]);
    assert_eq!(text(&check.stderr), "");
    let example = std::fs::read_to_string(t.0.join("shapes/examples/hello.la")).unwrap();
    assert!(example.contains("import shapes;\n"), "{example}");
    let alone = lughac(&t.0.join("shapes"), &t.0, &["check", "src/lib.la"]);
    assert_eq!(text(&alone.stderr), "");
    passes_its_test_and_is_formatted(&t, "shapes");
    // From inside the package, with no path.
    let inside = lughac(&t.0.join("shapes"), &t.0, &["test"]);
    assert_eq!(inside.status.code(), Some(0), "{}", text(&inside.stderr));
}

#[test]
fn the_current_folder_gives_the_name() {
    let t = Temp::new();
    let dir = t.0.join("glowworm");
    std::fs::create_dir(&dir).unwrap();
    let out = lughac(&dir, &t.0, &["init"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "created lugha.toml\n\
         created src/lib.la\n\
         created src/greeting.la\n\
         created cmd/main.la\n\
         created test/glowworm_test.la\n\
         created .gitignore\n\
         run it with: lughac run\n\
         test it with: lughac test\n\
         tip: lughac skill --install teaches Claude Code Lugha\n"
    );
    let test = lughac(&dir, &t.0, &["test"]);
    assert_eq!(test.status.code(), Some(0), "{}", text(&test.stderr));
    let manifest = std::fs::read_to_string(dir.join("lugha.toml")).unwrap();
    assert!(manifest.contains("name = \"glowworm\""), "{manifest}");
    // `.` names the same folder.
    let again = Temp::new();
    let dot = again.0.join("firefly");
    std::fs::create_dir(&dot).unwrap();
    let out = lughac(&dot, &again.0, &["init", "."]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let manifest = std::fs::read_to_string(dot.join("lugha.toml")).unwrap();
    assert!(manifest.contains("name = \"firefly\""), "{manifest}");
}

#[test]
fn name_overrides_the_folder() {
    let t = Temp::new();
    let out = lughac(&t.0, &t.0, &["init", "my-shell", "--name", "my_shell"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let manifest = std::fs::read_to_string(t.0.join("my-shell/lugha.toml")).unwrap();
    assert!(manifest.contains("name = \"my_shell\""), "{manifest}");
    let run = lughac(&t.0, &t.0, &["run", "my-shell/cmd/main.la"]);
    // The program's test is named after the package, not the folder.
    assert!(t.0.join("my-shell/test/my_shell_test.la").is_file());
    assert_eq!(
        text(&run.stdout),
        "Hello, world, from my_shell!\n",
        "{}",
        text(&run.stderr)
    );
    let lib = lughac(&t.0, &t.0, &["init", "geo-lib", "--lib", "--name", "geo"]);
    assert_eq!(lib.status.code(), Some(0), "{}", text(&lib.stderr));
    let run = lughac(&t.0, &t.0, &["run", "geo-lib/examples/hello.la"]);
    assert_eq!(
        text(&run.stdout),
        "Hello, world, from geo!\n",
        "{}",
        text(&run.stderr)
    );
    // The library's test is named after the package, not the folder.
    assert!(t.0.join("geo-lib/test/geo_test.la").is_file());
    passes_its_test_and_is_formatted(&t, "geo-lib");
}

#[test]
fn an_existing_manifest_stops_it_before_anything_is_written() {
    let t = Temp::new();
    let dir = t.0.join("app");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("lugha.toml"), "[packages]\n").unwrap();
    let out = lughac(&t.0, &t.0, &["init", "app"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "error: `app` already has a lugha.toml\n");
    assert_eq!(files(&dir), ["lugha.toml"]);
    assert_eq!(
        std::fs::read_to_string(dir.join("lugha.toml")).unwrap(),
        "[packages]\n"
    );
}

#[test]
fn a_name_that_isnt_an_identifier_is_refused_with_a_hint() {
    let t = Temp::new();
    let out = lughac(&t.0, &t.0, &["init", "my-shell"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        text(&out.stderr),
        "error: `my-shell` isn't a valid package name\n  \
         = help: try `lughac init my-shell --name my_shell`\n"
    );
    assert!(!t.0.join("my-shell").exists());
    // A name starting with a digit gets a leading `_`.
    let out = lughac(&t.0, &t.0, &["init", "2d"]);
    assert!(
        text(&out.stderr).contains("--name _2d"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn keywords_and_std_are_refused() {
    let t = Temp::new();
    for name in ["fun", "i64", "std"] {
        let out = lughac(&t.0, &t.0, &["init", "--lib", "--name", name, "pkg"]);
        assert_eq!(out.status.code(), Some(2), "{name}");
        assert!(
            text(&out.stderr).starts_with(&format!("error: `{name}` isn't a valid package name")),
            "{}",
            text(&out.stderr)
        );
        assert!(!t.0.join("pkg").exists(), "{name}");
    }
}

#[test]
fn existing_files_are_kept_byte_for_byte() {
    let t = Temp::new();
    let dir = t.0.join("tool");
    std::fs::create_dir_all(dir.join("cmd")).unwrap();
    std::fs::write(dir.join(".gitignore"), "mine\n").unwrap();
    std::fs::write(
        dir.join("cmd/main.la"),
        "fun main(console: Console) { console.println(\"mine\"); }\n",
    )
    .unwrap();
    std::fs::create_dir(dir.join("test")).unwrap();
    std::fs::write(dir.join("test/tool_test.la"), "// mine\n").unwrap();
    let out = lughac(&t.0, &t.0, &["init", "tool"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "created tool/lugha.toml\n\
         created tool/src/lib.la\n\
         created tool/src/greeting.la\n\
         kept    tool/cmd/main.la (already exists)\n\
         kept    tool/test/tool_test.la (already exists)\n\
         kept    tool/.gitignore (already exists)\n\
         run it with: cd tool && lughac run\n\
         test it with: lughac test tool\n\
         tip: lughac skill --install teaches Claude Code Lugha\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("test/tool_test.la")).unwrap(),
        "// mine\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(".gitignore")).unwrap(),
        "mine\n"
    );
    let run = lughac(&t.0, &t.0, &["run", "tool/cmd/main.la"]);
    assert_eq!(text(&run.stdout), "mine\n");
}

#[test]
fn an_unwritable_folder_is_exit_2_with_the_system_message() {
    let t = Temp::new();
    // A file where the folder should be: creating `src/` inside it fails.
    std::fs::write(t.0.join("blocked"), "").unwrap();
    let out = lughac(&t.0, &t.0, &["init", "blocked"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).starts_with("error: cannot create `blocked"),
        "{}",
        text(&out.stderr)
    );
}
