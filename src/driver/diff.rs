//! `lughac diff OLD [NEW]`: the package governing the current folder,
//! loaded and checked at two revisions (or folders), compared definition
//! by definition. A git revision is read with `git_read`, never checked
//! out; a folder (an argument ending in `/`) from the disk.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::Output;
use super::api_diff::{self, Impact};
use super::diff_compare::{self, Change};
use super::diff_identity::{self, Definition};
use super::pipeline::{self, Failure};
use super::render::Report;
use super::source::Source;
use crate::check::facts::FunctionFacts;
use crate::modules::fetch::Mode;
use crate::modules::git_read::Tree;
use crate::modules::layout::{Governing, LoadEnv, governing};
use crate::modules::manifest::{self, MANIFEST};
use crate::modules::paths::normalized;
use crate::modules::version::Version;

/// The version of a package that declares none.
const ZERO: Version = Version {
    major: 0,
    minor: 0,
    patch: 0,
};

/// One side of the diff, checked.
pub(super) struct Side {
    /// How the report names it: `v0.3.0, 4e1c2a9`, `working files`, `old/`.
    pub label: String,
    /// The revision or folder as given; `None` for the files on disk.
    pub rev: Option<String>,
    /// The revision's commit, 40 hex digits.
    pub commit: Option<String>,
    pub version: Version,
    pub definitions: Vec<Definition>,
    pub facts: BTreeMap<String, FunctionFacts>,
    /// Its `lugha.api` text, for the API verdict.
    pub api: String,
    /// Its files, for line numbers.
    pub source: Source,
}

/// What `lughac diff` found.
pub(super) struct Found {
    pub old: Side,
    pub new: Side,
    pub changes: Vec<Change>,
    /// `lughac api --check`'s changes between the sides, and the worst.
    pub api: Vec<api_diff::Change>,
    pub verdict: Impact,
}

/// An error that isn't the program's: exit 2.
fn refused(message: impl Into<String>) -> Failure {
    Failure::Internal(
        Source::single("", ""),
        Box::new(Report::internal(message, None)),
    )
}

/// Runs `lughac diff`: the exit code.
///
/// # Errors
///
/// A side's diagnostics when it doesn't check (exit 1, after a line naming
/// the side); a bad argument, an unknown revision or no package (exit 2).
pub(super) fn diff(
    old: &str,
    new: Option<&str>,
    json: bool,
    mode: Mode,
    out: &mut Output,
) -> Result<u8, Failure> {
    let cwd = std::env::current_dir().map_err(|e| refused(format!("no current folder: {e}")))?;
    // Resolved as `git` resolves the repository's top, so paths compare.
    let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
    let env = LoadEnv {
        cwd: cwd.clone(),
        ..super::update::env(mode)
    };
    let here = package_folder(Path::new(""), &env)?;
    let old = side(old, &here, &cwd, mode, out)?;
    let new = side(new.unwrap_or(""), &here, &cwd, mode, out)?;
    let (package, report) = compared(old, new)?;
    let text = match json {
        true => super::diff_render::json(&package, &report),
        false => super::diff_render::human(&package, &report),
    };
    out.print(&text);
    Ok(0)
}

/// The folder of the package governing `from`.
fn package_folder(from: &Path, env: &LoadEnv) -> Result<PathBuf, Failure> {
    let mut read = |p: &Path| std::fs::read(p);
    match governing(from, &mut read, env) {
        Governing::Manifest(folder) => Ok(folder),
        Governing::Workspace(_) => Err(refused(
            "this is a workspace's top folder: run `lughac diff` from a member's folder",
        )),
        Governing::Nothing => Err(refused(
            "`lughac diff` compares a package: run it in a folder with a `lugha.toml`",
        )),
    }
}

/// Loads and checks one side: `arg` a revision, a folder ending in `/`,
/// or empty for the files on disk.
fn side(arg: &str, here: &Path, cwd: &Path, mode: Mode, out: &mut Output) -> Result<Side, Failure> {
    if arg.is_empty() {
        return checked(("working files".into(), None), here, None, cwd, mode, out);
    }
    if arg.ends_with('/') || arg.ends_with(std::path::MAIN_SEPARATOR) {
        let env = LoadEnv {
            cwd: cwd.to_path_buf(),
            ..super::update::env(mode)
        };
        let folder = package_folder(Path::new(arg), &env)?;
        return checked((arg.to_string(), Some(arg)), &folder, None, cwd, mode, out);
    }
    let tree = Tree::open(cwd, arg).map_err(refused)?;
    let label = format!("{arg}, {}", &tree.commit[..7]);
    checked((label, Some(arg)), here, Some(&tree), cwd, mode, out)
}

/// Loads the package in `folder` as `lughac api` does, from `tree` when
/// given, and checks it three ways: its API, its facts, its names.
fn checked(
    (label, rev): (String, Option<&str>),
    folder: &Path,
    tree: Option<&Tree>,
    cwd: &Path,
    mode: Mode,
    out: &mut Output,
) -> Result<Side, Failure> {
    let mut read = |p: &Path| match tree {
        Some(t) => t
            .read(&normalized(&cwd.join(p)))
            .unwrap_or_else(|| std::fs::read(p)),
        None => std::fs::read(p),
    };
    let file = folder.join(MANIFEST);
    let text = read(&file)
        .map_err(|e| refused(format!("{label}: cannot read `{}`: {e}", file.display())))?;
    let (manifest, _) = manifest::parse(&String::from_utf8_lossy(&text), 0);
    let Some(name) = manifest.package.name else {
        return Err(refused(format!(
            "{label}: `{}` names no package: `lughac diff` needs `[package] name`",
            file.display()
        )));
    };
    let source = manifest
        .package
        .source
        .map_or(folder.to_path_buf(), |s| folder.join(s));
    let mut files = match tree {
        Some(t) => t
            .la_files(&normalized(&cwd.join(&source)))
            .into_iter()
            .map(|f| relative(&f, cwd))
            .collect(),
        None => {
            let mut found = Vec::new();
            super::fmt::la_files(&source, &mut found)
                .map_err(|e| refused(format!("cannot read `{}`: {e}", source.display())))?;
            found
        }
    };
    files.retain(|f| !read(f).is_ok_and(|t| crate::modules::declares_main(&t)));
    if files.is_empty() {
        return Err(refused(format!("{label}: package `{name}` has no modules")));
    }
    let loaded = pipeline::loaded_all(&files, mode, &mut read, (false, false, true));
    let loaded = loaded.map_err(|f| at(out, &label, f))?;
    let mut front = pipeline::parse_loaded(loaded).map_err(|f| at(out, &label, f))?;
    let (start, prelude_errors) = pipeline::add_prelude(&mut front);
    let units = pipeline::units(&front.modules);
    let api = match crate::check::check_api(&units, &name) {
        Ok(_) if !prelude_errors.is_empty() => {
            return Err(pipeline::prelude_failure(&front.source, &prelude_errors));
        }
        Ok((mut api, _)) => {
            let doors = doors(&name, &source, &mut read);
            api.modules.retain(|m| doors.contains(&m.path));
            let own = front
                .modules
                .iter()
                .filter(|m| m.path.first() == Some(&name));
            let abi = super::api_abi::section(own, &api);
            let version = manifest.package.version.unwrap_or(ZERO);
            super::api::render(&api, &abi, &name, version)
        }
        Err(errors) => {
            let failure = pipeline::check_failure(front.source, errors, start);
            return Err(at(out, &label, failure));
        }
    };
    let first = units.first().map(|u| u.path.join(".")).unwrap_or_default();
    let facts = crate::check::check_facts(&units)
        .map(|(f, _)| diff_compare::facts_by_key(f, &first))
        .unwrap_or_default();
    let partial = crate::check::check_partial(&units);
    let definitions = diff_identity::definitions(&front.modules, &partial, &name);
    Ok(Side {
        label,
        rev: rev.map(str::to_string),
        commit: tree.map(|t| t.commit.clone()),
        version: manifest.package.version.unwrap_or(ZERO),
        definitions,
        facts,
        api,
        source: front.source,
    })
}

/// `failure`, after a line naming the side it is at when it is the
/// program's errors: an old revision may not check under today's rules.
fn at(out: &mut Output, label: &str, failure: Failure) -> Failure {
    if let Failure::Program(..) = failure {
        out.error(&format!("at {label}:"));
    }
    failure
}

/// `file` (absolute) relative to `cwd` when inside it, as messages show it.
fn relative(file: &Path, cwd: &Path) -> PathBuf {
    file.strip_prefix(cwd)
        .map_or_else(|_| file.to_path_buf(), Path::to_path_buf)
}

/// The modules other packages may import: the entry and the modules its
/// `lib.la` re-exports whole, read through `read`.
fn doors(name: &str, source: &Path, read: &mut crate::modules::Read<'_>) -> Vec<String> {
    let Ok(text) = read(&source.join("lib.la")) else {
        return Vec::new();
    };
    let opened = crate::modules::opened_by(&String::from_utf8_lossy(&text)).unwrap_or_default();
    std::iter::once(name.to_string())
        .chain(opened.iter().map(|p| format!("{name}.{}", p.join("."))))
        .collect()
}

/// The two sides compared: the package's name and the report.
fn compared(old: Side, new: Side) -> Result<(String, Found), Failure> {
    let package = new
        .definitions
        .first()
        .or(old.definitions.first())
        .and_then(|d| d.key.split('.').next())
        .unwrap_or_default()
        .to_string();
    let changes = diff_compare::compare(&old.definitions, &new.definitions, &old.facts, &new.facts);
    let snapshot = |text: &str| {
        api_diff::parse(text).ok_or_else(|| refused("the API text didn't parse: a lughac bug"))
    };
    let api = api_diff::changes(&snapshot(&old.api)?, &snapshot(&new.api)?, &package);
    let verdict = api.iter().map(|c| c.impact).max().unwrap_or(Impact::None);
    Ok((
        package,
        Found {
            old,
            new,
            changes,
            api,
            verdict,
        },
    ))
}
