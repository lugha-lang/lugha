//! `lugha.toml`: the small subset of TOML that lists
//! a program's or a package's packages. Blank lines, `#` comments, one
//! `[packages]` table, and `name = "path"` lines; anything else is E0321.
//! A `[package]` table gives the package's `version`, inline entries
//! `name = { path = "…", version = "…" }` add a requirement, and a
//! `[link]` table lists C libraries and files for the link.

use super::inline::{self, Place};
use super::link_table::LinkTable;
use super::package_table::PackageTable;
use super::program_table::ProgramTable;
use super::version::Requirement;
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// The manifest's file name, in a program's or a package's folder.
pub const MANIFEST: &str = "lugha.toml";

/// One `name = "path"` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The package name, an identifier.
    pub name: String,
    /// The path as written, relative to the manifest's folder; empty for
    /// a git entry.
    pub path: String,
    /// A git entry's URL.
    pub git: Option<String>,
    /// A git entry's folder of the repository (`folder = "db"`), whose
    /// tags are `db/vX.Y.Z`.
    pub folder: Option<String>,
    /// The version it requires, if any.
    pub requirement: Option<Requirement>,
    /// `allow = ["ffi"]`: the package, and every package it depends on,
    /// may declare C code. Only the program's own manifest may grant it.
    pub ffi: bool,
    /// The whole line, in the shared offset space.
    pub span: Span,
}

/// What one manifest says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    /// The `[packages]` entries, in order.
    pub entries: Vec<Entry>,
    /// The `[package]` table: version, name and source.
    pub package: PackageTable,
    /// The `[link]` table.
    pub link: LinkTable,
    /// The `[programs]` table.
    pub programs: ProgramTable,
}

/// Which table the lines belong to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    None,
    Packages,
    Package,
    Link,
    Programs,
}

/// The manifest `text`, which starts at offset `base`, and an E0321 for
/// every line outside the subset.
pub fn parse(text: &str, base: usize) -> (Manifest, Vec<Diagnostic>) {
    let (mut entries, mut errors): (Vec<Entry>, Vec<Diagnostic>) = (Vec::new(), Vec::new());
    let mut package = PackageTable::default();
    let mut link = LinkTable::default();
    let mut programs = ProgramTable::default();
    let (mut table, mut seen) = (Table::None, Vec::new());
    let mut start = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let span = Span::new(base + start, base + start + line.len());
        start += raw.len();
        // A `#` outside a string starts a comment; paths can't hold `"`, so the
        // first `#` after the last quote is the comment.
        let code = strip_comment(line).trim();
        if code.is_empty() {
            continue;
        }
        let header = match code {
            "[packages]" => Some(Table::Packages),
            "[package]" => Some(Table::Package),
            "[link]" => Some(Table::Link),
            "[programs]" => Some(Table::Programs),
            _ => None,
        };
        if code == "[workspace]" {
            let why = "`[workspace]` makes this a workspace's manifest, which holds nothing else \
                       and is no package's: list a member's folder instead";
            errors.push(malformed(why.to_string(), span));
            continue;
        }
        if let Some(next) = header {
            if seen.contains(&next) {
                errors.push(malformed(format!("`{code}` appears twice"), span));
            } else {
                seen.push(next);
                table = next;
            }
            continue;
        }
        if table == Table::Package {
            if let Err(why) = package.line(code) {
                errors.push(malformed(why, span));
            }
            continue;
        }
        if table == Table::Programs {
            if let Err(why) = programs.line(code, span) {
                errors.push(malformed(why, span));
            }
            continue;
        }
        if table == Table::Link {
            if let Err(why) = link.line(code, span) {
                errors.push(malformed_link(why, span));
            }
            continue;
        }
        let entry = match (table, entry(code)) {
            (Table::Packages, Ok(parsed)) => Ok(parsed),
            (Table::Packages, Err(why)) => Err(why),
            _ => Err("an entry needs the `[packages]` table first".to_string()),
        };
        match entry {
            Ok((name, place, requirement, ffi)) => {
                let (path, git, folder) = match place {
                    Place::Path(path) => (path, None, None),
                    Place::Git(url, folder) => (String::new(), Some(url), folder),
                };
                if entries.iter().any(|e| e.name == name) {
                    errors.push(malformed(format!("`{name}` is listed twice"), span));
                } else {
                    entries.push(Entry {
                        name,
                        path,
                        git,
                        folder,
                        requirement,
                        ffi,
                        span,
                    });
                }
            }
            Err(why) => errors.push(malformed(why, span)),
        }
    }
    let manifest = Manifest {
        entries,
        package,
        link,
        programs,
    };
    (manifest, errors)
}

/// `line` without its comment.
pub(super) fn strip_comment(line: &str) -> &str {
    let after_quotes = line.rfind('"').map_or(0, |i| i + 1);
    match line[after_quotes..].find('#') {
        Some(i) => &line[..after_quotes + i],
        None => line,
    }
}

/// `name = "path"` or `name = { path = "…", version = "…" }`, or why
/// the line isn't one.
fn entry(code: &str) -> Result<(String, Place, Option<Requirement>, bool), String> {
    const SHAPE: &str = "expected `name = \"path\"`";
    let (name, value) = code.split_once('=').ok_or(SHAPE)?;
    let name = name.trim();
    let first = name.chars().next().ok_or(SHAPE)?;
    let ident = (first.is_ascii_alphabetic() || first == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ident {
        return Err(format!(
            "`{name}` is not a package name: use letters, digits and `_`"
        ));
    }
    if name == "std" {
        return Err("`std` is the standard library's name: list this package under another".into());
    }
    let value = value.trim();
    if value.starts_with('{') {
        let (place, requirement, ffi) = inline::parse(value)?;
        return Ok((name.to_string(), place, requirement, ffi));
    }
    let path = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .filter(|p| !p.contains(['"', '\\']))
        .ok_or_else(|| format!("the path of `{name}` must be one double-quoted string"))?;
    if path.is_empty() {
        return Err(format!("`{name}` has an empty path"));
    }
    Ok((name.to_string(), Place::Path(path.to_string()), None, false))
}

fn malformed(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0321", format!("bad `{MANIFEST}` line: {why}"), span)
        .with_help(
            "a manifest holds `[packages]` with lines like `geo = \"libs/geo\"` or \
             `geo = { path = \"libs/geo\", version = \"1.2\" }`, and `[package]` with `version = \"1.4.0\"`",
        )
}

/// E0321 for a `[link]` line, with help about that table.
fn malformed_link(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0321", format!("bad `{MANIFEST}` line: {why}"), span).with_help(
        "a `[link]` table holds lists such as `libs = [\"raylib\"]`, `paths = [\"vendor/lib\"]`, \
         `include = [\"vendor/include\"]`, `c = [\"shim.c\"]` and `pkg-config = [\"gtk4\"]`",
    )
}

#[cfg(test)]
mod tests {
    use super::parse;

    fn errors(text: &str) -> Vec<&str> {
        let (_, errors) = parse(text, 0);
        errors
            .iter()
            .map(|d| &text[d.span.start..d.span.end])
            .collect()
    }

    #[test]
    fn entries_parse_with_comments_and_blank_lines() {
        let text = "# deps\n\n[packages]\ngeo = \"libs/geo\"  # shapes\n  json=\"vendor/json\"\n";
        let (manifest, errors) = parse(text, 10);
        assert!(errors.is_empty(), "{errors:?}");
        let entries = manifest.entries;
        let pairs: Vec<(&str, &str)> = entries
            .iter()
            .map(|e| (e.name.as_str(), e.path.as_str()))
            .collect();
        assert_eq!(pairs, [("geo", "libs/geo"), ("json", "vendor/json")]);
        let geo = &entries[0].span;
        assert_eq!(
            &text[geo.start - 10..geo.end - 10],
            "geo = \"libs/geo\"  # shapes"
        );
    }

    #[test]
    fn anything_else_is_e0321() {
        assert_eq!(errors("geo = \"a\""), ["geo = \"a\""]);
        assert_eq!(errors("[deps]"), ["[deps]"]);
        let table = "[packages]\n";
        for bad in [
            "geo = libs",
            "geo = \"\"",
            "1x = \"a\"",
            "geo = \"a\" junk",
            "geo",
            "[packages]",
            "geo = \"a\\b\"",
        ] {
            let text = format!("{table}{bad}");
            assert_eq!(errors(&text), [bad], "{bad}");
        }
        assert_eq!(
            errors("[packages]\ngeo = \"a\"\ngeo = \"b\""),
            ["geo = \"b\""]
        );
    }

    #[test]
    fn messages_say_what_is_wrong() {
        let (_, errors) = parse("[packages]\ngeo = \"a\"\ngeo = \"b\"", 0);
        assert_eq!(errors[0].code, "E0321");
        assert!(
            errors[0].message.contains("listed twice"),
            "{}",
            errors[0].message
        );
    }

    #[test]
    fn versions_and_requirements() {
        let text = "[package]\nversion = \"1.4.0\"\n[packages]\ngeo = { path = \"g\", version = \"1.2\" } # c\n";
        let (manifest, found) = parse(text, 0);
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(
            manifest.package.version.map(|v| v.to_string()),
            Some("1.4.0".into())
        );
        assert_eq!(manifest.entries[0].requirement.map(|r| r.parts), Some(2));
        let package = "[package]\n";
        for bad in ["author = \"geo\"", "version = 1.4.0", "version = \"1.4\""] {
            assert_eq!(errors(&format!("{package}{bad}")), [bad], "{bad}");
        }
        assert_eq!(errors("[package]\n[package]"), ["[package]"]);
        assert_eq!(
            errors("[package]\nversion = \"1.0.0\"\nversion = \"2.0.0\""),
            ["version = \"2.0.0\""]
        );
        let bad = "geo = { path = \"g\", version = \"x\" }";
        assert_eq!(errors(&format!("[packages]\n{bad}")), [bad]);
    }

    #[test]
    fn link_table_in_any_order() {
        use crate::modules::link_table::LinkKey;
        let text = "[link]\nlibs = [\"raylib\"] # gui\n[packages]\ngeo = \"g\"\n[package]\nversion = \"0.1.0\"\n";
        let (manifest, found) = parse(text, 0);
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(manifest.link.values(LinkKey::Libs), ["raylib"]);
        let line = manifest.link.line_of(LinkKey::Libs).unwrap().span;
        assert_eq!(&text[line.start..line.end], "libs = [\"raylib\"] # gui");
        assert_eq!(manifest.entries.len(), 1);
        assert_eq!(errors("[link]\n[link]"), ["[link]"]);
        let bad = "flags = [\"-Wl,-x\"]";
        assert_eq!(errors(&format!("[link]\n{bad}")), [bad]);
        let (_, found) = parse(&format!("[link]\n{bad}"), 0);
        assert_eq!(found[0].code, "E0321");
        assert!(found[0].help.as_deref().unwrap_or("").contains("[link]"));
    }
}
