//! Header folders per target: `LUGHA_INCLUDE_<TARGET>` names folders
//! searched (`-I`) for the headers of a program's `[link] c` files, on
//! this machine's own target as on any other. The Android builds are in
//! `tests/android.rs`.

// Unix only: `cc` is run as on Unix.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use lugha::codegen::Target;
use lugha::link::target_libs::{Kind, variable};

/// A temporary folder holding a program whose C file includes
/// `answer.h`, found only in `headers/`; removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lugha-target-includes-{}-{n}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        for (name, text) in [
            (
                "main.la",
                "extern fun shim_answer(): i64;\nfun main(console: Console) { console.println(shim_answer()); }\n",
            ),
            ("lugha.toml", "[link]\nc = [\"shim.c\"]\n"),
            ("headers/answer.h", "#define ANSWER 42\n"),
            (
                "shim.c",
                "#include <answer.h>\nlong shim_answer(void) { return ANSWER; }\n",
            ),
        ] {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().expect("files sit in folders")).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Temp(dir)
    }

    /// `lughac run main.la` here, with the native target's header
    /// variable set to `value`, or unset.
    fn run(&self, value: Option<&std::ffi::OsStr>) -> Output {
        let name = variable(Kind::Include, Target::native().triple());
        let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
        command
            .args(["run", "main.la"])
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env_remove(&name);
        if let Some(value) = value {
            command.env(&name, value);
        }
        command.output().expect("lughac runs")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_header_found_through_the_variable_builds_and_runs() {
    let t = Temp::new();
    let out = t.run(Some(t.0.join("headers").as_os_str()));
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(0), "42\n"),
        "stderr: {}",
        text(&out.stderr)
    );
}

#[test]
fn without_the_variable_the_header_is_missing_with_no_hint() {
    let t = Temp::new();
    let out = t.run(None);
    let said = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(
        said.contains("E0330") && said.contains("answer.h"),
        "{said}"
    );
    // The target is this machine's: the hint is for foreign builds.
    assert!(!said.contains("LUGHA_INCLUDE_"), "{said}");
}

#[test]
fn a_folder_that_cant_be_searched_is_e0341_at_the_c_line() {
    let t = Temp::new();
    let name = variable(Kind::Include, Target::native().triple());
    let gone = t.0.join("no-such-folder");
    for value in [
        "headers".to_string(),
        gone.display().to_string(),
        format!("{}:", t.0.join("headers").display()),
    ] {
        let out = t.run(Some(std::ffi::OsStr::new(&value)));
        let said = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(
            said.contains("E0341") && said.contains(&name) && said.contains("c = [\"shim.c\"]"),
            "{value}: {said}"
        );
    }
}
