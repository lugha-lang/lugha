//! Picking a command's file, over in-memory files read from the current
//! folder `/w/pkg` (or another).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::{Refusal, pick};
use crate::driver::pipeline::Failure;
use crate::modules::layout::LoadEnv;

const MANIFEST: &str = "[package]\nname = \"shop\"\n\n[programs]\nserver = \"cmd/server.la\"\nadmin = \"cmd/admin.la\"\n";

/// `program` picked in `cwd` among `files` (absolute paths).
fn picked(
    cwd: &str,
    program: Option<&str>,
    files: &[(&str, &str)],
) -> Result<(PathBuf, Option<String>), Refusal> {
    let table: HashMap<PathBuf, &str> = files.iter().map(|(p, t)| (PathBuf::from(p), *t)).collect();
    let here = PathBuf::from(cwd);
    let mut read = |path: &Path| {
        let full = crate::modules::paths::normalized(&here.join(path));
        match table.get(&full) {
            Some(text) => Ok(text.as_bytes().to_vec()),
            None if table.keys().any(|f| f.starts_with(&full)) => {
                Err(io::Error::from(io::ErrorKind::IsADirectory))
            }
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    };
    let env = LoadEnv {
        cwd: here.clone(),
        ..LoadEnv::plain()
    };
    pick(program.map(Path::new), &mut read, &env)
}

fn shop() -> Vec<(&'static str, &'static str)> {
    vec![
        ("/w/pkg/lugha.toml", MANIFEST),
        ("/w/pkg/cmd/server.la", "fun main() {}"),
        ("/w/pkg/cmd/admin.la", "fun main() {}"),
    ]
}

fn usage(result: Result<(PathBuf, Option<String>), Refusal>) -> String {
    match result {
        Err(Refusal::Usage(message)) => message,
        Err(Refusal::Program(_)) => panic!("a program error, not a usage error"),
        Ok((file, _)) => panic!("picked {}", file.display()),
    }
}

fn codes(result: Result<(PathBuf, Option<String>), Refusal>) -> Vec<&'static str> {
    match result {
        Err(Refusal::Program(Failure::Program(_, ds))) => ds.iter().map(|d| d.code).collect(),
        _ => panic!("expected diagnostics"),
    }
}

#[test]
fn no_argument_takes_the_first_program() {
    let (file, name) = picked("/w/pkg", None, &shop()).ok().unwrap();
    assert_eq!(
        (file, name.as_deref()),
        (PathBuf::from("cmd/server.la"), Some("server"))
    );
}

#[test]
fn a_name_takes_its_program_from_a_subfolder_too() {
    let (file, name) = picked("/w/pkg", Some("admin"), &shop()).ok().unwrap();
    assert_eq!(
        (file, name.as_deref()),
        (PathBuf::from("cmd/admin.la"), Some("admin"))
    );
    let (file, _) = picked("/w/pkg/cmd", Some("admin"), &shop()).ok().unwrap();
    assert_eq!(file, PathBuf::from("../cmd/admin.la"));
}

#[test]
fn a_la_file_is_taken_as_given() {
    let (file, name) = picked("/w/pkg", Some("tools/x.la"), &shop()).ok().unwrap();
    assert_eq!((file, name), (PathBuf::from("tools/x.la"), None));
}

#[test]
fn an_unknown_name_lists_the_programs() {
    let message = usage(picked("/w/pkg", Some("reports"), &shop()));
    assert!(message.contains("no program `reports`"), "{message}");
    assert!(message.contains("server, admin"), "{message}");
    assert!(message.contains("`reports.la`"), "{message}");
}

#[test]
fn without_a_table_the_help_shows_one() {
    let files = [("/w/pkg/lugha.toml", "[package]\nname = \"shop\"\n")];
    let message = usage(picked("/w/pkg", None, &files));
    assert!(
        message.contains("[programs]\nmain = \"cmd/main.la\""),
        "{message}"
    );
}

#[test]
fn without_a_manifest_give_a_file() {
    let message = usage(picked("/w/pkg", None, &[("/w/pkg/notes.txt", "")]));
    assert!(message.contains("give a file"), "{message}");
}

#[test]
fn at_a_workspaces_top_run_from_a_member() {
    let files = [
        ("/w/lugha.toml", "[workspace]\nmembers = [\"pkg\"]\n"),
        ("/w/pkg/lugha.toml", MANIFEST),
    ];
    let message = usage(picked("/w", None, &files));
    assert!(message.contains("workspace"), "{message}");
}

#[test]
fn a_missing_file_is_e0322_and_a_bad_line_e0321() {
    let files = [("/w/pkg/lugha.toml", MANIFEST)];
    assert_eq!(codes(picked("/w/pkg", None, &files)), ["E0322"]);
    let bad = [(
        "/w/pkg/lugha.toml",
        "[programs]\nserver = \"../server.la\"\n",
    )];
    assert_eq!(codes(picked("/w/pkg", Some("server"), &bad)), ["E0321"]);
}
