//! Each unit's object kept between builds (`codegen::emit_units_from_mir`):
//! one slot per unit of a program, holding the object last made for it,
//! so the store stays one build's worth and an unchanged unit is linked
//! again without running LLVM.
//!
//! A slot's file is `<unit>-<key>-<bytes>.o`: the unit's name hashed, the
//! key of the code it was made from (mixed with lughac's own identity, so
//! a new lughac makes every object again), and the file's length. It is
//! installed by renaming a finished file into place, so a stopped or
//! concurrent build never leaves half an object, and a file whose length
//! isn't its name's is never linked. The store never fails a build: any
//! problem with it means compiling the unit afresh, silently.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::codegen::UnitStore;

/// The slots of one program's units.
pub(super) struct Slots {
    /// The folder holding them, or `None` when nothing is kept.
    dir: Option<PathBuf>,
    /// lughac's identity, mixed into every key.
    salt: u128,
    /// The slot files there when the build started, by name, with their
    /// length.
    found: HashMap<String, u64>,
    /// Temporary files made so far, for their names.
    made: AtomicUsize,
}

impl Slots {
    /// The slots in `dir`, which need not exist yet; `None` keeps nothing.
    pub(super) fn open(dir: Option<PathBuf>) -> Slots {
        let found = (dir.as_deref())
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|e| {
                let len = e.metadata().ok()?.len();
                Some((e.file_name().into_string().ok()?, len))
            })
            .collect();
        let salt = hash64(&super::freshness::lughac());
        Slots {
            dir,
            salt: u128::from(salt) << 64 | u128::from(salt),
            found,
            made: AtomicUsize::new(0),
        }
    }

    /// The slot file's name for unit `name`'s code keyed `key`, without its
    /// length.
    fn stem(&self, name: &str, key: u128) -> String {
        format!("{:016x}-{:032x}", hash64(name), key ^ self.salt)
    }
}

impl UnitStore for Slots {
    fn reuse(&self, name: &str, key: u128) -> Option<PathBuf> {
        let dir = self.dir.as_deref()?;
        let stem = self.stem(name, key);
        let (file, &len) = (self.found.iter()).find(|(f, _)| slot_of(f) == Some(stem.as_str()))?;
        // A file cut short or changed in place isn't the object it names.
        (declared_len(file) == Some(len)).then(|| dir.join(file))
    }

    fn keep(&self, name: &str, key: u128, object: &Path) {
        let Some(dir) = self.dir.as_deref() else {
            return;
        };
        // Best effort: an object not kept is only made again next time.
        let _ = self.install(dir, name, key, object);
    }
}

impl Slots {
    /// Copies `object` into `dir` as unit `name`'s slot for `key`, then
    /// removes the unit's older slot files.
    fn install(&self, dir: &Path, name: &str, key: u128, object: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let n = self.made.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".tmp-{}-{n}", std::process::id()));
        let len = std::fs::copy(object, &tmp)?;
        let stem = self.stem(name, key);
        let target = dir.join(format!("{stem}-{len}.o"));
        if let Err(e) = std::fs::rename(&tmp, &target) {
            // Not renamed into place: best effort, as the file is only ours.
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        let unit = format!("{:016x}-", hash64(name));
        for old in self.found.keys().filter(|f| f.starts_with(&unit)) {
            if slot_of(old) != Some(stem.as_str()) {
                // Another build may have removed it first: nothing to do then.
                let _ = std::fs::remove_file(dir.join(old));
            }
        }
        Ok(())
    }
}

/// A slot file's name without its length and extension:
/// `<unit>-<key>` of `<unit>-<key>-<bytes>.o`.
fn slot_of(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".o")?;
    stem.rsplit_once('-').map(|(slot, _)| slot)
}

/// The length a slot file's name gives.
fn declared_len(file: &str) -> Option<u64> {
    let stem = file.strip_suffix(".o")?;
    stem.rsplit_once('-')?.1.parse().ok()
}

/// A stable 64-bit hash of `text`, for names.
fn hash64(text: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Where the slots of a build go: `units` when the build says (a
/// package's `target/<profile>/units/<name>/`), else a folder under the
/// cache root named after everything that tells builds apart.
pub(super) fn slots_dir(units: Option<&Path>, apart: &str) -> Option<PathBuf> {
    if let Some(units) = units {
        return Some(units.to_path_buf());
    }
    let root = crate::modules::cache::root(|v| std::env::var_os(v))?;
    Some(root.join("units").join(format!("{:016x}", hash64(apart))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lugha-unit-cache-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp folder");
        dir
    }

    #[test]
    fn a_kept_object_is_reused_for_the_same_key_only() {
        let dir = temp();
        let object = dir.join("made.o");
        std::fs::write(&object, b"object bytes").unwrap();
        let slots = Slots::open(Some(dir.join("slots")));
        slots.keep("geo", 7, &object);
        let again = Slots::open(Some(dir.join("slots")));
        let reused = again.reuse("geo", 7).expect("kept");
        assert_eq!(std::fs::read(reused).unwrap(), b"object bytes");
        assert!(again.reuse("geo", 8).is_none());
        assert!(again.reuse("other", 7).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_object_replaces_the_units_old_one() {
        let dir = temp();
        let object = dir.join("made.o");
        std::fs::write(&object, b"one").unwrap();
        Slots::open(Some(dir.join("slots"))).keep("geo", 1, &object);
        std::fs::write(&object, b"two!").unwrap();
        Slots::open(Some(dir.join("slots"))).keep("geo", 2, &object);
        let files = std::fs::read_dir(dir.join("slots")).unwrap().count();
        assert_eq!(files, 1, "one slot per unit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_truncated_object_is_not_reused() {
        let dir = temp();
        let object = dir.join("made.o");
        std::fs::write(&object, b"object bytes").unwrap();
        Slots::open(Some(dir.join("slots"))).keep("geo", 7, &object);
        for entry in std::fs::read_dir(dir.join("slots")).unwrap() {
            std::fs::write(entry.unwrap().path(), b"obj").unwrap();
        }
        assert!(
            Slots::open(Some(dir.join("slots")))
                .reuse("geo", 7)
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_folder_keeps_nothing_and_fails_nothing() {
        let slots = Slots::open(None);
        slots.keep("geo", 7, Path::new("/nonexistent/made.o"));
        assert!(slots.reuse("geo", 7).is_none());
    }

    #[test]
    fn a_slot_files_name_splits_into_slot_and_length() {
        assert_eq!(slot_of("ab-cd-12.o"), Some("ab-cd"));
        assert_eq!(declared_len("ab-cd-12.o"), Some(12));
        assert_eq!(slot_of(".tmp-1-0"), None);
    }
}
