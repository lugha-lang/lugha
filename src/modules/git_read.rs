//! Reading the files of one revision of the user's own repository, for
//! `lughac diff`, without a checkout. Four read-only `git` commands, from an
//! argument list with `git.rs`'s settings, never the network
//! (`GIT_NO_LAZY_FETCH`, no protocol allowed) and never a replaced object
//! (`--no-replace-objects`). The revision is checked, passed after
//! `--end-of-options` and resolved once to a commit; paths and blob ids come
//! only from `ls-tree` output. Symlinks read as missing, so a revision can't
//! lead outside the repository.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use super::git::{CONFIG, ENV};

/// One revision's files: the repository's top folder, the commit, and
/// each file's blob id by its path from the top.
#[derive(Debug)]
pub struct Tree {
    /// The repository's top folder, absolute, as `git` names it.
    pub top: PathBuf,
    /// The revision's commit: 40 lower-case hex digits.
    pub commit: String,
    files: HashMap<PathBuf, String>,
    /// Every folder holding a file, and each submodule (an empty folder).
    folders: HashSet<PathBuf>,
}

/// Why `rev` can't be given to `git`, if it can't: it is the only text
/// from the user that `git` sees.
pub fn check_revision(rev: &str) -> Result<(), String> {
    let bad = rev.is_empty()
        || rev.len() > 256
        || rev.starts_with('-')
        || rev
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ':');
    match bad {
        true => Err(format!(
            "`{}` is not a revision lughac reads: name a tag, branch or commit, such as `v0.3.0`, \
             `main` or `HEAD~1` (no spaces, `:` or leading `-`)",
            rev.escape_debug()
        )),
        false => Ok(()),
    }
}

impl Tree {
    /// The files of revision `rev` of the repository holding `folder`.
    ///
    /// # Errors
    ///
    /// A revision [`check_revision`] refuses, `folder` outside a
    /// repository, a revision `git` doesn't know, or `git` failing.
    pub fn open(folder: &Path, rev: &str) -> Result<Tree, String> {
        check_revision(rev)?;
        // The top as `folder` spells it, not as `git` does: git writes
        // `C:/…` where the folder may be `\\?\C:\…`, or a short or linked
        // name, and paths under the folder must strip the top's prefix.
        let prefix = text(&run(folder, &["rev-parse", "--show-prefix"])?);
        let depth = Path::new(prefix.trim_end_matches(['\n', '\r']))
            .components()
            .count();
        let top = folder
            .ancestors()
            .nth(depth)
            .ok_or_else(|| {
                format!(
                    "`git` put `{}` deeper than the repository",
                    folder.display()
                )
            })?
            .to_path_buf();
        let spec = format!("{rev}^{{commit}}");
        let commit = run(
            folder,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &spec,
            ],
        )
        .map_err(|_| format!("`{rev}` is not a commit of this repository"))?;
        let commit = text(&commit).trim().to_string();
        if !is_id(&commit) {
            return Err(format!("`git` gave `{commit}` as the commit of `{rev}`"));
        }
        let listing = run(&top, &["ls-tree", "-r", "-z", "--full-tree", &commit])?;
        let (files, folders) = parse_tree(&listing);
        Ok(Tree {
            top,
            commit,
            files,
            folders,
        })
    }

    /// Reads `path` (absolute) at this revision: `None` when it is outside
    /// the repository; a folder of it fails with `IsADirectory`, as
    /// `std::fs::read` fails on one; a path it lacks with `NotFound`.
    pub fn read(&self, path: &Path) -> Option<io::Result<Vec<u8>>> {
        let rel = path.strip_prefix(&self.top).ok()?;
        let rel = clean(rel)?;
        if let Some(id) = self.files.get(&rel) {
            let blob = run(&self.top, &["cat-file", "blob", id]);
            return Some(blob.map_err(io::Error::other));
        }
        if rel.as_os_str().is_empty() || self.folders.contains(&rel) {
            return Some(Err(io::Error::from(io::ErrorKind::IsADirectory)));
        }
        Some(Err(io::Error::from(io::ErrorKind::NotFound)))
    }

    /// Every `.la` file under `folder` (absolute) at this revision, sorted.
    pub fn la_files(&self, folder: &Path) -> Vec<PathBuf> {
        let Some(rel) = folder.strip_prefix(&self.top).ok().and_then(clean) else {
            return Vec::new();
        };
        let mut found: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|f| f.starts_with(&rel) && f.extension().is_some_and(|e| e == "la"))
            .map(|f| self.top.join(f))
            .collect();
        found.sort();
        found
    }
}

/// `path` as plain parts, or `None` if it holds `..`, a root or a prefix.
fn clean(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// True if `id` is 40 lower-case hex digits: a commit or blob id.
fn is_id(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The files and folders of `ls-tree -r -z` output: entries
/// `<mode> <type> <id>\t<path>\0`. A regular file (`100644`, `100755`) is
/// read by its id; a symlink (`120000`) is left out, so it reads as
/// missing; a submodule (`160000`) is an empty folder. An entry that
/// doesn't parse, or whose path isn't plain parts, is left out.
fn parse_tree(listing: &[u8]) -> (HashMap<PathBuf, String>, HashSet<PathBuf>) {
    let (mut files, mut folders) = (HashMap::new(), HashSet::new());
    for entry in listing.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let (head, path) = (text(&entry[..tab]), &entry[tab + 1..]);
        let fields: Vec<&str> = head.split(' ').collect();
        let [mode, kind, id] = fields[..] else {
            continue;
        };
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        let Some(path) = clean(Path::new(path)).filter(|p| !p.as_os_str().is_empty()) else {
            continue;
        };
        if !is_id(id) {
            continue;
        }
        let parents = path
            .ancestors()
            .skip(1)
            .filter(|a| !a.as_os_str().is_empty());
        match (mode, kind) {
            ("100644" | "100755", "blob") => {
                folders.extend(parents.map(Path::to_path_buf));
                files.insert(path, id.to_string());
            }
            ("160000", "commit") => {
                folders.extend(parents.map(Path::to_path_buf));
                folders.insert(path);
            }
            _ => {}
        }
    }
    (files, folders)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Runs one read-only `git` command in `dir`: its output, or why it failed.
fn run(dir: &Path, command: &[&str]) -> Result<Vec<u8>, String> {
    let mut args: Vec<OsString> = vec!["--no-replace-objects".into(), "-C".into(), dir.into()];
    for setting in CONFIG {
        args.push("-c".into());
        args.push(setting.into());
    }
    args.extend(command.iter().map(OsString::from));
    let output = Command::new("git")
        .args(args)
        .envs(ENV)
        // Never the network: a partial clone's missing object fails
        // instead of being fetched, and no protocol is allowed.
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .output()
        .map_err(|e| format!("`git` could not be run ({e}); `lughac diff` needs git"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = text(&output.stderr);
    let lines: Vec<&str> = stderr.lines().take(5).collect();
    Err(format!("`git` failed: {}", lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::{check_revision, clean, is_id, parse_tree};
    use std::path::{Path, PathBuf};

    const A: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn revisions_git_could_misread_are_refused() {
        for good in [
            "v0.3.0",
            "main",
            "HEAD~1",
            "origin/main",
            "a1b2c3",
            "HEAD^2",
            "@{1}",
        ] {
            assert!(check_revision(good).is_ok(), "{good}");
        }
        let long = "a".repeat(257);
        for bad in [
            "",
            "-x",
            "--output=x",
            "a b",
            "a\nb",
            "HEAD:src",
            long.as_str(),
            "a\tb",
        ] {
            assert!(check_revision(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_tree_keeps_files_and_folders_and_drops_the_rest() {
        let entry = |mode: &str, kind: &str, path: &str| format!("{mode} {kind} {A}\t{path}\0");
        let listing = [
            entry("100644", "blob", "lugha.toml"),
            entry("100755", "blob", "src/a.la"),
            entry("120000", "blob", "src/link.la"),
            entry("160000", "commit", "vendor/sub"),
            entry("100644", "blob", "../escape.la"),
            entry("100644", "blob", "/abs.la"),
            "100644 blob nothex\tsrc/b.la\0".to_string(),
            "junk\0".to_string(),
        ]
        .concat();
        let (files, folders) = parse_tree(listing.as_bytes());
        let mut names: Vec<_> = files.keys().cloned().collect();
        names.sort();
        assert_eq!(
            names,
            [PathBuf::from("lugha.toml"), PathBuf::from("src/a.la")]
        );
        assert!(folders.contains(Path::new("src")) && folders.contains(Path::new("vendor/sub")));
        assert!(folders.contains(Path::new("vendor")));
    }

    #[test]
    fn paths_and_ids_are_checked() {
        assert_eq!(clean(Path::new("a/./b")), Some(PathBuf::from("a/b")));
        assert_eq!(clean(Path::new("a/../b")), None);
        assert!(is_id(A) && !is_id(&A.to_uppercase()) && !is_id("abc"));
    }

    /// A repository reached through a path spelled otherwise than `git`
    /// spells its top (here a symlink; on Windows a `\\?\` path, or a
    /// short name) still reads its files.
    #[cfg(unix)]
    #[test]
    fn a_folder_spelled_otherwise_than_git_spells_it_reads_its_files() {
        use super::Tree;
        let base = std::env::temp_dir().join(format!("lughac-git-read-{}", std::process::id()));
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.la"), "fun f() {}\n").unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(&repo)
                .output()
                .expect("git runs");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "a"]);
        let link = base.join("link");
        std::os::unix::fs::symlink(&repo, &link).unwrap();
        let tree = Tree::open(&link.join("src"), "HEAD").expect("the revision opens");
        let read = tree
            .read(&link.join("src/a.la"))
            .expect("inside the repository");
        assert_eq!(read.unwrap(), b"fun f() {}\n");
        assert_eq!(tree.la_files(&link.join("src")), [link.join("src/a.la")]);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
