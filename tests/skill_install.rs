//! `lughac skill --install`: the whole skill written where Claude Code reads
//! skills, for the user (under the home folder) or for one project (under
//! the current folder), replacing only an older copy of itself.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::{Command, Output};

use cli::{TempDir, text};
use lugha::skill::{NAME, PAGES, field};

/// The variable holding the home folder where these tests run.
const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// Runs `lughac skill args…` in `cwd` with the home folder `home` (unset
/// when `None`).
fn skill(cwd: &Path, home: Option<&str>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
    command.arg("skill").args(args).current_dir(cwd);
    command.env_remove("HOME").env_remove("USERPROFILE");
    if let Some(home) = home {
        command.env(HOME, home);
    }
    command.output().expect("lughac runs")
}

/// The version the skill's overview names.
fn version() -> &'static str {
    field(PAGES[0].1, "lughac")
        .expect("the overview names its version")
        .trim_matches('"')
}

/// Asserts `folder` holds exactly the skill's pages.
fn holds_the_skill(folder: &Path) {
    for (path, page) in PAGES {
        let file = std::fs::read_to_string(folder.join(path));
        assert_eq!(
            file.unwrap_or_else(|e| panic!("{path}: {e}")).as_str(),
            page
        );
    }
}

fn skills(base: &Path) -> std::path::PathBuf {
    base.join(".claude").join("skills").join(NAME)
}

#[test]
fn install_writes_the_skill_under_the_home_folder() {
    let home = TempDir::with(&[]);
    let cwd = TempDir::with(&[]);
    let out = skill(&cwd.0, home.0.to_str(), &["--install"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let folder = skills(&home.0);
    holds_the_skill(&folder);
    assert_eq!(
        text(&out.stdout),
        format!(
            "wrote {} (the skill for lughac {})\n",
            folder.display(),
            version()
        )
    );
    assert!(
        cwd.entries().is_empty(),
        "nothing written in the current folder"
    );
}

#[test]
fn installing_again_replaces_the_old_copy() {
    let home = TempDir::with(&[]);
    let folder = skills(&home.0);
    std::fs::create_dir_all(folder.join("concepts")).expect("writable");
    std::fs::write(
        folder.join("SKILL.md"),
        "---\nname: lugha\ndescription: old\nmetadata:\n  lughac: \"0.18.1\"\n---\n",
    )
    .expect("writable");
    std::fs::write(folder.join("concepts/99-gone.md"), "stale").expect("writable");
    let out = skill(&home.0, home.0.to_str(), &["--install"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    holds_the_skill(&folder);
    assert!(
        !folder.join("concepts/99-gone.md").exists(),
        "a stale page is gone"
    );
    assert!(
        text(&out.stdout).ends_with("replaced the skill for lughac 0.18.1\n"),
        "{}",
        text(&out.stdout)
    );
    let skills_dir = folder.parent().expect("a parent");
    let left: Vec<_> = std::fs::read_dir(skills_dir)
        .expect("readable")
        .map(|e| e.expect("an entry").file_name())
        .collect();
    assert_eq!(
        left,
        vec![std::ffi::OsString::from(NAME)],
        "no folders left beside it"
    );
}

#[test]
fn a_folder_that_isnt_the_lugha_skill_is_left_alone() {
    for skill_md in [None, Some("---\nname: other\ndescription: x\n---\n")] {
        let home = TempDir::with(&[]);
        let folder = skills(&home.0);
        std::fs::create_dir_all(&folder).expect("writable");
        std::fs::write(folder.join("notes.txt"), "mine").expect("writable");
        if let Some(text) = skill_md {
            std::fs::write(folder.join("SKILL.md"), text).expect("writable");
        }
        let out = skill(&home.0, home.0.to_str(), &["--install"]);
        assert_eq!(out.status.code(), Some(2));
        assert!(
            text(&out.stderr).contains("isn't the Lugha skill; move it away first"),
            "{}",
            text(&out.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("notes.txt")).expect("kept"),
            "mine"
        );
    }
}

#[test]
fn install_project_writes_under_the_current_folder() {
    let home = TempDir::with(&[]);
    let project = TempDir::with(&[]);
    let out = skill(&project.0, home.0.to_str(), &["--install", "--project"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    holds_the_skill(&skills(&project.0));
    assert!(
        home.entries().is_empty(),
        "nothing written in the home folder"
    );
}

#[cfg(unix)]
#[test]
fn a_link_inside_an_old_copy_is_removed_not_followed() {
    let home = TempDir::with(&[]);
    let outside = TempDir::with(&[("keep.txt", b"keep")]);
    let folder = skills(&home.0);
    std::fs::create_dir_all(&folder).expect("writable");
    std::fs::write(folder.join("SKILL.md"), "---\nname: lugha\n---\n").expect("writable");
    std::os::unix::fs::symlink(&outside.0, folder.join("elsewhere")).expect("a link");
    let out = skill(&home.0, home.0.to_str(), &["--install"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(!folder.join("elsewhere").exists());
    assert_eq!(
        std::fs::read_to_string(outside.0.join("keep.txt")).expect("untouched"),
        "keep"
    );
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_folder_is_refused() {
    let home = TempDir::with(&[]);
    let outside = TempDir::with(&[("SKILL.md", b"---\nname: lugha\n---\n")]);
    let folder = skills(&home.0);
    std::fs::create_dir_all(folder.parent().expect("a parent")).expect("writable");
    std::os::unix::fs::symlink(&outside.0, &folder).expect("a link");
    let out = skill(&home.0, home.0.to_str(), &["--install"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(outside.entries(), vec!["SKILL.md".to_string()]);
}

#[test]
fn no_home_folder_or_a_relative_one_is_an_error() {
    let cwd = TempDir::with(&[]);
    for home in [None, Some("relative/home")] {
        let out = skill(&cwd.0, home, &["--install"]);
        assert_eq!(out.status.code(), Some(2), "{home:?}");
        assert!(
            text(&out.stderr).contains(HOME),
            "{home:?}: {}",
            text(&out.stderr)
        );
        assert!(cwd.entries().is_empty());
    }
}

#[test]
fn install_takes_no_other_request() {
    let cwd = TempDir::with(&[]);
    let home = cwd.0.to_str();
    for args in [
        &["--project"][..],
        &["--install", "--export", "x"],
        &["--install", "functions"],
        &["--install", "--list"],
        &["--install", "--search", "let"],
        &["--project", "--list"],
    ] {
        let out = skill(&cwd.0, home, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(cwd.entries().is_empty(), "{args:?}");
    }
}
