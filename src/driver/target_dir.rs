//! Where a package's builds go: `<package>/target/<profile>/`, with a
//! folder per foreign target, so debug and release builds, and builds for
//! other machines, sit side by side and never in the sources.

use std::path::{Path, PathBuf};

use super::freshness::{self, Print};
use super::linking;
use super::pipeline::{Failure, Front, internal};
use super::run::TempDir;
use crate::codegen::{Cpu, Instruments, OptLevel, Target};
use crate::link;
use crate::modules::Read;
use crate::modules::layout::{Governing, LoadEnv, governing};

/// What a build makes: an executable, or with `--shared` a library (and
/// with `--jni` Kotlin's or Java's door) built from the main file.
pub(super) type Kind<'a> = (&'a Path, bool, Option<(&'a str, super::jni::Lang)>);

/// The folder every build of a package goes under.
pub(super) const TARGET: &str = "target";

/// The folder of the package whose `lugha.toml` governs `file`, found as
/// the loader finds it; `None` for a lone file, or one only a
/// workspace's manifest is above, which governs no program.
pub(super) fn package_of(file: &Path, read: &mut Read<'_>, env: &LoadEnv) -> Option<PathBuf> {
    let folder = file.parent().unwrap_or(Path::new(""));
    match governing(folder, read, env) {
        // `.` parts dropped, so the current folder's package says `target/…`.
        Governing::Manifest(found) => Some(
            found
                .components()
                .filter(|c| *c != std::path::Component::CurDir)
                .collect(),
        ),
        Governing::Workspace(_) | Governing::Nothing => None,
    }
}

/// The folder `package`'s builds at `opt` for `target` go into:
/// `target/debug` for `-O0`, `target/release` for `-O2`, and
/// `target/<triple>/…` for a target other than the machine lughac runs
/// on, which is the same program however it was named.
pub(super) fn profile(package: &Path, opt: OptLevel, target: Target) -> PathBuf {
    let mut folder = package.join(TARGET);
    if !target.is_native() {
        folder.push(target.triple());
    }
    folder.join(match opt {
        OptLevel::O0 => "debug",
        OptLevel::O2 => "release",
    })
}

/// Where a build of `file` (picked as `program`) at `opt` for `target`
/// goes when no `-o` says: its package's target folder, named for the
/// program (`shared`: as the system names a library); `None` for a lone
/// file, which builds as before.
pub(super) fn place(
    (file, program): (&Path, Option<&Path>),
    (opt, target): (OptLevel, Target),
    shared: bool,
) -> Option<PathBuf> {
    let mut read = |p: &Path| std::fs::read(p);
    let env = super::update::env(crate::modules::fetch::Mode::default());
    let package = package_of(file, &mut read, &env)?;
    let named = PathBuf::from(format!("{}.la", name(program, file)));
    let output = match shared {
        true => linking::shared_output(&named, target),
        false => linking::default_output(&named, target),
    };
    Some(profile(&package, opt, target).join(output))
}

/// What a build output is named after: the program's name from
/// `[programs]` when it was picked by name, else the main file's stem.
pub(super) fn name(program: Option<&Path>, file: &Path) -> String {
    match program.filter(|p| p.extension().is_none_or(|e| e != "la")) {
        Some(name) => name.to_string_lossy().into_owned(),
        None => file
            .file_stem()
            .unwrap_or(file.as_os_str())
            .to_string_lossy()
            .into_owned(),
    }
}

/// Builds `front` into `out`, inside a package's target folder, unless
/// the last build there read exactly the same inputs: then it is kept,
/// and the result is `true`.
///
/// The build goes into a private folder beside `out`, whose files are
/// then moved into place, so a stopped or concurrent build never leaves
/// a half-written output; `out`'s fingerprint is forgotten first and kept
/// last.
pub(super) fn build(
    front: &Front,
    code: (OptLevel, Cpu, Target, Instruments),
    kind: Kind<'_>,
    out: &Path,
) -> Result<bool, Failure> {
    let plan = linking::plan(front, code.2)?;
    if fingerprint(front, code, kind, &plan).is_some_and(|p| freshness::fresh(out, &p)) {
        return Ok(true);
    }
    let failed = |e: std::io::Error| {
        internal(
            &front.source,
            format!("cannot write into {}: {e}", out.display()),
        )
    };
    let folder = out.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(folder).map_err(failed)?;
    freshness::forget(out).map_err(failed)?;
    let partial = TempDir::new_in(folder).map_err(failed)?;
    let name = out.file_name().unwrap_or(out.as_os_str());
    let built = partial.path.join(name);
    let (file, shared, jni) = kind;
    // Each unit's last object, kept beside the outputs and never moved.
    let units = folder.join("units").join(name);
    if shared {
        let place = (file, built.as_path(), Some(units.as_path()));
        linking::build_shared_planned(front, code, place, jni, plan.clone())?;
    } else {
        linking::build_planned(front, code, (&built, Some(&units)), plan.clone())?;
    }
    for entry in std::fs::read_dir(&partial.path).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let place = folder.join(entry.file_name());
        // `--jni`'s package folders replace the last build's whole.
        if entry.file_type().map_err(failed)?.is_dir() && place.is_dir() {
            std::fs::remove_dir_all(&place).map_err(failed)?;
        }
        std::fs::rename(entry.path(), &place).map_err(failed)?;
    }
    // Taken again: the build's C files are in the object cache only now.
    if let Some(print) = fingerprint(front, code, kind, &plan) {
        freshness::keep(out, &print).map_err(failed)?;
    }
    Ok(false)
}

/// Everything a build of `front` with `code` and `plan` reads; `None`
/// when it can't be told (a `[link]` C file not in the object cache, or
/// no C compiler), so the build runs.
fn fingerprint(
    front: &Front,
    (opt, cpu, target, costs): (OptLevel, Cpu, Target, Instruments),
    (_, shared, jni): Kind<'_>,
    plan: &link::Plan,
) -> Option<Print> {
    let mut print = Print::default();
    print.add_lughac();
    let flags = format!(
        "{opt:?} {cpu:?} {} {costs:?} shared={shared} jni={jni:?}",
        target.triple()
    );
    print.add("flags", flags.as_bytes());
    print.add_sources(&front.source);
    print.add_env(std::env::vars_os().filter_map(|(name, value)| {
        Some((
            name.into_string().ok()?,
            value.to_string_lossy().into_owned(),
        ))
    }));
    let cc = link::compiler::Compiler::for_target(target.triple(), target.uses_system_cc()).ok()?;
    let system = link::System::of(target.triple());
    print.add_link(plan, cc, system).then_some(print)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn foreign() -> Target {
        if Target::native() == Target::Aarch64Linux {
            Target::X86_64Linux
        } else {
            Target::Aarch64Linux
        }
    }

    #[test]
    fn debug_is_o0_and_release_o2() {
        let shop = Path::new("shop");
        assert_eq!(
            profile(shop, OptLevel::O0, Target::native()),
            Path::new("shop/target/debug")
        );
        assert_eq!(
            profile(shop, OptLevel::O2, Target::native()),
            Path::new("shop/target/release")
        );
    }

    #[test]
    fn a_foreign_target_gets_its_own_folder() {
        let target = foreign();
        assert_eq!(
            profile(Path::new("shop"), OptLevel::O2, target),
            Path::new("shop/target")
                .join(target.triple())
                .join("release")
        );
    }

    #[test]
    fn a_program_is_named_by_its_table_name_else_its_file() {
        let file = Path::new("shop/cmd/server.la");
        assert_eq!(name(Some(Path::new("admin")), file), "admin");
        assert_eq!(name(None, file), "server");
        assert_eq!(name(Some(Path::new("cmd/server.la")), file), "server");
    }

    #[test]
    fn only_a_package_has_a_target_folder() {
        // In memory, from `/w`: `shop` has a manifest; `lone` is a git checkout without one.
        let files = [
            "/w/shop/lugha.toml",
            "/w/shop/cmd/server.la",
            "/w/lone/x.la",
        ];
        let mut read = |path: &Path| {
            let full = crate::modules::paths::normalized(&Path::new("/w").join(path));
            if files.iter().any(|f| Path::new(f) == full) {
                Ok(b"[package]\nname = \"shop\"\n".to_vec())
            } else if full == Path::new("/w/lone/.git")
                || files.iter().any(|f| Path::new(f).starts_with(&full))
            {
                Err(std::io::Error::from(std::io::ErrorKind::IsADirectory))
            } else {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            }
        };
        let env = LoadEnv {
            cwd: PathBuf::from("/w"),
            ..LoadEnv::plain()
        };
        let found = package_of(Path::new("shop/cmd/server.la"), &mut read, &env);
        assert_eq!(found.as_deref(), Some(Path::new("shop")));
        assert_eq!(package_of(Path::new("lone/x.la"), &mut read, &env), None);
    }
}
