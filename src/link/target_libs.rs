//! Folders of C libraries built for a target: `LUGHA_LIBS_<TARGET>`, the
//! triple in capitals with `-` written `_`, names folders separated by
//! `:`, each searched (`-L`) for the `[link] libs` libraries after the
//! manifests' own `paths`.
//!
//! Where a library built for another platform lives is this machine's
//! business, not the package's, so it is a variable, not a manifest key,
//! as `LUGHA_OPENSSL_<TARGET>` is. Nothing runs from these folders: they
//! only add places the linker looks.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// Why a part of the variable isn't a folder to search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bad {
    /// An empty part (`a::b`, a leading or trailing `:`): some linkers
    /// read it as the current folder.
    Empty,
    /// The path isn't absolute: the build's folder would decide it.
    Relative(PathBuf),
    /// Nothing is there, or it isn't a folder.
    NotAFolder(PathBuf),
}

impl Bad {
    /// The part, and what's wrong with it, for E0340.
    pub fn explain(&self) -> String {
        match self {
            Bad::Empty => "it has an empty part".to_string(),
            Bad::Relative(p) => format!("`{}` isn't an absolute path", p.display()),
            Bad::NotAFolder(p) => format!("`{}` isn't a folder", p.display()),
        }
    }
}

/// The variable naming `target`'s library folders: `LUGHA_LIBS_` and the
/// triple in capitals, `-` written `_`.
pub fn variable(target: &str) -> String {
    format!("LUGHA_LIBS_{}", target.to_uppercase().replace('-', "_"))
}

/// The folders `env`'s variable for `target` names, in order: none when
/// it is unset or empty.
///
/// # Errors
///
/// [`Bad`] for the first part that is empty, relative or not a folder.
pub fn find(target: &str, env: &dyn Fn(&str) -> Option<OsString>) -> Result<Vec<PathBuf>, Bad> {
    let Some(value) = env(&variable(target)).filter(|v| !v.is_empty()) else {
        return Ok(Vec::new());
    };
    std::env::split_paths(&value)
        .map(|folder| {
            if folder.as_os_str().is_empty() {
                Err(Bad::Empty)
            } else if !folder.is_absolute() {
                Err(Bad::Relative(folder))
            } else if !folder.is_dir() {
                Err(Bad::NotAFolder(folder))
            } else {
                Ok(folder)
            }
        })
        .collect()
}

/// E0340: the variable for `target` names something `bad`, for the
/// `libs` line at `span`.
pub fn bad_folder(bad: &Bad, span: Span, target: &str) -> Diagnostic {
    Diagnostic::error(
        "E0340",
        format!(
            "`{}` doesn't name folders of libraries for {target}",
            variable(target)
        ),
        span,
    )
    .with_help(format!(
        "{}; it must be absolute paths to folders, separated by `:`",
        bad.explain()
    ))
}

/// `d`, an E0331 for a library the linker didn't find in a build for the
/// foreign `target`, with the variable that would name its folder.
pub fn missing_hint(mut d: Diagnostic, target: &str) -> Diagnostic {
    let missing = d.help.as_deref().is_some_and(library_missing);
    if d.code == "E0331" && missing {
        let help = d.help.take().unwrap_or_default();
        d.help = Some(format!(
            "{help}\na library built for {target} goes in a folder `{}` names",
            variable(target)
        ));
    }
    d
}

/// True when a linker's words `said` say a `-l` library wasn't found:
/// GNU ld's "cannot find -lx", or lld's "unable to find library -lx".
pub fn library_missing(said: &str) -> bool {
    said.contains("cannot find -l") || said.contains("unable to find library -l")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{Bad, find, missing_hint, variable};
    use crate::diagnostic::Diagnostic;
    use crate::span::Span;

    /// An environment holding only `name=value`.
    fn only(name: &'static str, value: String) -> impl Fn(&str) -> Option<OsString> {
        move |n| (n == name).then(|| OsString::from(&value))
    }

    #[test]
    fn the_variable_is_the_triple_in_capitals() {
        assert_eq!(
            variable("armv7-linux-androideabi"),
            "LUGHA_LIBS_ARMV7_LINUX_ANDROIDEABI"
        );
    }

    #[test]
    fn unset_or_empty_names_no_folders() {
        assert_eq!(find("aarch64-linux-android", &|_| None), Ok(Vec::new()));
        let env = only("LUGHA_LIBS_AARCH64_LINUX_ANDROID", String::new());
        assert_eq!(find("aarch64-linux-android", &env), Ok(Vec::new()));
    }

    #[test]
    fn folders_split_on_colons_in_order() {
        let (a, b) = (std::env::temp_dir(), std::env::current_dir().unwrap());
        let value = format!("{}:{}", a.display(), b.display());
        let env = only("LUGHA_LIBS_AARCH64_LINUX_ANDROID", value);
        assert_eq!(find("aarch64-linux-android", &env), Ok(vec![a, b]));
    }

    #[test]
    fn a_relative_path_an_empty_part_and_a_missing_folder_are_refused() {
        let at = |value: String| {
            let env = only("LUGHA_LIBS_AARCH64_LINUX_ANDROID", value);
            find("aarch64-linux-android", &env)
        };
        let tmp = std::env::temp_dir();
        assert_eq!(at("libs".into()), Err(Bad::Relative(PathBuf::from("libs"))));
        assert_eq!(
            at(format!("{}::{}", tmp.display(), tmp.display())),
            Err(Bad::Empty)
        );
        assert_eq!(at(format!("{}:", tmp.display())), Err(Bad::Empty));
        let gone = tmp.join("lugha-no-such-folder-318");
        assert_eq!(at(gone.display().to_string()), Err(Bad::NotAFolder(gone)));
    }

    #[test]
    fn a_library_not_found_for_a_foreign_target_names_the_variable() {
        let d = Diagnostic::error("E0331", "linking failed", Span::new(0, 0))
            .with_help("the linker said:\nld: cannot find -lwasmtime");
        let d = missing_hint(d, "armv7-linux-androideabi");
        let help = d.help.unwrap();
        assert!(
            help.contains("LUGHA_LIBS_ARMV7_LINUX_ANDROIDEABI"),
            "{help}"
        );
        // lld's words for it.
        let d = Diagnostic::error("E0331", "linking failed", Span::new(0, 0))
            .with_help("ld.lld: error: unable to find library -lwasmtime");
        let help = missing_hint(d, "aarch64-linux-android").help.unwrap();
        assert!(help.contains("LUGHA_LIBS_AARCH64_LINUX_ANDROID"), "{help}");
    }
}
