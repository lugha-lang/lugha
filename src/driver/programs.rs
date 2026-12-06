//! Which file a command builds: a `.la` file as given, or a program
//! named in the `[programs]` table of the `lugha.toml` the lookup finds
//! from the current folder, the first one when none is named.

use std::path::{Path, PathBuf};

use super::cli::Command;
use super::linking::default_output;
use super::pipeline::Failure;
use super::source::Source;
use crate::codegen::Target;
use crate::diagnostic::Diagnostic;
use crate::modules::Read;
use crate::modules::fetch::Mode;
use crate::modules::layout::{Governing, LoadEnv, governing};
use crate::modules::manifest::{self, MANIFEST};

/// Why no file was picked.
pub(super) enum Refusal {
    /// Nothing names a program: a usage error, exit 2.
    Usage(String),
    /// The manifest's table is wrong (E0321) or names a missing file (E0322).
    Program(Failure),
}

/// The file `program` means, read from `here` (the current folder, as a
/// relative path: `""`), and the program's name when it was picked from
/// the table.
pub(super) fn pick(
    program: Option<&Path>,
    read: &mut Read<'_>,
    env: &LoadEnv,
) -> Result<(PathBuf, Option<String>), Refusal> {
    if let Some(file) = program.filter(|p| p.extension().is_some_and(|e| e == "la")) {
        return Ok((file.to_path_buf(), None));
    }
    let asked = program.map(|p| p.to_string_lossy().into_owned());
    let folder = match governing(Path::new(""), read, env) {
        Governing::Manifest(folder) => folder,
        Governing::Workspace(_) => {
            return Err(Refusal::Usage(format!(
                "this is a workspace's top folder: its members have their own programs; \
                 run from a member's folder, or give a file{}",
                hint(asked.as_deref())
            )));
        }
        Governing::Nothing => {
            return Err(Refusal::Usage(format!(
                "no `lugha.toml` here to name {}: give a file, or list programs under \
                 `[programs]` in a `lugha.toml`{}",
                asked
                    .as_deref()
                    .map_or("a program".into(), |a| format!("`{a}`")),
                hint(asked.as_deref())
            )));
        }
    };
    let file = folder.join(MANIFEST);
    let text = match read(&file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            return Err(Refusal::Usage(format!(
                "cannot read `{}`: {e}",
                shown(&file)
            )));
        }
    };
    let (parsed, errors) = manifest::parse(&text, 0);
    let programs = &parsed.programs.programs;
    let found = match &asked {
        Some(name) => programs.iter().find(|p| p.name == *name),
        None => programs.first(),
    };
    let Some(found) = found else {
        // A malformed `[programs]` line may be the one asked for: say so first.
        if !errors.is_empty() {
            let source = Source::single(shown(&file), text);
            return Err(Refusal::Program(Failure::Program(source, errors)));
        }
        return Err(Refusal::Usage(missing(
            &file,
            asked.as_deref(),
            &parsed,
            read,
        )));
    };
    let main = folder.join(&found.path);
    if !exists(read, &main) {
        let d = Diagnostic::error(
            "E0322",
            format!("program `{}`'s file doesn't exist", found.name),
            found.span,
        )
        .with_help(format!("there is no file `{}`", shown(&main)));
        let source = Source::single(shown(&file), text);
        return Err(Refusal::Program(Failure::Program(source, vec![d])));
    }
    Ok((main, Some(found.name.clone())))
}

/// The usage error for a name the table doesn't list, or a manifest
/// without one: the names it has, or the table to add.
fn missing(
    file: &Path,
    asked: Option<&str>,
    parsed: &manifest::Manifest,
    read: &mut Read<'_>,
) -> String {
    let names: Vec<&str> = parsed
        .programs
        .programs
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    if let (Some(name), false) = (asked, names.is_empty()) {
        return format!(
            "`{}` has no program `{name}`; its programs: {}{}",
            shown(file),
            names.join(", "),
            hint(Some(name))
        );
    }
    let folder = file.parent().unwrap_or(Path::new(""));
    let mut table = String::from("[programs]\n");
    for stem in cmd_files(folder, read) {
        table.push_str(&format!("{stem} = \"cmd/{stem}.la\"\n"));
    }
    if table.lines().count() == 1 {
        table.push_str("main = \"cmd/main.la\"\n");
    }
    format!(
        "`{}` lists no programs: add them, the first is the default{}\n\n{table}",
        shown(file),
        hint(asked)
    )
}

/// The `.la` files in `folder/cmd`, by stem, sorted: a start for the table.
fn cmd_files(folder: &Path, read: &mut Read<'_>) -> Vec<String> {
    let dir = folder.join("cmd");
    // Only a start for the help: a folder that can't be listed suggests nothing.
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut stems: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "la") && exists(read, p))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_string()))
        .collect();
    stems.sort();
    stems
}

/// For a name that may have been meant as a file: how to give one.
fn hint(asked: Option<&str>) -> String {
    match asked {
        Some(name) if !name.ends_with(".la") => {
            format!(" (for a file, write it with `.la`: `{name}.la`)")
        }
        _ => String::new(),
    }
}

/// True if `path` exists: reading a folder fails otherwise than `NotFound`.
fn exists(read: &mut Read<'_>, path: &Path) -> bool {
    match read(path) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// `path` as messages show it: without a leading `./`.
fn shown(path: &Path) -> String {
    path.display().to_string()
}

/// Sets the file of a command that builds a program, picked from its
/// argument; for `build` of a named program without `-o`, the output is
/// the program's name.
pub(super) fn settle(command: &mut Command) -> Result<(), Refusal> {
    let mut read = |p: &Path| std::fs::read(p);
    let env = super::update::env(Mode::default());
    match command {
        Command::Build {
            program,
            file,
            output,
            target,
            shared,
            emit,
            ..
        } => {
            let (picked, name) = pick(program.as_deref(), &mut read, &env)?;
            *file = picked;
            if let (Some(name), None, false, None) = (name, output.as_ref(), *shared, emit) {
                let target = (*target).map_or(Target::native(), Into::into);
                *output = Some(default_output(Path::new(&format!("{name}.la")), target));
            }
        }
        Command::Run { program, file, .. }
        | Command::Check { program, file, .. }
        | Command::Facts { program, file, .. }
        | Command::Update { program, file, .. } => {
            *file = pick(program.as_deref(), &mut read, &env)?.0;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
#[path = "programs_tests.rs"]
mod tests;
