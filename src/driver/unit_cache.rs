//! Each unit's object kept between builds (`codegen::emit_units_from_mir`):
//! one slot per unit of a program, holding the object last made for it,
//! so the store stays one build's worth and an unchanged unit is linked
//! again without running LLVM.
//!
//! A slot is two files. `<unit>-<key>-<ir>-<bytes>.o` is the object: the
//! unit's name hashed, the key it was made under (mixed with lughac's own
//! identity, so a new lughac makes every object again), its IR's hash (0
//! unless made with the check on) and the file's length. `<unit>-<key>.deps`
//! lists the bodies its code named, one a line: `d name` for one it
//! defines, `s name` for one it declares. Each is installed by renaming a
//! finished file into place, the list first, so a stopped or concurrent
//! build never leaves half of either, and a file whose length isn't its
//! name's is never linked. The store never fails a build: any problem with
//! it means compiling the unit afresh, silently.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::codegen::{Dep, Made, UnitStore};

/// The slots of one program's units.
pub(super) struct Slots {
    /// The folder holding them, or `None` when nothing is kept.
    dir: Option<PathBuf>,
    /// lughac's identity, mixed into every key.
    salt: u128,
    /// The names of the slot files there when the build started.
    found: HashSet<String>,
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
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        let salt = hash64(&super::freshness::lughac());
        Slots {
            dir,
            salt: u128::from(salt) << 64 | u128::from(salt),
            found,
            made: AtomicUsize::new(0),
        }
    }

    /// The start of unit `name`'s slot files for code keyed `key`.
    fn stem(&self, name: &str, key: u128) -> String {
        format!("{:016x}-{:032x}", hash64(name), key ^ self.salt)
    }

    /// Unit `name`'s object file made under `key`, as found at the start.
    fn object(&self, name: &str, key: u128) -> Option<&String> {
        let stem = self.stem(name, key);
        (self.found.iter()).find(|f| parts(f).is_some_and(|(s, _, _)| s == stem))
    }
}

impl UnitStore for Slots {
    fn recall(&self, name: &str) -> Option<Made> {
        let dir = self.dir.as_deref()?;
        let unit = format!("{:016x}-", hash64(name));
        let file = (self.found.iter()).find(|f| f.starts_with(&unit) && parts(f).is_some())?;
        let (stem, ir, _) = parts(file)?;
        let salted = u128::from_str_radix(stem.strip_prefix(&unit)?, 16).ok()?;
        let list = std::fs::read_to_string(dir.join(format!("{stem}.deps"))).ok()?;
        let deps = (list.lines())
            .map(|line| match line.split_once(' ') {
                Some(("d", name)) => Some(Dep {
                    name: name.to_string(),
                    defined: true,
                }),
                Some(("s", name)) => Some(Dep {
                    name: name.to_string(),
                    defined: false,
                }),
                _ => None,
            })
            .collect::<Option<Vec<Dep>>>()?;
        Some(Made {
            key: salted ^ self.salt,
            ir,
            deps,
        })
    }

    fn reuse(&self, name: &str, key: u128, into: &Path) -> bool {
        let (Some(dir), Some(file)) = (self.dir.as_deref(), self.object(name, key)) else {
            return false;
        };
        // A slot file is never written in place, only installed whole by a
        // rename, so a hard link to it is a snapshot; a copy where links
        // aren't possible. Either fails if another build removed it.
        let kept = dir.join(file);
        if std::fs::hard_link(&kept, into).is_err() && std::fs::copy(&kept, into).is_err() {
            return false;
        }
        // A file cut short or changed in place isn't the object it names.
        let len = std::fs::metadata(into).map(|m| m.len()).ok();
        len.is_some() && len == parts(file).map(|(_, _, len)| len)
    }

    fn keep(&self, name: &str, made: &Made, object: &Path) {
        let Some(dir) = self.dir.as_deref() else {
            return;
        };
        // Best effort: an object not kept is only made again next time.
        let _ = self.install(dir, name, made, object);
    }
}

impl Slots {
    /// Installs `object` and its list of bodies in `dir` as unit `name`'s
    /// slot for `made`, then removes the unit's older slot files.
    fn install(&self, dir: &Path, name: &str, made: &Made, object: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let stem = self.stem(name, made.key);
        let list: String = (made.deps.iter())
            .map(|d| format!("{} {}\n", if d.defined { 'd' } else { 's' }, d.name))
            .collect();
        self.put(dir, &format!("{stem}.deps"), |tmp| {
            std::fs::write(tmp, &list)
        })?;
        let len = std::fs::metadata(object)?.len();
        let file = format!("{stem}-{:032x}-{len}.o", made.ir);
        self.put(dir, &file, |tmp| std::fs::copy(object, tmp).map(drop))?;
        let unit = format!("{:016x}-", hash64(name));
        for old in self.found.iter().filter(|f| f.starts_with(&unit)) {
            if !old.starts_with(&stem) {
                // Another build may have removed it first: nothing to do then.
                let _ = std::fs::remove_file(dir.join(old));
            }
        }
        Ok(())
    }

    /// Writes `dir/file` whole: `write` fills a temporary file, which is
    /// then renamed into place.
    fn put(
        &self,
        dir: &Path,
        file: &str,
        write: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let n = self.made.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".tmp-{}-{n}", std::process::id()));
        let done = write(&tmp).and_then(|()| std::fs::rename(&tmp, dir.join(file)));
        if done.is_err() {
            // Not renamed into place: best effort, as the file is only ours.
            let _ = std::fs::remove_file(&tmp);
        }
        done
    }
}

/// An object slot file's stem (`<unit>-<key>`), IR hash and length, from
/// `<unit>-<key>-<ir>-<bytes>.o`; `None` for any other file.
fn parts(file: &str) -> Option<(&str, u128, u64)> {
    let rest = file.strip_suffix(".o")?;
    let (rest, len) = rest.rsplit_once('-')?;
    let (stem, ir) = rest.rsplit_once('-')?;
    Some((stem, u128::from_str_radix(ir, 16).ok()?, len.parse().ok()?))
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

    /// What an object made under `key` came from: a body of its own and
    /// one it calls.
    fn made(key: u128) -> Made {
        let dep = |name: &str, defined| Dep {
            name: name.to_string(),
            defined,
        };
        Made {
            key,
            ir: 0xabc,
            deps: vec![dep("geo.area", true), dep("Map<string, i64>.get", false)],
        }
    }

    /// Keeps `bytes` as unit `name`'s object made under `key`, in `dir`.
    fn keep(dir: &Path, name: &str, key: u128, bytes: &[u8]) {
        let object = dir.join("made.o");
        std::fs::write(&object, bytes).unwrap();
        Slots::open(Some(dir.join("slots"))).keep(name, &made(key), &object);
    }

    fn slots(dir: &Path) -> Slots {
        Slots::open(Some(dir.join("slots")))
    }

    #[test]
    fn a_kept_object_is_recalled_with_its_bodies_and_reused_for_its_key_only() {
        let dir = temp();
        keep(&dir, "geo", 7, b"object bytes");
        let again = slots(&dir);
        assert_eq!(again.recall("geo"), Some(made(7)));
        assert_eq!(again.recall("other"), None);
        let into = dir.join("unit0.o");
        assert!(again.reuse("geo", 7, &into), "kept");
        assert_eq!(std::fs::read(&into).unwrap(), b"object bytes");
        assert!(!again.reuse("geo", 8, &dir.join("unit1.o")));
        assert!(!again.reuse("other", 7, &dir.join("unit2.o")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_object_without_its_list_of_bodies_is_not_recalled() {
        let dir = temp();
        keep(&dir, "geo", 7, b"object bytes");
        for entry in std::fs::read_dir(dir.join("slots")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "deps") {
                std::fs::remove_file(path).unwrap();
            }
        }
        assert_eq!(slots(&dir).recall("geo"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reused_object_outlives_another_build_replacing_it() {
        let dir = temp();
        keep(&dir, "geo", 1, b"one");
        let into = dir.join("unit0.o");
        assert!(slots(&dir).reuse("geo", 1, &into));
        // Another build, at the same time, keeps a newer object for `geo`.
        keep(&dir, "geo", 2, b"two!");
        assert_eq!(std::fs::read(&into).unwrap(), b"one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_object_removed_after_the_folder_was_read_is_not_reused() {
        let dir = temp();
        keep(&dir, "geo", 1, b"one");
        let slots = slots(&dir);
        std::fs::remove_dir_all(dir.join("slots")).unwrap();
        assert!(!slots.reuse("geo", 1, &dir.join("unit0.o")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_object_replaces_the_units_old_one_and_its_list() {
        let dir = temp();
        keep(&dir, "geo", 1, b"one");
        keep(&dir, "geo", 2, b"two!");
        let files = std::fs::read_dir(dir.join("slots")).unwrap().count();
        assert_eq!(files, 2, "one object and one list per unit");
        assert_eq!(slots(&dir).recall("geo").map(|m| m.key), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_truncated_object_is_not_reused() {
        let dir = temp();
        keep(&dir, "geo", 7, b"object bytes");
        for entry in std::fs::read_dir(dir.join("slots")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "o") {
                std::fs::write(path, b"obj").unwrap();
            }
        }
        assert!(!slots(&dir).reuse("geo", 7, &dir.join("unit0.o")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_folder_keeps_nothing_and_fails_nothing() {
        let slots = Slots::open(None);
        slots.keep("geo", &made(7), Path::new("/nonexistent/made.o"));
        assert_eq!(slots.recall("geo"), None);
        assert!(!slots.reuse("geo", 7, Path::new("/nonexistent/unit0.o")));
    }

    #[test]
    fn an_object_files_name_splits_into_stem_ir_and_length() {
        assert_eq!(parts("ab-cd-0f-12.o"), Some(("ab-cd", 15, 12)));
        assert_eq!(parts("ab-cd.deps"), None);
        assert_eq!(parts(".tmp-1-0"), None);
    }
}
