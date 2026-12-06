//! `lughac api`: a package's public API, printed, written to `lugha.api`
//! beside its `lugha.toml`, or compared with that file, with the verdict
//! (breaking, minor or none) and the version it needs.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::Output;
use super::api_abi;
use super::api_diff::{self, HEADER, Impact};
use super::fmt::la_files;
use super::pipeline::{self, Failure};
use super::render::Report;
use super::source::Source;
use crate::check::{self, api::Api};
use crate::modules::fetch::Mode;
use crate::modules::manifest::{self, MANIFEST};
use crate::modules::version::Version;

/// The file the API is kept in, beside the package's manifest.
const FILE: &str = "lugha.api";

/// What `lughac api` was asked to do with the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Print it.
    Print,
    /// Write it to `lugha.api`.
    Write,
    /// Compare it with `lugha.api`.
    Check,
}

/// The package a `lughac api` runs on.
struct Package {
    /// Its folder, where `lugha.toml` and `lugha.api` are.
    folder: PathBuf,
    name: String,
    version: Version,
    /// The folder its modules are in.
    source: PathBuf,
}

/// An error that isn't the program's: exit 2.
fn refused(name: &str, message: impl Into<String>) -> Failure {
    Failure::Internal(
        Source::single(name.to_string(), ""),
        Box::new(Report::internal(message, None)),
    )
}

/// Runs `lughac api` on the package at `path` (its folder or its
/// manifest; the current folder without one): the exit code.
///
/// # Errors
///
/// The package's diagnostics when it doesn't check (exit 1); a missing
/// package, an unreadable file or a `lugha.api` of another format (exit 2).
pub(super) fn api(
    path: Option<&Path>,
    action: Action,
    mode: Mode,
    out: &mut Output,
) -> Result<u8, Failure> {
    let package = package(path.unwrap_or(Path::new(".")))?;
    let (api, abi) = checked(&package, mode, out)?;
    let text = render(&api, &abi, &package.name, package.version);
    let file = package.folder.join(FILE);
    let shown = file.display().to_string();
    match action {
        Action::Print => {
            out.print(&text);
            Ok(0)
        }
        Action::Write => {
            refuse_link(&file)?;
            write(&package.folder, &text)
                .map_err(|e| refused(&shown, format!("cannot write `{shown}`: {e}")))?;
            out.print(&format!(
                "wrote {FILE}: the public API of {} {}\n",
                package.name, package.version
            ));
            Ok(0)
        }
        Action::Check => check(&package, &file, &text, out),
    }
}

/// The package at `path`: its manifest must name it.
fn package(path: &Path) -> Result<Package, Failure> {
    let folder = match path.file_name() {
        Some(name) if name == MANIFEST => path.parent().unwrap_or(Path::new(".")),
        _ => path,
    };
    let manifest_path = folder.join(MANIFEST);
    let shown = manifest_path.display().to_string();
    let needs = "`lughac api` needs a package: a `lugha.toml` with `[package] name`";
    let text = match std::fs::read_to_string(&manifest_path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(refused(&shown, needs)),
        Err(e) => return Err(refused(&shown, format!("cannot read `{shown}`: {e}"))),
    };
    let (manifest, errors) = manifest::parse(&text, 0);
    if !errors.is_empty() {
        return Err(Failure::Program(Source::single(shown, &text), errors));
    }
    let Some(name) = manifest.package.name else {
        return Err(refused(&shown, needs));
    };
    let source = match &manifest.package.source {
        Some(source) => folder.join(source),
        None => folder.to_path_buf(),
    };
    Ok(Package {
        folder: folder.to_path_buf(),
        name,
        version: manifest.package.version.unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
        }),
        source,
    })
}

/// Checks every module of `package` (its files without `fun main`) as
/// `lughac test` checks a package folder, printing the warnings, and gives
/// their public API.
fn checked(package: &Package, mode: Mode, out: &mut Output) -> Result<(Api, Vec<String>), Failure> {
    let shown = package.source.display().to_string();
    let mut files = Vec::new();
    la_files(&package.source, &mut files)
        .map_err(|e| refused(&shown, format!("cannot read `{shown}`: {e}")))?;
    files.retain(|file| {
        // An unreadable file is reported by the load below.
        !std::fs::read(file).is_ok_and(|text| crate::modules::declares_main(&text))
    });
    if files.is_empty() {
        let message = format!(
            "package `{}` has no modules: no `.la` file without `fun main` under `{shown}`",
            package.name
        );
        return Err(refused(&shown, message));
    }
    let mut read = |file: &Path| std::fs::read(file);
    let loaded = pipeline::loaded_all(&files, mode, &mut read, (true, false, true))?;
    let mut front = pipeline::parse_loaded(loaded)?;
    let (start, prelude_errors) = pipeline::add_prelude(&mut front);
    match check::check_api(&pipeline::units(&front.modules), &package.name) {
        Ok((mut api, warnings)) if prelude_errors.is_empty() => {
            api.modules.retain(|m| doors(package).contains(&m.path));
            front.warnings.extend(warnings);
            out.diagnostics(&front.source, &front.warnings);
            let own = front
                .modules
                .iter()
                .filter(|m| m.path.first() == Some(&package.name));
            let abi = api_abi::section(own, &api);
            Ok((api, abi))
        }
        Ok(_) => Err(pipeline::prelude_failure(&front.source, &prelude_errors)),
        Err(errors) => Err(pipeline::check_failure(front.source, errors, start)),
    }
}

/// The modules other packages may import, as written in an import: the
/// entry and each module its `lib.la` re-exports whole; none without one.
/// A `lib.la` that doesn't parse has already failed the check.
fn doors(package: &Package) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(package.source.join("lib.la")) else {
        return Vec::new();
    };
    let opened = crate::modules::opened_by(&text).unwrap_or_default();
    let name = &package.name;
    std::iter::once(name.clone())
        .chain(opened.iter().map(|p| format!("{name}.{}", p.join("."))))
        .collect()
}

/// `api` as `lugha.api` holds it: the format's line, the package's name and
/// version, then each module with items and the `abi c` section's `abi`
/// lines, if any, each indented.
pub(super) fn render(api: &Api, abi: &[String], name: &str, version: Version) -> String {
    let mut text = format!("{HEADER}\npackage {name} {version}\n");
    for module in api.modules.iter().filter(|m| !m.items.is_empty()) {
        text.push_str(&format!("\nmodule {}\n", module.path));
        for item in &module.items {
            text.push_str(&format!("  {}\n", item.line));
        }
    }
    if !abi.is_empty() {
        text.push_str(&format!("\n{}\n", api_abi::SECTION));
        for line in abi {
            text.push_str(&format!("  {line}\n"));
        }
    }
    text
}

/// Exit 2 when `file` is a symbolic link: `lughac api` reads and writes
/// only a file of its own there.
fn refuse_link(file: &Path) -> Result<(), Failure> {
    let shown = file.display().to_string();
    match std::fs::symlink_metadata(file) {
        Ok(meta) if meta.file_type().is_symlink() => Err(refused(
            &shown,
            format!("`{shown}` is a link: `lughac api` reads and writes only a plain file there"),
        )),
        _ => Ok(()),
    }
}

/// Writes `text` to `lugha.api` in `folder` through `lugha.api.new` and a
/// rename, so a reader never sees half a file.
fn write(folder: &Path, text: &str) -> io::Result<()> {
    let temp = folder.join(format!("{FILE}.new"));
    // A leftover from a run that stopped; removing a link never touches
    // what it points to, and `create_new` below never follows one.
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&temp, folder.join(FILE)));
    if written.is_err() {
        // Best effort: `lugha.api` is untouched; a leftover is the only harm.
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// `--check`: exit 0 and silent when `file` holds `text`; else exit 1
/// with each change, the verdict and the version it needs.
fn check(package: &Package, file: &Path, text: &str, out: &mut Output) -> Result<u8, Failure> {
    refuse_link(file)?;
    let shown = file.display().to_string();
    let old = match std::fs::read_to_string(file) {
        Ok(old) => old,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            out.print(&format!(
                "no {FILE} yet: run `lughac api --write` to record the public API of {} {}\n",
                package.name, package.version
            ));
            return Ok(1);
        }
        Err(e) => return Err(refused(&shown, format!("cannot read `{shown}`: {e}"))),
    };
    if old == text {
        return Ok(0);
    }
    let Some(before) = api_diff::parse(&old) else {
        let message = format!("`{shown}` was written by a newer lughac, or isn't one");
        return Err(refused(&shown, message));
    };
    let now = api_diff::parse(text).expect("the API this lughac renders starts with its header");
    let changes = api_diff::changes(&before, &now, &package.name);
    let worst = changes
        .iter()
        .map(|c| c.impact)
        .max()
        .unwrap_or(Impact::None);
    let why = if changes.is_empty() {
        "its version or layout changed"
    } else {
        "the public API changed"
    };
    let mut report = format!("{FILE} is out of date: {why}\n");
    for change in &changes {
        report.push_str(&format!("  {:<10}{}\n", change.impact.word(), change.text));
    }
    report.push_str(&verdict(package, before.version, worst));
    report.push_str("run `lughac api --write` to accept the change\n");
    out.print(&report);
    Ok(1)
}

/// `verdict: breaking; geo 1.2.0 needs version 2.0.0`, from the version
/// `lugha.api` recorded, saying when `lugha.toml`'s already reaches it.
fn verdict(package: &Package, recorded: Option<Version>, worst: Impact) -> String {
    let Some(from) = recorded.filter(|_| worst != Impact::None) else {
        return format!("verdict: {}\n", worst.word());
    };
    let needs = api_diff::needed(from, worst);
    let reached = if package.version >= needs {
        format!(", which lugha.toml's {} reaches", package.version)
    } else {
        String::new()
    };
    format!(
        "verdict: {}; {} {from} needs version {needs}{reached}\n",
        worst.word(),
        package.name
    )
}
