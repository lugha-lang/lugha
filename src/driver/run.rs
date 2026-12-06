//! Running a built program, and the private temporary folders builds
//! and runs work in.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::pipeline::{Failure, Front, build, internal, temp_error};
use crate::codegen::{Cpu, Instruments, OptLevel, Target};

/// Builds `front` and runs it with inherited standard streams through
/// `runner`, passing `args` to the program: into a temp dir, or with
/// `place` (the main file and the output in its package's target folder)
/// there, reusing the last build when nothing it read changed.
///
/// Returns the program's exit code, or 128 + N if signal N killed it, as a shell reports it.
pub(super) fn run(
    front: &Front,
    code: (OptLevel, Cpu, Target, Instruments),
    runner: &super::emulate::Runner,
    args: &[String],
    place: Option<(&Path, PathBuf)>,
) -> Result<u8, Failure> {
    let temp;
    let exe = match place {
        Some((file, out)) => {
            super::target_dir::build(front, code, (file, false, None), &out)?;
            out
        }
        None => {
            temp = TempDir::new().map_err(|e| internal(&front.source, temp_error(e)))?;
            let exe = temp.path.join("prog");
            build(front, code, &exe)?;
            exe
        }
    };
    let status = runner.command(&exe).args(args).status().map_err(|e| {
        internal(
            &front.source,
            format!("cannot run the compiled program: {e}"),
        )
    })?;
    Ok(exit_code(status))
}

/// A finished program's exit code as a shell reports it: its own, or
/// 128 + N if signal N killed it.
#[cfg(unix)]
fn exit_code(status: std::process::ExitStatus) -> u8 {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        // Exit codes are already 0–255 on Unix; truncation is a no-op.
        (Some(code), _) => code as u8,
        (None, Some(signal)) => 128u8.wrapping_add(signal as u8),
        (None, None) => 1,
    }
}

/// A finished program's exit code: Windows has no signals, and its codes
/// are 32 bits wide, of which the low 8 are kept, as a shell's `$?` does.
#[cfg(not(unix))]
fn exit_code(status: std::process::ExitStatus) -> u8 {
    status.code().map_or(1, |code| code as u8)
}

/// A private temporary directory, removed on drop.
pub(super) struct TempDir {
    pub(super) path: PathBuf,
}

impl TempDir {
    pub(super) fn new() -> io::Result<Self> {
        TempDir::new_in(&std::env::temp_dir())
    }

    /// A fresh folder in `parent`, named for this process and a count.
    pub(super) fn new_in(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let pid = std::process::id();
        let mut tries = 0;
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("lughac-{pid}-{n}"));
            // `create_dir`, not `create_dir_all`: never reuse a directory
            // someone planted. One left by an earlier process with this id
            // (Windows reuses ids quickly, and can't remove an executable
            // still open) is passed over for the next name.
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(TempDir { path }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < 1000 => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir is harmless and must not hide the real result.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::TempDir;

    #[test]
    fn a_temp_dir_passes_over_names_already_taken() {
        let parent = TempDir::new().expect("a temp dir");
        let first = TempDir::new_in(&parent.path).expect("a temp dir");
        let name = first
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        // The next few names, taken as a leftover from an earlier process
        // with this id would have taken them.
        let (prefix, n) = name.rsplit_once('-').unwrap();
        let n: usize = n.parse().unwrap();
        for next in n + 1..n + 4 {
            std::fs::create_dir(parent.path.join(format!("{prefix}-{next}"))).unwrap();
        }
        let fresh = TempDir::new_in(&parent.path).expect("a fresh name");
        assert!(fresh.path.read_dir().unwrap().next().is_none());
        assert_ne!(fresh.path, first.path);
    }
}
