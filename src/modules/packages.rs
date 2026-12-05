//! Packages: the manifests of a build, which folder
//! each package name means, and where an import points from a module of a
//! given package (E0312, E0320, E0322, E0323), and whether each package's
//! version meets what the manifests require (E0324).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::fetch::Fetcher;
use super::link_table::{LinkKey, LinkTable, PackageLink};
use super::manifest::{self, MANIFEST};
use super::paths::{clash, exists, normalized};
use super::version::{self, Requirement, Version};
use super::{LoadError, Loaded, ManifestFile, Read, import_path_span, names};
use crate::ast::Import;
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// Where an import leads.
pub(super) struct Target {
    /// The module path: a package's modules start with the package name.
    pub path: Vec<String>,
    /// The file to read.
    pub file: PathBuf,
    /// The package the module belongs to; `None` for the root package.
    pub package: Option<String>,
}

/// Every package of a build, and the names each manifest lists.
pub(super) struct Packages {
    /// The main file's folder: the root package.
    pub(super) root: PathBuf,
    /// Where the root's `lugha.toml` is: `root`, or a parent.
    pub(super) manifest_folder: PathBuf,
    /// The folder of every package named in any manifest, with the entry.
    folders: HashMap<String, PathBuf>,
    /// Each package's module root, its folder joined with `source`,
    /// once its manifest is read; and where it was first listed.
    pub(super) sources: HashMap<String, PathBuf>,
    pub(super) listed_at: HashMap<String, Span>,
    /// The names each package's manifest lists (`None` is the root's).
    pub(super) listed: HashMap<Option<String>, Vec<String>>,
    /// The packages the program's own manifest grants `ffi`, in order.
    pub(super) grants: Vec<String>,
    /// Each package's declared version, once its manifest is read.
    versions: HashMap<Option<String>, Option<Version>>,
    /// Every requirement of every manifest read: the package, the
    /// requirement, and its entry's line.
    required: Vec<(String, Requirement, Span)>,
    /// Fetches git entries.
    pub(super) fetcher: Fetcher,
    /// Git packages that couldn't be fetched: their imports are skipped,
    /// since E0325 or E0326 already says why.
    unfetched: Vec<String>,
    /// The package the root's manifest names, if any: the main file and
    /// its own modules belong to it for visibility.
    pub(super) own: Option<String>,
    /// What each package's `lib.la` opens to other packages, once read.
    pub(super) doors: HashMap<String, super::doors::Doors>,
    /// The clone each package fetched from git, or reached by `path` from
    /// one, belongs to: its `path` entries must stay inside it (E0343).
    repos: HashMap<String, PathBuf>,
    /// The workspace manifest above the root's, until it is read; the
    /// folder relative paths start from; the root's line in its
    /// `members`, once the root is found to be one; and where the lock
    /// belongs, once read.
    pub(super) workspace: Option<super::workspace::Found>,
    pub(super) cwd: PathBuf,
    pub(super) member_at: Option<Span>,
    pub(super) lock_folder: Option<PathBuf>,
}

impl Packages {
    pub(super) fn new(root: PathBuf, manifest_folder: PathBuf, fetcher: Fetcher) -> Packages {
        Packages {
            manifest_folder,
            sources: HashMap::new(),
            listed_at: HashMap::new(),
            fetcher,
            unfetched: Vec::new(),
            root,
            folders: HashMap::new(),
            listed: HashMap::new(),
            grants: Vec::new(),
            versions: HashMap::new(),
            required: Vec::new(),
            own: None,
            doors: HashMap::new(),
            repos: HashMap::new(),
            workspace: None,
            cwd: PathBuf::from("/"),
            member_at: None,
            lock_folder: None,
        }
    }

    /// The folder of `package`'s manifest; the root's for `None`.
    pub(super) fn folder(&self, package: &Option<String>) -> PathBuf {
        match package {
            None => self.manifest_folder.clone(),
            Some(name) => self.folders[name].clone(),
        }
    }

    /// The folder `package`'s files may include from:
    /// its manifest's folder, the root's for `None` and the package the
    /// root's manifest names; `None` for `std`, which is embedded.
    pub(super) fn boundary(&self, package: &Option<String>) -> Option<PathBuf> {
        match package {
            None => Some(self.manifest_folder.clone()),
            Some(name) if self.own.as_ref() == Some(name) => Some(self.manifest_folder.clone()),
            Some(name) => self.folders.get(name).cloned(),
        }
    }

    /// Where `package`'s modules start: the main file's folder for `None`,
    /// else the package's folder and its `source`.
    pub(super) fn module_root(&self, package: &Option<String>) -> PathBuf {
        match package {
            None => self.root.clone(),
            Some(name) => self
                .sources
                .get(name)
                .unwrap_or(&self.folders[name])
                .clone(),
        }
    }

    /// Reads `package`'s manifest once, if it has one: its text joins the
    /// offset space at `*base`, and each entry is checked (E0320, E0322, E0323).
    pub(super) fn read_manifest(
        &mut self,
        package: &Option<String>,
        read: &mut Read<'_>,
        base: &mut usize,
        loaded: &mut Loaded,
    ) -> Result<(), LoadError> {
        // The standard library has no manifest.
        if self.listed.contains_key(package) || package.as_deref() == Some(STD) {
            return Ok(());
        }
        self.listed.insert(package.clone(), Vec::new());
        let folder = self.folder(package);
        let file = folder.join(MANIFEST);
        let text = match read(&file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => return Err(LoadError::Io { path: file, source }),
        };
        // A program beside a workspace's manifest has none: that one is no program's.
        if package.is_none() && super::workspace::is_workspace(&text) {
            return Ok(());
        }
        let (mut manifest, errors) = manifest::parse(&text, *base);
        loaded.diagnostics.extend(errors);
        let at = Span::new(*base, *base);
        self.layout(package, (&mut manifest, at), read, loaded);
        self.versions
            .insert(package.clone(), manifest.package.version);
        let start = *base;
        *base = start
            .checked_add(text.len() + 1)
            .ok_or(LoadError::TooLarge)?;
        loaded.manifests.push(ManifestFile {
            file,
            base: start,
            text,
        });
        // The root's manifest is read again as its implicit package: its
        // table is added to the build only once.
        let seen = loaded.links.iter().any(|l| l.folder == folder);
        if !manifest.link.is_empty() && !seen {
            missing_link_files(read, &folder, &manifest.link, loaded);
            loaded.links.push(PackageLink {
                package: package.clone(),
                folder: folder.clone(),
                table: manifest.link,
            });
        }
        // The root's lock, before any git entry needs it.
        if package.is_none() {
            self.lock_folder = Some(self.read_lock(read, base, loaded)?);
        }
        // The program's own manifest is the one at the top of the build,
        // read as the root and again as its own package: only it grants.
        // A dependency's grant is ignored, not refused: a library over a C
        // package needs it to build its own tests, and it adds nothing here.
        let granting = normalized(&folder) == normalized(&self.manifest_folder);
        for entry in manifest.entries {
            if entry.ffi && granting && !self.grants.contains(&entry.name) {
                self.grants.push(entry.name.clone());
            }
            let bound = package.as_ref().and_then(|p| self.repos.get(p)).cloned();
            let (target, repo) = match &entry.git {
                None => (normalized(&folder.join(&entry.path)), bound),
                Some(url) => match self.fetcher.folder(&entry, url, loaded)? {
                    Some((folder, clone)) => (folder, Some(clone)),
                    None => {
                        self.unfetched.push(entry.name);
                        continue;
                    }
                },
            };
            // A fetched package's `path` entries name folders of its own
            // repository, at its commit: never a folder elsewhere on disk.
            if entry.git.is_none()
                && let Some(clone) = &repo
                && !target.starts_with(normalized(clone))
            {
                loaded.diagnostics.push(left_repository(&entry, package));
                continue;
            }
            if !exists(read, &target) {
                let d = Diagnostic::error(
                    "E0322",
                    format!("package `{}`'s folder doesn't exist", entry.name),
                    entry.span,
                )
                .with_help(format!("there is no folder `{}`", target.display()));
                loaded.diagnostics.push(d);
                continue;
            }
            if let Some(other) = self.folders.get(&entry.name).filter(|f| **f != target) {
                let d = Diagnostic::error(
                    "E0323",
                    format!("package `{}` names two folders", entry.name),
                    entry.span,
                )
                .with_help(format!(
                    "another manifest gives `{}` as `{}`; one name must mean one folder{}",
                    entry.name,
                    other.display(),
                    // A fetched package's sibling comes at that package's commit.
                    match repo.is_some() || self.repos.contains_key(&entry.name) {
                        true => " (a fetched package's path entries come at its own commit)",
                        false => "",
                    }
                ));
                loaded.diagnostics.push(d);
                continue;
            }
            if let Some(clone) = repo {
                self.repos.insert(entry.name.clone(), clone);
            }
            // The root's modules have no package prefix, so no package may
            // share a name with one of the root's own folders or files.
            // Still listed afterwards, so its imports don't also fail as missing.
            if self.local(read, &None, &entry.name) {
                loaded.diagnostics.push(clash(&entry.name, entry.span));
            }
            self.folders.insert(entry.name.clone(), target);
            self.listed_at
                .entry(entry.name.clone())
                .or_insert(entry.span);
            // A git entry's tag already meets its requirement.
            if let Some(requirement) = entry.requirement.filter(|_| entry.git.is_none()) {
                self.required
                    .push((entry.name.clone(), requirement, entry.span));
            }
            let listed = self.listed.get_mut(package).expect("inserted above");
            listed.push(entry.name);
        }
        Ok(())
    }

    /// E0324 for every requirement its package's version doesn't meet,
    /// after every module is loaded. A required package that nothing
    /// imported has its manifest read now, which may add requirements.
    pub(super) fn check_versions(
        &mut self,
        read: &mut Read<'_>,
        base: &mut usize,
        loaded: &mut Loaded,
    ) -> Result<(), LoadError> {
        // A package read only for its version has no module in the
        // program, so its `[link]` table must not reach the link.
        let used = loaded.links.len();
        let mut next = 0;
        while let Some((name, requirement, span)) = self.required.get(next).cloned() {
            next += 1;
            let package = Some(name.clone());
            self.read_manifest(&package, read, base, loaded)?;
            let found = self.versions.get(&package).copied().flatten();
            if !found.is_some_and(|v| requirement.matches(&v)) {
                let d = version::unmet(&name, &requirement, found.as_ref(), span);
                loaded.diagnostics.push(d);
            }
        }
        loaded.links.truncate(used);
        Ok(())
    }

    /// True if `import` names a git package that couldn't be fetched.
    pub(super) fn unfetched(&self, import: &Import) -> bool {
        self.unfetched.contains(&import.path[0].name)
    }

    /// True if `package`'s own folder has a folder `name` or a file `name.la`.
    fn local(&self, read: &mut Read<'_>, package: &Option<String>, name: &str) -> bool {
        let folder = self.module_root(package);
        exists(read, &folder.join(name)) || exists(read, &folder.join(format!("{name}.la")))
    }

    /// Where `import`, written in a module of `package`, leads, or the
    /// diagnostic that stops it: E0312 for a bare package, E0320 for a name
    /// that is both a listed package and a local folder.
    pub(super) fn resolve(
        &mut self,
        import: &Import,
        package: &Option<String>,
        read: &mut Read<'_>,
        base: &mut usize,
        loaded: &mut Loaded,
    ) -> Result<(Target, Option<Diagnostic>), LoadError> {
        let written = names(import);
        let first = &written[0];
        // `std.<module>` is the bundled standard library.
        if first == STD {
            return Ok(self.std_target(import, package, read, written));
        }
        let listed = self
            .listed
            .get(package)
            .is_some_and(|names| names.contains(first));
        if !listed {
            let mut path: Vec<String> = package.iter().cloned().collect();
            path.extend(written.iter().cloned());
            let mut file = self.module_root(package);
            file.extend(&written);
            file.set_extension("la");
            let package = package.clone();
            return Ok((
                Target {
                    path,
                    file,
                    package,
                },
                None,
            ));
        }
        let at = import_path_span(import);
        // The manifest first: its `source` decides where the file is.
        let first_package = Some(first.clone());
        self.read_manifest(&first_package, read, base, loaded)?;
        let mut file = self.module_root(&first_package);
        file.extend(&written[1..]);
        file.set_extension("la");
        let target = Target {
            path: written.clone(),
            file,
            package: Some(first.clone()),
        };
        // The package's entry, `lib.la` at its module root.
        let entry = self.module_root(&first_package).join(ENTRY);
        let has_entry = exists(read, &entry);
        if written.len() == 1 && has_entry {
            let target = Target {
                file: entry,
                ..target
            };
            let error =
                (package.is_some() && self.local(read, package, first)).then(|| clash(first, at));
            return Ok((target, error));
        }
        if written.len() == 1 {
            let d = Diagnostic::error("E0312", format!("`{first}` is a package, not a module"), at)
                .with_help(format!(
                    "import one of its modules, `import {first}.<module>;`, or give it an \
                     entry: a `{ENTRY}` in its source folder is `import {first};`"
                ));
            return Ok((target, Some(d)));
        }
        if written.len() == 2 && written[1] == "lib" && has_entry {
            let d = Diagnostic::error("E0312", format!("`{first}.lib` is `{first}`'s entry"), at)
                .with_help(format!("the entry is imported as `import {first};`"));
            return Ok((target, Some(d)));
        }
        if package.is_some() && self.local(read, package, first) {
            return Ok((target, Some(clash(first, at))));
        }
        // A module that doesn't exist is E0312 when it is read, not E0342.
        let closed = exists(read, &target.file)
            .then(|| self.closed(read, package, &written, at))
            .flatten();
        Ok((target, closed))
    }
}

/// E0343 at `entry`, a `path` entry of fetched package `package` that
/// leaves the repository it was fetched from.
fn left_repository(entry: &manifest::Entry, package: &Option<String>) -> Diagnostic {
    let owner = package.as_deref().unwrap_or("the program");
    Diagnostic::error(
        "E0343",
        format!(
            "package `{owner}`'s path entry `{}` leaves the repository it was fetched from",
            entry.name
        ),
        entry.span,
    )
    .with_primary_label(format!("`{}` is outside the repository", entry.path))
    .with_help(
        "a fetched package's path entries name folders of the same repository, at the same commit",
    )
}

/// A package's entry module, at its module root.
pub(super) const ENTRY: &str = "lib.la";

/// The reserved name of the standard library's package.
pub(super) const STD: &str = "std";

impl Packages {
    /// Where `import std.<module>` leads: the embedded module, with E0312
    /// for a name `lugha::STD` lacks and E0320 when the importing package
    /// has its own `std/` folder or `std.la`.
    fn std_target(
        &self,
        import: &Import,
        package: &Option<String>,
        read: &mut Read<'_>,
        written: Vec<String>,
    ) -> (Target, Option<Diagnostic>) {
        let at = import_path_span(import);
        let file = PathBuf::from(format!("<std>/{}.la", written[1..].join("/")));
        let module = written[1..].join(".");
        let known = crate::STD.iter().any(|(name, _)| *name == module);
        let target = Target {
            path: written.clone(),
            file,
            package: Some(STD.to_string()),
        };
        if package.as_deref() != Some(STD) && self.local(read, package, STD) {
            return (target, Some(clash(STD, at)));
        }
        if written.len() == 1 || !known {
            let modules: Vec<String> = crate::STD
                .iter()
                // A `$` module is internal to another std module.
                .filter(|(n, _)| !n.starts_with('$'))
                .map(|(n, _)| format!("`std.{n}`"))
                .collect();
            let d = Diagnostic::error(
                "E0312",
                format!("module `{}` not found", written.join(".")),
                at,
            )
            .with_help(format!(
                "the standard library's modules are {}",
                modules.join(", ")
            ));
            return (target, Some(d));
        }
        (target, None)
    }
}

/// E0322 for each `paths` or `include` folder and `c` file of a `[link]`
/// table that doesn't exist, at its line.
fn missing_link_files(read: &mut Read<'_>, folder: &Path, link: &LinkTable, loaded: &mut Loaded) {
    for key in [LinkKey::Paths, LinkKey::Include, LinkKey::C] {
        let Some(line) = link.line_of(key) else {
            continue;
        };
        for value in &line.values {
            let path = folder.join(value);
            if exists(read, &path) {
                continue;
            }
            let what = if key == LinkKey::C { "file" } else { "folder" };
            let d = Diagnostic::error(
                "E0322",
                format!("the `[link]` {what} `{value}` doesn't exist"),
                line.span,
            )
            .with_help(format!("there is no {what} `{}`", path.display()));
            loaded.diagnostics.push(d);
        }
    }
}
