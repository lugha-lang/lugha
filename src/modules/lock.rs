//! `lugha.lock`: the exact commit of every git
//! package a build used, next to the main file, in the manifest's subset:
//! one `[locked]` table of `name = { git = "…", version = "…", commit = "…" }`,
//! then an `[ffi]` table naming every package that may run C code and the
//! grant that lets it, `name = { through = "…" }`: a record for people and
//! diffs, which no check reads.

use super::inline;
use super::version::Version;
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// The lock file's name, next to the main file.
pub const LOCK: &str = "lugha.lock";

/// One locked package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    /// The package name, as the manifests list it.
    pub name: String,
    /// The repository's URL.
    pub url: String,
    /// The folder of the repository it is in, for an entry with `folder`.
    pub folder: Option<String>,
    /// The tag's version, `v` dropped.
    pub version: Version,
    /// The commit the tag gave: 40 lower-case hex digits.
    pub commit: String,
}

/// The entries of the lock `text`, which starts at offset `base`, and an
/// E0321 for every line outside the subset.
pub fn parse(text: &str, base: usize) -> (Vec<Locked>, Vec<Diagnostic>) {
    let (mut entries, mut errors): (Vec<Locked>, Vec<Diagnostic>) = (Vec::new(), Vec::new());
    let (mut table, mut start) = (false, 0);
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let span = Span::new(base + start, base + start + line.len());
        start += raw.len();
        let code = line.trim();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        if code == "[locked]" && !table {
            table = true;
            continue;
        }
        // The `[ffi]` table ends the entries: `ffi_records` reads it.
        if code == "[ffi]" && table {
            break;
        }
        match entry(code).filter(|_| table) {
            Some(Ok(locked)) if entries.iter().all(|e: &Locked| e.name != locked.name) => {
                entries.push(locked);
            }
            Some(Ok(locked)) => errors.push(malformed(
                format!("`{}` is locked twice", locked.name),
                span,
            )),
            Some(Err(why)) => errors.push(malformed(why, span)),
            None => errors.push(malformed(
                "expected `[locked]` then its entries".into(),
                span,
            )),
        }
    }
    (entries, errors)
}

/// `name = { git = "…", version = "…", commit = "…" }`, or why not.
fn entry(code: &str) -> Option<Result<Locked, String>> {
    let (name, value) = code.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Some(Err(format!("`{name}` is not a package name")));
    }
    Some(locked(name, value.trim()))
}

fn locked(name: &str, value: &str) -> Result<Locked, String> {
    let pairs = inline::pairs(value, &["git", "folder", "version", "commit"])?;
    let field = |key: &str| inline::get(&pairs, key).ok_or(format!("`{name}` needs `{key}`"));
    let url = field("git")?;
    super::git::check_url(&url)?;
    let folder = inline::get(&pairs, "folder");
    if let Some(f) = &folder {
        super::git::check_folder(f)?;
    }
    let version = Version::parse(&field("version")?)?;
    let commit = field("commit")?;
    if !super::cache::is_commit(&commit) {
        return Err(format!(
            "`{name}`'s commit must be 40 lower-case hex digits"
        ));
    }
    Ok(Locked {
        name: name.to_string(),
        url,
        folder,
        version,
        commit,
    })
}

/// The `[ffi]` table's records in the lock `text`: each package that may
/// run C code and the grant that lets it. A malformed line is skipped: the
/// table is a record, never an input.
pub fn ffi_records(text: &str) -> Vec<(String, String)> {
    let mut records = Vec::new();
    let mut table = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            table = line == "[ffi]";
            continue;
        }
        let Some((name, value)) = line.split_once('=').filter(|_| table) else {
            continue;
        };
        if let Ok(pairs) = inline::pairs(value.trim(), &["through"])
            && let Some(through) = inline::get(&pairs, "through")
        {
            records.push((name.trim().to_string(), through));
        }
    }
    records
}

/// The lock file holding `entries`, sorted by name so it is stable, and
/// the `[ffi]` table of `ffi`'s records when there are any.
pub fn write(entries: &[Locked], ffi: &[(String, String)]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut text = String::from("# Written by lughac; `lughac update` refreshes it.\n[locked]\n");
    for e in sorted {
        let folder = e
            .folder
            .as_ref()
            .map(|f| format!(", folder = \"{f}\""))
            .unwrap_or_default();
        text.push_str(&format!(
            "{} = {{ git = \"{}\"{folder}, version = \"{}\", commit = \"{}\" }}\n",
            e.name, e.url, e.version, e.commit
        ));
    }
    if !ffi.is_empty() {
        text.push_str("\n# Packages that may run C code, and the grant that lets them.\n[ffi]\n");
        let mut sorted = ffi.to_vec();
        sorted.sort();
        for (name, through) in sorted {
            text.push_str(&format!("{name} = {{ through = \"{through}\" }}\n"));
        }
    }
    text
}

fn malformed(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0321", format!("bad `{LOCK}` line: {why}"), span)
        .with_help("run `lughac update` to write it again")
}

#[cfg(test)]
mod tests {
    use super::{Locked, parse, write};
    use crate::modules::version::Version;

    const C: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn locks_round_trip() {
        let entries = vec![
            Locked {
                name: "zed".into(),
                url: "file:///srv/zed".into(),
                folder: Some("packages/zed".into()),
                version: Version::parse("2.0.1").unwrap(),
                commit: C.into(),
            },
            Locked {
                name: "geo".into(),
                url: "https://x.org/geo.git".into(),
                folder: None,
                version: Version::parse("1.4.2").unwrap(),
                commit: C.into(),
            },
        ];
        let ffi = vec![("zlib".to_string(), "geo".to_string())];
        let text = write(&entries, &ffi);
        assert_eq!(super::ffi_records(&text), ffi);
        assert!(text.find("geo =").unwrap() < text.find("zed =").unwrap());
        let (read, errors) = parse(&text, 0);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(read.len(), 2);
        assert!(entries.iter().all(|e| read.contains(e)));
    }

    #[test]
    fn bad_lines_are_e0321() {
        let line = |l: &str| format!("[locked]\n{l}\n");
        let bad = [
            "geo = { git = \"https://x.org/g\", version = \"1.0.0\", commit = \"abc\" }"
                .to_string(),
            format!("geo = {{ git = \"ssh://x/g\", version = \"1.0.0\", commit = \"{C}\" }}"),
            format!("geo = {{ git = \"https://x.org/g\", version = \"1.0\", commit = \"{C}\" }}"),
            format!("geo = {{ git = \"https://x.org/g\", commit = \"{C}\" }}"),
            format!(
                "geo = {{ git = \"https://x.org/g\", folder = \"../x\", version = \"1.0.0\", commit = \"{C}\" }}"
            ),
            "junk".to_string(),
        ];
        for b in bad {
            let (_, errors) = parse(&line(&b), 0);
            assert_eq!(errors.len(), 1, "{b}");
            assert_eq!(errors[0].code, "E0321");
        }
        let (_, errors) = parse(
            &format!("geo = {{ git = \"file:///g\", version = \"1.0.0\", commit = \"{C}\" }}\n"),
            0,
        );
        assert_eq!(errors.len(), 1, "an entry before `[locked]`");
    }
}
