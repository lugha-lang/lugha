//! Resolving git entries: a locked entry uses
//! its commit, from the cache or a fresh clone that must still have it
//! (E0326); an unlocked one takes the highest `vX.Y.Z` tag meeting its
//! requirement, and every other workspace member's. Every failure to
//! fetch is E0325; `--offline` runs no `git`.

use std::io;
use std::path::{Path, PathBuf};

use super::git::{self, Git};
use super::lock::{self, LOCK, Locked};
use super::manifest::Entry;
use super::version::{Requirement, Version};
use super::{LoadError, Loaded, ManifestFile, Read, cache};
use crate::diagnostic::Diagnostic;

/// How a command may fetch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mode {
    /// Run no `git`: everything must be locked and cached (`--offline`).
    pub offline: bool,
    /// Ignore the lock and take the newest matching tags (`lughac update`).
    pub update: bool,
}

/// The loader's way to git packages: `git`, the cache, the lock.
pub struct Fetcher {
    git: Box<dyn Git>,
    root: Option<PathBuf>,
    mode: Mode,
    /// The lock file's entries and text, when there is one.
    lock: Vec<Locked>,
    lock_text: Option<String>,
    /// The lock was read from beside the main file, not the manifest: it
    /// is written beside the manifest even unchanged.
    pub(super) moved: bool,
    /// What this build used, and whether any entry failed.
    used: Vec<Locked>,
    failed: bool,
    /// The lock is a workspace's: entries this build didn't use stay.
    pub(super) workspace: bool,
    /// The other workspace members' requirements on git packages.
    pub(super) wanted: Vec<Wanted>,
}

/// A workspace member's requirement on a git package: a fresh resolve
/// of the same name, URL and folder takes a tag it accepts too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wanted {
    pub name: String,
    pub url: String,
    pub folder: Option<String>,
    pub requirement: Requirement,
    /// The member's folder, as `members` lists it.
    pub member: String,
}

/// Why an entry has no folder.
enum Failure {
    /// E0325: it couldn't be fetched.
    Fetch(String),
    /// E0326: its tag no longer gives the locked commit.
    Moved(String),
    /// The cache couldn't be written, or has no root.
    Load(LoadError),
}

impl From<io::Error> for Failure {
    fn from(source: io::Error) -> Failure {
        Failure::Load(LoadError::Cache(source))
    }
}

impl Fetcher {
    /// A fetcher running `git`, with the cache at `root` (`cache::root`).
    pub fn new(git: Box<dyn Git>, root: Option<PathBuf>, mode: Mode) -> Fetcher {
        Fetcher {
            git,
            root,
            mode,
            lock: Vec::new(),
            lock_text: None,
            moved: false,
            used: Vec::new(),
            failed: false,
            workspace: false,
            wanted: Vec::new(),
        }
    }

    /// A fetcher that never fetches: git entries fail with E0325.
    pub fn none() -> Fetcher {
        let offline = Mode {
            offline: true,
            update: false,
        };
        Fetcher::new(Box::new(git::SystemGit), None, offline)
    }

    /// The new text for `lugha.lock`, if this build should write it: git
    /// packages were used, none failed, and the entries differ from the
    /// lock's (its comments and order don't count).
    /// With `ffi`, the packages that may run C code and their grants: a
    /// change there rewrites the lock too. A build only adds to them: one
    /// lock serves every program of a package, and a program that doesn't
    /// reach a package's C code keeps its record; `lughac update` writes
    /// them afresh.
    pub fn lock_text(&self, ffi: &[(String, String)]) -> Option<String> {
        if self.failed || (self.used.is_empty() && self.lock_text.is_none()) {
            return None;
        }
        let mut before = self.locked_ffi();
        before.sort();
        let mut ffi = ffi.to_vec();
        // An update writes the records afresh, but in a workspace only
        // for the packages this build reached: the rest are other members'.
        let reached = |name: &str| self.used.iter().any(|u| u.name == name);
        if !self.mode.update || self.workspace {
            let kept = before.iter().filter(|(name, _)| {
                ffi.iter().all(|(n, _)| n != name) && !(self.mode.update && reached(name))
            });
            ffi.extend(kept.cloned().collect::<Vec<_>>());
            ffi.sort();
        }
        let mut entries = self.used.clone();
        if self.workspace {
            // Other members' packages stay pinned.
            let unused = |l: &&Locked| {
                !self
                    .used
                    .iter()
                    .any(|u| u.name == l.name && u.url == l.url && u.folder == l.folder)
            };
            entries.extend(self.lock.iter().filter(unused).cloned());
        }
        let same = !self.moved
            && self.lock_text.is_some()
            && entries.len() == self.lock.len()
            && entries.iter().all(|u| self.lock.contains(u))
            && before == ffi;
        (!same).then(|| lock::write(&entries, &ffi))
    }

    /// The lock's `[ffi]` records as it was read: who could run C before.
    pub fn locked_ffi(&self) -> Vec<(String, String)> {
        self.lock_text
            .as_deref()
            .map(lock::ffi_records)
            .unwrap_or_default()
    }

    /// Reads `lugha.lock` from `root` into the offset space at `*base`;
    /// `false` when `root` has none.
    pub(super) fn read_lock(
        &mut self,
        root: &Path,
        read: &mut Read<'_>,
        base: &mut usize,
        loaded: &mut Loaded,
    ) -> Result<bool, LoadError> {
        let file = root.join(LOCK);
        let text = match read(&file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(source) => return Err(LoadError::Io { path: file, source }),
        };
        let (entries, errors) = lock::parse(&text, *base);
        loaded.diagnostics.extend(errors);
        let start = *base;
        *base = start
            .checked_add(text.len() + 1)
            .ok_or(LoadError::TooLarge)?;
        loaded.manifests.push(ManifestFile {
            file,
            base: start,
            text: text.clone(),
        });
        self.lock = entries;
        self.lock_text = Some(text);
        Ok(true)
    }

    /// The folder of git `entry` at `url` (its `folder` of the clone, or
    /// the clone itself) and the clone's own folder, which bounds the
    /// package's `path` entries; or `None` with its E0325 or E0326 in
    /// `loaded`.
    pub(super) fn folder(
        &mut self,
        entry: &Entry,
        url: &str,
        loaded: &mut Loaded,
    ) -> Result<Option<(PathBuf, PathBuf)>, LoadError> {
        let requirement = entry.requirement.expect("a git entry has a version");
        let folder = entry.folder.as_deref();
        let found = self
            .resolve(&entry.name, url, folder, &requirement)
            .and_then(|(clone, version)| inside(&clone, folder, &version, url));
        let (code, why) = match found {
            Ok(folders) => return Ok(Some(folders)),
            Err(Failure::Load(error)) => return Err(error),
            Err(Failure::Fetch(why)) => ("E0325", why),
            Err(Failure::Moved(why)) => ("E0326", why),
        };
        self.failed = true;
        let message = format!("package `{}` can't be fetched", entry.name);
        loaded
            .diagnostics
            .push(Diagnostic::error(code, message, entry.span).with_help(why));
        Ok(None)
    }

    /// The clone of the tag `req` takes, and that tag's version.
    fn resolve(
        &mut self,
        name: &str,
        url: &str,
        folder: Option<&str>,
        req: &Requirement,
    ) -> Result<(PathBuf, Version), Failure> {
        let root = self.root.clone().ok_or(Failure::Load(LoadError::NoCache))?;
        let same = |l: &&Locked| {
            l.name == name
                && l.url == url
                && l.folder.as_deref() == folder
                && req.matches(&l.version)
        };
        if let Some(done) = self.used.iter().find(same) {
            return Ok((cache::folder(&root, url, &done.commit), done.version));
        }
        let locked = self
            .lock
            .iter()
            .find(same)
            .filter(|_| !self.mode.update)
            .cloned();
        let entry = match locked {
            Some(l) => {
                let clone = cache::folder(&root, url, &l.commit);
                if !clone.exists() {
                    self.offline(&format!("{name} {} isn't in the cache", l.version))?;
                    let (scratch, commit) = self.clone_at(&root, url, folder, &l.version)?;
                    if commit != l.commit {
                        // A leftover is harmless.
                        let _ = std::fs::remove_dir_all(&scratch);
                        return Err(Failure::Moved(format!(
                            "`lugha.lock` has commit {} for {}, but the tag now gives {commit}; \
                             run `lughac update` if the change is expected",
                            l.commit,
                            git::tag(folder, &l.version)
                        )));
                    }
                    cache::install(&scratch, &clone)?;
                }
                l
            }
            None => {
                self.offline(&format!("{name} isn't in `lugha.lock`"))?;
                let tags = self.git.ls_remote(url).map_err(Failure::Fetch)?;
                let others: Vec<&Wanted> = self
                    .wanted
                    .iter()
                    .filter(|w| w.name == name && w.url == url && w.folder.as_deref() == folder)
                    .collect();
                let best = git::tags(&tags, folder)
                    .into_iter()
                    .filter(|v| req.matches(v) && others.iter().all(|w| w.requirement.matches(v)))
                    .max();
                let version = best.ok_or_else(|| {
                    let form = folder.map(|f| format!("{f}/")).unwrap_or_default();
                    let also: String = others
                        .iter()
                        .map(|w| {
                            format!(" and {} for member `{}`", w.requirement.range(), w.member)
                        })
                        .collect();
                    let here = if also.is_empty() { "" } else { " here" };
                    Failure::Fetch(format!(
                        "no tag `{form}vX.Y.Z` of {url} is {}{here}{also}",
                        req.range()
                    ))
                })?;
                let (scratch, commit) = self.clone_at(&root, url, folder, &version)?;
                cache::install(&scratch, &cache::folder(&root, url, &commit))?;
                Locked {
                    name: name.to_string(),
                    url: url.to_string(),
                    folder: folder.map(str::to_string),
                    version,
                    commit,
                }
            }
        };
        let clone = cache::folder(&root, url, &entry.commit);
        let version = entry.version;
        self.used.push(entry);
        Ok((clone, version))
    }

    /// E0325 under `--offline`, which may not run `git`.
    fn offline(&self, why: &str) -> Result<(), Failure> {
        if self.mode.offline {
            return Err(Failure::Fetch(format!(
                "{why}, and `--offline` stops lughac fetching it; build once without `--offline`"
            )));
        }
        Ok(())
    }

    /// Clones `url` at tag `v<version>` into a scratch folder: the folder
    /// and the commit it holds.
    fn clone_at(
        &mut self,
        root: &Path,
        url: &str,
        folder: Option<&str>,
        version: &Version,
    ) -> Result<(PathBuf, String), Failure> {
        let scratch = cache::scratch(root)?;
        // The tag is rebuilt from the checked folder and the parsed version,
        // never copied from `git`.
        let tag = git::tag(folder, version);
        let commit = self
            .git
            .clone_tag(url, &tag, &scratch)
            .and_then(|()| self.git.head(&scratch))
            .and_then(|head| match cache::is_commit(&head) {
                true => Ok(head),
                false => Err(format!("`git` gave `{head}` as the commit")),
            });
        commit.map(|c| (scratch.clone(), c)).map_err(|why| {
            // A leftover is harmless.
            let _ = std::fs::remove_dir_all(&scratch);
            Failure::Fetch(why)
        })
    }
}

/// The package's folder in `clone`, `folder` of it or the clone itself,
/// and the clone. `folder` was checked to be plain parts, and symlinks are
/// checked out as files, so a folder found here is inside the clone.
fn inside(
    clone: &Path,
    folder: Option<&str>,
    version: &Version,
    url: &str,
) -> Result<(PathBuf, PathBuf), Failure> {
    let Some(f) = folder else {
        return Ok((clone.to_path_buf(), clone.to_path_buf()));
    };
    let package = clone.join(f);
    match std::fs::symlink_metadata(&package) {
        Ok(meta) if meta.is_dir() => Ok((package, clone.to_path_buf())),
        _ => Err(Failure::Fetch(format!(
            "`{}` of {url} has no folder `{f}`",
            git::tag(folder, version)
        ))),
    }
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
