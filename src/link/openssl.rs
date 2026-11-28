//! An OpenSSL built for a foreign target, for programs loading `std.tls`
//! or `std.crypto`: a folder named by `LUGHA_OPENSSL_<TARGET>`, else
//! `openssl/<target>` beside lughac's own executable (where a download
//! ships one), holding its headers and static libraries.
//!
//! This machine's OpenSSL fits builds for this machine only; a build for
//! another platform links the one built for it, by path, so a shared
//! library is never picked up and the program runs with nothing installed.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The files a folder must hold, checked in this order.
const NEEDED: [&str; 3] = ["include/openssl/ssl.h", "lib/libssl.a", "lib/libcrypto.a"];

/// An OpenSSL built for a target: a folder holding [`NEEDED`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder(PathBuf);

/// Why the folder a variable names isn't an OpenSSL to build with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bad {
    /// The path isn't absolute: the build's folder would decide it.
    Relative(PathBuf),
    /// Nothing is there, or it isn't a folder.
    NotAFolder(PathBuf),
    /// The folder lacks this file (one of [`NEEDED`]).
    Missing(PathBuf, &'static str),
    /// What's wrong with the `openssl/<target>` folder beside lughac.
    Beside(Box<Bad>),
}

impl Bad {
    /// The folder, and what's wrong with it, for E0336.
    pub fn explain(&self) -> String {
        match self {
            Bad::Relative(p) => format!("`{}` isn't an absolute path", p.display()),
            Bad::NotAFolder(p) => format!("`{}` isn't a folder", p.display()),
            Bad::Missing(p, file) => format!("`{}` has no `{file}`", p.display()),
            Bad::Beside(bad) => bad.explain(),
        }
    }
}

/// The variable naming `target`'s OpenSSL: `LUGHA_OPENSSL_` and the
/// triple in capitals, `-` written `_`.
pub fn variable(target: &str) -> String {
    format!("LUGHA_OPENSSL_{}", target.to_uppercase().replace('-', "_"))
}

/// The OpenSSL `env` names for `target`: `None` when the variable is
/// unset or empty.
///
/// # Errors
///
/// [`Bad`] when it names something other than a folder holding
/// OpenSSL's headers and both static libraries.
pub fn find(target: &str, env: &dyn Fn(&str) -> Option<OsString>) -> Result<Option<Folder>, Bad> {
    let Some(value) = env(&variable(target)).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let root = PathBuf::from(value);
    if !root.is_absolute() {
        return Err(Bad::Relative(root));
    }
    if !root.is_dir() {
        return Err(Bad::NotAFolder(root));
    }
    if let Some(file) = NEEDED.into_iter().find(|f| !root.join(f).is_file()) {
        return Err(Bad::Missing(root, file));
    }
    Ok(Some(Folder(root)))
}

/// The OpenSSL for `target`: the one `env`'s variable names, else, when
/// it is unset, `openssl/<target>` in `lughac_dir` (the folder holding
/// lughac's executable) if anything is there; `None` when neither is.
///
/// # Errors
///
/// [`Bad`] when the variable names something other than an OpenSSL, or
/// the folder beside lughac exists but isn't one ([`Bad::Beside`]).
pub fn find_any(
    target: &str,
    env: &dyn Fn(&str) -> Option<OsString>,
    lughac_dir: Option<&Path>,
) -> Result<Option<Folder>, Bad> {
    if let Some(found) = find(target, env)? {
        return Ok(Some(found));
    }
    let Some(root) = lughac_dir.map(|d| d.join("openssl").join(target)) else {
        return Ok(None);
    };
    // Nothing there is no OpenSSL; something there must be a whole one.
    if std::fs::symlink_metadata(&root).is_err() {
        return Ok(None);
    }
    let whole = |root: PathBuf| -> Result<Folder, Bad> {
        if !root.is_dir() {
            return Err(Bad::NotAFolder(root));
        }
        match NEEDED.into_iter().find(|f| !root.join(f).is_file()) {
            Some(file) => Err(Bad::Missing(root, file)),
            None => Ok(Folder(root)),
        }
    };
    whole(root)
        .map(Some)
        .map_err(|bad| Bad::Beside(Box::new(bad)))
}

/// The folder holding the running lughac, links resolved: where a
/// download keeps what it ships beside it. `None` if the system won't say.
pub fn lughac_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    exe.parent().map(|dir| without_verbatim(dir.to_path_buf()))
}

/// `path` without Windows' `\\?\` prefix when a drive follows it: what
/// resolving links gives there, which C compilers can't take headers
/// from. Anything else is returned as it is.
fn without_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// Where Homebrew keeps OpenSSL 3 on a Mac (Apple Silicon's prefix, then
/// Intel's), off the compiler's default paths: a Mac has no OpenSSL of its
/// own for programs to link.
pub const HOMEBREW: [&str; 2] = ["/opt/homebrew/opt/openssl@3", "/usr/local/opt/openssl@3"];

/// The first of `places` holding OpenSSL's headers and static libraries,
/// checked as paths (nothing is run to find them).
pub fn first_at(places: &[&str]) -> Option<Folder> {
    places.iter().map(PathBuf::from).find_map(|root| {
        NEEDED
            .iter()
            .all(|file| root.join(file).is_file())
            .then_some(Folder(root))
    })
}

impl Folder {
    /// The folder itself, for messages.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The runtime's compile flag for OpenSSL's headers.
    pub fn include(&self) -> OsString {
        let mut flag = OsString::from("-I");
        flag.push(self.0.join("include"));
        flag
    }
}

/// The link's OpenSSL arguments: none without TLS or crypto; this
/// machine's `-lssl -lcrypto` without a `folder`; its static libraries by
/// path with one. TLS needs both, crypto only `libcrypto`.
pub fn link_args(folder: Option<&Folder>, tls: bool, crypto: bool) -> Vec<OsString> {
    let libs: &[&str] = match (tls, crypto) {
        (true, _) => &["ssl", "crypto"],
        (false, true) => &["crypto"],
        (false, false) => &[],
    };
    libs.iter()
        .map(|lib| match folder {
            Some(f) => f.0.join(format!("lib/lib{lib}.a")).into_os_string(),
            None => OsString::from(format!("-l{lib}")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A fresh folder holding `files`, removed on drop.
    struct Temp(PathBuf);

    impl Temp {
        fn with(files: &[&str]) -> Temp {
            // Tests run in parallel: each folder gets its own number.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let i = NEXT.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("lugha-openssl-{}-{i}", std::process::id()));
            for file in files {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"").unwrap();
            }
            std::fs::create_dir_all(&root).unwrap();
            Temp(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            // Best effort: a leftover temp folder is harmless.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn homebrews_places_are_checked_in_order_by_path() {
        let partial = Temp::with(&["include/openssl/ssl.h", "lib/libssl.a"]);
        let whole = Temp::with(&NEEDED);
        let places = [
            partial.0.to_str().unwrap(),
            "/no/such/openssl",
            whole.0.to_str().unwrap(),
        ];
        assert_eq!(first_at(&places), Some(Folder(whole.0.clone())));
        assert_eq!(first_at(&places[..2]), None);
    }

    fn env_naming(value: &Path) -> impl Fn(&str) -> Option<OsString> {
        let value = value.as_os_str().to_owned();
        move |k| (k == "LUGHA_OPENSSL_AARCH64_APPLE_DARWIN").then(|| value.clone())
    }

    const MAC: &str = "aarch64-apple-darwin";

    #[test]
    fn the_variable_is_the_target_in_capitals() {
        assert_eq!(variable(MAC), "LUGHA_OPENSSL_AARCH64_APPLE_DARWIN");
        assert_eq!(
            variable("x86_64-unknown-linux-musl"),
            "LUGHA_OPENSSL_X86_64_UNKNOWN_LINUX_MUSL"
        );
    }

    #[test]
    fn unset_or_empty_names_nothing() {
        assert_eq!(find(MAC, &|_| None), Ok(None));
        assert_eq!(find(MAC, &|_| Some(OsString::new())), Ok(None));
    }

    #[test]
    fn a_complete_folder_is_found() {
        let t = Temp::with(&NEEDED);
        assert_eq!(find(MAC, &env_naming(&t.0)), Ok(Some(Folder(t.0.clone()))));
    }

    #[test]
    fn a_relative_path_is_refused() {
        let found = find(MAC, &env_naming(Path::new("openssl")));
        assert_eq!(found, Err(Bad::Relative("openssl".into())));
        assert!(
            found
                .unwrap_err()
                .explain()
                .contains("isn't an absolute path")
        );
    }

    #[test]
    fn a_missing_folder_is_refused() {
        let t = Temp::with(&[]);
        let gone = t.0.join("nothing");
        assert_eq!(
            find(MAC, &env_naming(&gone)),
            Err(Bad::NotAFolder(gone.clone()))
        );
    }

    #[test]
    fn each_missing_file_is_named() {
        for (i, file) in NEEDED.iter().enumerate() {
            let others: Vec<&str> = NEEDED
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, f)| *f)
                .collect();
            let t = Temp::with(&others);
            let found = find(MAC, &env_naming(&t.0));
            assert_eq!(found, Err(Bad::Missing(t.0.clone(), file)));
            assert!(found.unwrap_err().explain().contains(file));
        }
    }

    #[test]
    fn the_folder_beside_lughac_is_used_when_the_variable_is_unset() {
        let files: Vec<String> = NEEDED
            .iter()
            .map(|f| format!("openssl/{MAC}/{f}"))
            .collect();
        let dir = Temp::with(&files.iter().map(String::as_str).collect::<Vec<_>>());
        let beside = dir.0.join("openssl").join(MAC);
        assert_eq!(
            find_any(MAC, &|_| None, Some(&dir.0)),
            Ok(Some(Folder(beside)))
        );
        // The variable wins.
        let named = Temp::with(&NEEDED);
        assert_eq!(
            find_any(MAC, &env_naming(&named.0), Some(&dir.0)),
            Ok(Some(Folder(named.0.clone())))
        );
    }

    #[test]
    fn a_verbatim_drive_path_loses_its_prefix() {
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\D:\a\lughac")),
            PathBuf::from(r"D:\a\lughac")
        );
        // A share or anything else keeps its form.
        for kept in [r"\\?\UNC\host\share", "/usr/local/bin"] {
            assert_eq!(without_verbatim(PathBuf::from(kept)), PathBuf::from(kept));
        }
    }

    #[test]
    fn no_folder_beside_lughac_is_none() {
        let dir = Temp::with(&[]);
        assert_eq!(find_any(MAC, &|_| None, Some(&dir.0)), Ok(None));
        assert_eq!(find_any(MAC, &|_| None, None), Ok(None));
    }

    #[test]
    fn an_incomplete_folder_beside_lughac_is_refused() {
        let dir = Temp::with(&[&format!("openssl/{MAC}/include/openssl/ssl.h")]);
        let beside = dir.0.join("openssl").join(MAC);
        let found = find_any(MAC, &|_| None, Some(&dir.0));
        assert_eq!(
            found,
            Err(Bad::Beside(Box::new(Bad::Missing(beside, "lib/libssl.a"))))
        );
        assert!(found.unwrap_err().explain().contains("lib/libssl.a"));
        let file = Temp::with(&[&format!("openssl/{MAC}")]);
        assert!(matches!(
            find_any(MAC, &|_| None, Some(&file.0)),
            Err(Bad::Beside(b)) if matches!(*b, Bad::NotAFolder(_))
        ));
    }

    #[test]
    fn a_folder_gives_its_headers_and_static_libraries_by_path() {
        let f = Folder(PathBuf::from("/o"));
        // Paths spelled with `/`, as Windows' joins would spell them with `\`.
        let text = |args: Vec<OsString>| -> Vec<String> {
            args.iter()
                .map(|a| a.to_string_lossy().replace('\\', "/"))
                .collect()
        };
        assert_eq!(text(vec![f.include()]), ["-I/o/include"]);
        assert_eq!(
            text(link_args(Some(&f), true, false)),
            ["/o/lib/libssl.a", "/o/lib/libcrypto.a"]
        );
        assert_eq!(
            text(link_args(Some(&f), true, true)),
            ["/o/lib/libssl.a", "/o/lib/libcrypto.a"]
        );
        assert_eq!(
            text(link_args(Some(&f), false, true)),
            ["/o/lib/libcrypto.a"]
        );
        assert!(link_args(Some(&f), false, false).is_empty());
    }

    #[test]
    fn without_a_folder_this_machines_libraries_are_named() {
        assert_eq!(link_args(None, true, false), ["-lssl", "-lcrypto"]);
        assert_eq!(link_args(None, false, true), ["-lcrypto"]);
    }
}
