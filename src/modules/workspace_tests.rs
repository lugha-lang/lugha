//! Finding a build's workspace and reading its manifest, over an
//! in-memory file table.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::parse;
use crate::modules::layout::LoadEnv;
use crate::modules::tests::codes;
use crate::modules::{Loaded, load};

const WORKSPACE: &str = "# the repository's packages\n[workspace]\nmembers = [\"a\", \"libs/b\"]\n";
const MAIN: &str = "fun main() {}\n";

/// Loads `main` from `files`, with `/` as the current folder and `home`
/// as the home folder.
fn load_with(main: &str, files: &[(&str, &str)], home: Option<&str>) -> Loaded {
    let table: HashMap<PathBuf, Vec<u8>> = files
        .iter()
        .map(|(p, text)| (PathBuf::from(p), text.as_bytes().to_vec()))
        .collect();
    let mut read = |path: &Path| {
        let path = crate::modules::paths::normalized(path);
        match table.get(&path) {
            Some(bytes) => Ok(bytes.clone()),
            None if table.keys().any(|f| f.starts_with(&path)) => {
                Err(io::Error::from(io::ErrorKind::IsADirectory))
            }
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    };
    let env = LoadEnv {
        home: home.map(PathBuf::from),
        ..LoadEnv::plain()
    };
    load(Path::new(main), &mut read, env).unwrap()
}

fn load_at(main: &str, files: &[(&str, &str)]) -> Loaded {
    load_with(main, files, None)
}

/// The two members' files, beside `workspace` as `/w/lugha.toml`.
fn repo(workspace: &str) -> Vec<(&str, &str)> {
    vec![
        ("/w/lugha.toml", workspace),
        ("/w/a/lugha.toml", "[package]\nname = \"a\"\n"),
        ("/w/a/main.la", MAIN),
        ("/w/libs/b/lugha.toml", "[package]\nname = \"b\"\n"),
        ("/w/libs/b/main.la", MAIN),
    ]
}

#[test]
fn a_members_build_takes_the_workspaces_lock() {
    for main in ["/w/a/main.la", "/w/libs/b/main.la"] {
        let loaded = load_at(main, &repo(WORKSPACE));
        assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
        assert_eq!(loaded.lock_folder, Path::new("/w"), "{main}");
    }
}

#[test]
fn a_package_not_listed_keeps_its_own_lock() {
    let mut files = repo(WORKSPACE);
    files.push(("/w/scratch/lugha.toml", "[package]\nname = \"scratch\"\n"));
    files.push(("/w/scratch/main.la", MAIN));
    let loaded = load_at("/w/scratch/main.la", &files);
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    assert_eq!(loaded.lock_folder, Path::new("/w/scratch"));
}

#[test]
fn a_program_beside_the_workspace_has_no_manifest() {
    let mut files = repo(WORKSPACE);
    files.push(("/w/tool.la", MAIN));
    let loaded = load_at("/w/tool.la", &files);
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    let files: Vec<_> = loaded.manifests.iter().map(|m| m.file.clone()).collect();
    assert!(
        files.is_empty(),
        "the workspace is no program's manifest: {files:?} {:?}",
        codes(&loaded)
    );
}

#[test]
fn the_walk_stops_at_git_and_home() {
    let nested = "[workspace]\nmembers = [\"repo/a\"]\n";
    let files = [
        ("/w/lugha.toml", nested),
        ("/w/repo/.git/HEAD", "ref"),
        ("/w/repo/a/lugha.toml", "[package]\nname = \"a\"\n"),
        ("/w/repo/a/main.la", MAIN),
    ];
    let loaded = load_at("/w/repo/a/main.la", &files);
    assert_eq!(loaded.lock_folder, Path::new("/w/repo/a"), "past `.git`");
    let no_git: Vec<_> = files
        .iter()
        .copied()
        .filter(|(p, _)| !p.contains(".git"))
        .collect();
    let home = load_with("/w/repo/a/main.la", &no_git, Some("/w/repo"));
    assert_eq!(home.lock_folder, Path::new("/w/repo/a"), "past home");
    let beside_git = [
        ("/w/lugha.toml", WORKSPACE),
        ("/w/.git/HEAD", "ref"),
        ("/w/a/lugha.toml", "[package]\nname = \"a\"\n"),
        ("/w/a/main.la", MAIN),
        ("/w/libs/b/lugha.toml", "[package]\nname = \"b\"\n"),
    ];
    let loaded = load_at("/w/a/main.la", &beside_git);
    assert_eq!(loaded.lock_folder, Path::new("/w"), "beside `.git`");
}

#[test]
fn a_members_old_lock_is_w0111_and_not_read() {
    let mut files = repo(WORKSPACE);
    files.push(("/w/a/lugha.lock", "not a lock\n"));
    let loaded = load_at("/w/a/main.la", &files);
    assert_eq!(codes(&loaded), [("W0111", "\"a\"".to_string())]);
    let help = loaded.diagnostics[0].help.as_deref().unwrap_or("");
    // Windows writes the path with its own separator.
    assert!(help.replace('\\', "/").contains("/w/lugha.lock"), "{help}");
}

#[test]
fn missing_members_are_e0322() {
    let workspace = "[workspace]\nmembers = [\"a\", \"gone\", \"empty\"]\n";
    let mut files = repo(workspace);
    files.push(("/w/empty/notes.txt", "x"));
    let loaded = load_at("/w/a/main.la", &files);
    assert_eq!(
        codes(&loaded),
        [
            ("E0322", "\"gone\"".to_string()),
            ("E0322", "\"empty\"".to_string())
        ]
    );
}

#[test]
fn a_member_that_is_a_workspace_is_e0321() {
    let workspace = "[workspace]\nmembers = [\"a\", \"inner\"]\n";
    let mut files = repo(workspace);
    files.push(("/w/inner/lugha.toml", "[workspace]\nmembers = [\"x\"]\n"));
    let loaded = load_at("/w/a/main.la", &files);
    assert_eq!(codes(&loaded), [("E0321", "\"inner\"".to_string())]);
}

#[test]
fn a_workspace_holds_only_its_members() {
    let lines = |text: &str| -> Vec<String> {
        let (_, errors) = parse(text, 0);
        assert!(errors.iter().all(|d| d.code == "E0321"));
        errors
            .iter()
            .map(|d| text[d.span.start..d.span.end].to_string())
            .collect()
    };
    let (members, errors) = parse(WORKSPACE, 0);
    assert!(errors.is_empty(), "{errors:?}");
    let paths: Vec<_> = members.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["a", "libs/b"]);
    let head = "[workspace]\nmembers = [\"a\"]\n";
    for other in [
        "[package]",
        "[packages]",
        "name = \"x\"",
        "members = [\"b\"]",
    ] {
        assert_eq!(lines(&format!("{head}{other}\n")), [other], "{other}");
    }
    for bad in ["../x", "./a", "a//b", "/abs", "a\\b", "a/..", ""] {
        let text = format!("[workspace]\nmembers = [\"ok\", \"{bad}\"]\n");
        let found = lines(&text);
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
    }
    assert_eq!(
        parse("[workspace]\nmembers = [\"a\", \"a\"]\n", 0).1[0]
            .span
            .start,
        "[workspace]\nmembers = [\"a\", ".len(),
        "the second `a`"
    );
    assert_eq!(lines("[workspace]\n"), ["[workspace]"]);
    assert_eq!(lines("members = [\"a\"]\n"), ["members = [\"a\"]"]);
}

#[test]
fn a_package_manifest_with_workspace_is_e0321() {
    let (_, errors) = crate::modules::manifest::parse("[workspace]\n", 0);
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].message.contains("workspace"),
        "{}",
        errors[0].message
    );
}
