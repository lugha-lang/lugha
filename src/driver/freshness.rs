//! A build's fingerprint: every input it reads, each named with its own
//! fingerprint, kept beside the output in `.fingerprint/<name>`. When the
//! next build's matches and the output is there, the build is skipped.
//! The file is text so a person can see which input changed.

use std::path::{Path, PathBuf};

use crate::link::reuse;

/// The environment variables a build reads, by exact name or prefix:
/// they change what is built. Those a program only reads when it runs
/// (`LUGHA_WORKERS`, `LUGHA_RC_REPORT`, …) are left out, so switching
/// them never rebuilds.
const BUILD_VARIABLES: &[&str] = &[
    "LUGHA_CC",
    "LUGHA_RC_CHECK",
    "LUGHA_CALL_COSTS",
    "LUGHA_OPENSSL_",
    "LUGHA_LIBS_",
    "LUGHA_INCLUDE_",
    "ANDROID_NDK_HOME",
    "ANDROID_NDK_ROOT",
    "PKG_CONFIG_",
];

/// lughac's own executable, by version, path, size and modification
/// time, one per line: what changes with any build of lughac.
pub(super) fn lughac() -> String {
    let exe = std::env::current_exe().ok();
    let meta = exe.as_ref().and_then(|e| std::fs::metadata(e).ok());
    let stamp = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}\n{}\n{}\n{stamp}",
        env!("CARGO_PKG_VERSION"),
        exe.as_deref().unwrap_or(Path::new("")).display(),
        meta.map_or(0, |m| m.len()),
    )
}

/// What one build read, in order.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Print {
    lines: Vec<(String, u64)>,
}

impl Print {
    /// Adds the input `name` holding `bytes`.
    pub(super) fn add(&mut self, name: impl Into<String>, bytes: &[u8]) {
        self.lines.push((name.into(), reuse_hash(bytes)));
    }

    /// Adds inputs already fingerprinted.
    pub(super) fn extend(&mut self, prints: Vec<(String, u64)>) {
        self.lines.extend(prints);
    }

    /// One `<fingerprint> <input>` line per input.
    pub(super) fn text(&self) -> String {
        self.lines
            .iter()
            .map(|(name, print)| format!("{print:016x} {name}\n"))
            .collect()
    }

    /// Adds every file of `source`, by name and text: the program's
    /// modules, the packages' and std's, the manifests and the lock.
    pub(super) fn add_sources(&mut self, source: &super::source::Source) {
        for file in &source.files {
            self.add(format!("source {}", file.name), file.text.as_bytes());
        }
    }

    /// Adds lughac's own executable, by path, size and modification time:
    /// any build of lughac (its prelude and std inside it) changes them,
    /// and hashing its contents on every run would cost more than it saves.
    pub(super) fn add_lughac(&mut self) {
        self.add("lughac", lughac().as_bytes());
    }

    /// Adds the build-time variables among `vars`, sorted by name.
    pub(super) fn add_env(&mut self, vars: impl Iterator<Item = (String, String)>) {
        let mut counted: Vec<(String, String)> = vars.filter(|(name, _)| counts(name)).collect();
        counted.sort();
        for (name, value) in counted {
            self.add(format!("env {name}"), value.as_bytes());
        }
    }

    /// Adds the link's inputs; `false` when a C file has no cached object,
    /// so the build can't be skipped.
    pub(super) fn add_link(
        &mut self,
        plan: &crate::link::Plan,
        cc: crate::link::compiler::Compiler,
        system: crate::link::System,
    ) -> bool {
        match reuse::prints(plan, cc, system) {
            Some(prints) => {
                self.extend(prints);
                true
            }
            None => false,
        }
    }
}

/// True if the variable `name` changes what a build makes.
fn counts(name: &str) -> bool {
    BUILD_VARIABLES
        .iter()
        .any(|v| name == *v || (v.ends_with('_') && name.starts_with(v)))
}

/// The fingerprint of `bytes`, as the object cache takes them.
fn reuse_hash(bytes: &[u8]) -> u64 {
    crate::link::fingerprint(bytes)
}

/// Where the fingerprint of the output `output` is kept.
pub(super) fn print_file(output: &Path) -> PathBuf {
    let name = output.file_name().unwrap_or(output.as_os_str());
    output.with_file_name(".fingerprint").join(name)
}

/// True if `output` exists and its kept fingerprint is `print`. A file
/// that is missing, unreadable or garbled only means building again.
pub(super) fn fresh(output: &Path, print: &Print) -> bool {
    output.is_file()
        && std::fs::read_to_string(print_file(output)).is_ok_and(|kept| kept == print.text())
}

/// Keeps `print` as `output`'s fingerprint, through a temporary file
/// renamed into place, so a reader sees a whole fingerprint or none.
pub(super) fn keep(output: &Path, print: &Print) -> std::io::Result<()> {
    let file = print_file(output);
    let folder = file.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(folder)?;
    let name = file
        .file_name()
        .unwrap_or(file.as_os_str())
        .to_string_lossy();
    let temp = folder.join(format!(".{name}.{}", std::process::id()));
    std::fs::write(&temp, print.text())?;
    std::fs::rename(&temp, &file)
}

/// Forgets `output`'s fingerprint, before the output is replaced: a build
/// stopped half way then never looks fresh.
pub(super) fn forget(output: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(print_file(output)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "freshness_tests.rs"]
mod tests;
