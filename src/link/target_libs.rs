//! Folders of C libraries and headers built for a target:
//! `LUGHA_LIBS_<TARGET>` and `LUGHA_INCLUDE_<TARGET>`, the triple in
//! capitals with `-` written `_`, name folders separated by `:`. The first
//! are searched (`-L`) for the `[link] libs` libraries after the
//! manifests' own `paths`; the second (`-I`) for the headers of the
//! `[link] c` files, after each file's package's own `include` folders.
//!
//! Where a library built for another platform lives is this machine's
//! business, not the package's, so it is a variable, not a manifest key,
//! as `LUGHA_OPENSSL_<TARGET>` is. Nothing runs from these folders: they
//! only add places the compiler and linker look. Both kinds share their
//! naming, parsing and refusals here, so the two can't drift.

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
    /// The part, and what's wrong with it, for E0340 and E0341.
    pub fn explain(&self) -> String {
        match self {
            Bad::Empty => "it has an empty part".to_string(),
            Bad::Relative(p) => format!("`{}` isn't an absolute path", p.display()),
            Bad::NotAFolder(p) => format!("`{}` isn't a folder", p.display()),
        }
    }
}

/// What a target's folders hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Libraries, for `[link] libs`: `LUGHA_LIBS_<TARGET>`, E0340.
    Libs,
    /// Headers, for `[link] c` files: `LUGHA_INCLUDE_<TARGET>`, E0341.
    Include,
}

/// The variable naming `target`'s folders of `kind`: `LUGHA_LIBS_` or
/// `LUGHA_INCLUDE_` and the triple in capitals, `-` written `_`.
pub fn variable(kind: Kind, target: &str) -> String {
    let prefix = match kind {
        Kind::Libs => "LUGHA_LIBS_",
        Kind::Include => "LUGHA_INCLUDE_",
    };
    format!("{prefix}{}", target.to_uppercase().replace('-', "_"))
}

/// The folders `env`'s variable of `kind` for `target` names, in order:
/// none when it is unset or empty.
///
/// # Errors
///
/// [`Bad`] for the first part that is empty, relative or not a folder.
pub fn find(
    kind: Kind,
    target: &str,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Vec<PathBuf>, Bad> {
    let Some(value) = env(&variable(kind, target)).filter(|v| !v.is_empty()) else {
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

/// E0340 (libraries) or E0341 (headers): the variable of `kind` for
/// `target` names something `bad`, for the `libs` or `c` line at `span`.
pub fn bad_folder(kind: Kind, bad: &Bad, span: Span, target: &str) -> Diagnostic {
    let (code, what) = match kind {
        Kind::Libs => ("E0340", "libraries"),
        Kind::Include => ("E0341", "headers"),
    };
    Diagnostic::error(
        code,
        format!(
            "`{}` doesn't name folders of {what} for {target}",
            variable(kind, target)
        ),
        span,
    )
    .with_help(format!(
        "{}; it must be absolute paths to folders, separated by `:`",
        bad.explain()
    ))
}

/// `d`, an E0331 for a library the linker didn't find, or an E0330 for a
/// header the compiler didn't find, in a build for the foreign `target`,
/// with the variable that would name its folder.
pub fn missing_hint(mut d: Diagnostic, target: &str) -> Diagnostic {
    let said = d.help.as_deref().unwrap_or_default();
    let (kind, what) = match d.code {
        "E0331" if library_missing(said) => (Kind::Libs, "library"),
        "E0330" if header_missing(said) => (Kind::Include, "header"),
        _ => return d,
    };
    let help = d.help.take().unwrap_or_default();
    d.help = Some(format!(
        "{help}\na {what} built for {target} goes in a folder `{}` names",
        variable(kind, target)
    ));
    d
}

/// True when a C compiler's words `said` say an `#include`d header wasn't
/// found: clang's "fatal error: 'x.h' file not found", or gcc's
/// "fatal error: x.h: No such file or directory".
pub fn header_missing(said: &str) -> bool {
    said.lines().any(|line| {
        line.contains("fatal error:")
            && (line.contains("file not found") || line.contains("No such file or directory"))
    })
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

    use super::{Bad, Kind, bad_folder, find, missing_hint, variable};
    use crate::diagnostic::Diagnostic;
    use crate::span::Span;

    /// An environment holding only `name=value`.
    fn only(name: &'static str, value: String) -> impl Fn(&str) -> Option<OsString> {
        move |n| (n == name).then(|| OsString::from(&value))
    }

    #[test]
    fn the_variable_is_the_triple_in_capitals() {
        assert_eq!(
            variable(Kind::Libs, "armv7-linux-androideabi"),
            "LUGHA_LIBS_ARMV7_LINUX_ANDROIDEABI"
        );
        assert_eq!(
            variable(Kind::Include, "armv7-linux-androideabi"),
            "LUGHA_INCLUDE_ARMV7_LINUX_ANDROIDEABI"
        );
    }

    #[test]
    fn unset_or_empty_names_no_folders() {
        for kind in [Kind::Libs, Kind::Include] {
            assert_eq!(
                find(kind, "aarch64-linux-android", &|_| None),
                Ok(Vec::new())
            );
        }
        let env = only("LUGHA_LIBS_AARCH64_LINUX_ANDROID", String::new());
        assert_eq!(
            find(Kind::Libs, "aarch64-linux-android", &env),
            Ok(Vec::new())
        );
        let env = only("LUGHA_INCLUDE_AARCH64_LINUX_ANDROID", String::new());
        assert_eq!(
            find(Kind::Include, "aarch64-linux-android", &env),
            Ok(Vec::new())
        );
    }

    /// What separates the variable's folders: `;` on Windows, whose paths
    /// hold `:` after the drive letter, else `:`.
    const SEP: char = if cfg!(windows) { ';' } else { ':' };

    #[test]
    fn folders_split_on_the_separator_in_order() {
        let (a, b) = (std::env::temp_dir(), std::env::current_dir().unwrap());
        let value = format!("{}{SEP}{}", a.display(), b.display());
        let env = only("LUGHA_LIBS_AARCH64_LINUX_ANDROID", value.clone());
        assert_eq!(
            find(Kind::Libs, "aarch64-linux-android", &env),
            Ok(vec![a.clone(), b.clone()])
        );
        let env = only("LUGHA_INCLUDE_AARCH64_LINUX_ANDROID", value);
        assert_eq!(
            find(Kind::Include, "aarch64-linux-android", &env),
            Ok(vec![a, b])
        );
        // Each kind reads only its own variable.
        assert_eq!(
            find(Kind::Libs, "aarch64-linux-android", &env),
            Ok(Vec::new())
        );
    }

    #[test]
    fn a_bad_folder_is_e0340_for_libraries_and_e0341_for_headers() {
        let bad = Bad::Relative(PathBuf::from("inc"));
        let d = bad_folder(Kind::Libs, &bad, Span::new(1, 2), "aarch64-linux-android");
        assert_eq!(d.code, "E0340");
        assert!(d.message.contains("folders of libraries"), "{}", d.message);
        let d = bad_folder(
            Kind::Include,
            &bad,
            Span::new(1, 2),
            "aarch64-linux-android",
        );
        assert_eq!(d.code, "E0341");
        assert!(
            d.message
                .contains("`LUGHA_INCLUDE_AARCH64_LINUX_ANDROID` doesn't name folders of headers"),
            "{}",
            d.message
        );
    }

    #[test]
    fn a_header_not_found_for_a_foreign_target_names_the_variable() {
        // clang's words, then gcc's.
        for said in [
            "c/shim.c:7:10: fatal error: 'sqlite3.h' file not found",
            "c/shim.c:7:10: fatal error: sqlite3.h: No such file or directory",
        ] {
            let d = Diagnostic::error("E0330", "the C file doesn't compile", Span::new(0, 0))
                .with_help(format!("the C compiler said:\n{said}"));
            let help = missing_hint(d, "armv7-linux-androideabi").help.unwrap();
            assert!(
                help.ends_with(
                    "a header built for armv7-linux-androideabi goes in a folder \
                     `LUGHA_INCLUDE_ARMV7_LINUX_ANDROIDEABI` names"
                ),
                "{help}"
            );
        }
        // Another compile error gets no hint.
        let d = Diagnostic::error("E0330", "the C file doesn't compile", Span::new(0, 0))
            .with_help("c/shim.c:3:1: error: unknown type name 'x'");
        let help = missing_hint(d, "armv7-linux-androideabi").help.unwrap();
        assert!(!help.contains("LUGHA_INCLUDE"), "{help}");
    }

    #[test]
    fn a_relative_path_an_empty_part_and_a_missing_folder_are_refused() {
        let at = |value: String| {
            let env = only("LUGHA_LIBS_AARCH64_LINUX_ANDROID", value);
            find(Kind::Libs, "aarch64-linux-android", &env)
        };
        let tmp = std::env::temp_dir();
        assert_eq!(at("libs".into()), Err(Bad::Relative(PathBuf::from("libs"))));
        assert_eq!(
            at(format!("{}{SEP}{SEP}{}", tmp.display(), tmp.display())),
            Err(Bad::Empty)
        );
        assert_eq!(at(format!("{}{SEP}", tmp.display())), Err(Bad::Empty));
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
