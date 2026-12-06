//! A manifest's `[programs]` table: the package's programs by name,
//! `admin = "cmd/admin.la"`, the first the one `lughac run` takes without
//! a file.

use crate::span::Span;

/// One `name = "path"` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The name `lughac run NAME` takes, and `build`'s output.
    pub name: String,
    /// The main file, relative to the manifest's folder.
    pub path: String,
    /// The whole line, in the shared offset space.
    pub span: Span,
}

/// What a `[programs]` table says, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramTable {
    pub programs: Vec<Program>,
}

impl ProgramTable {
    /// Adds one line of the table, or says why it isn't one.
    pub(super) fn line(&mut self, code: &str, span: Span) -> Result<(), String> {
        let (name, value) = code
            .split_once('=')
            .ok_or("expected `name = \"path\"`, such as `admin = \"cmd/admin.la\"`")?;
        let name = name.trim();
        let path = value
            .trim()
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .filter(|v| !v.contains('"'))
            .ok_or_else(|| format!("the path of `{name}` must be one double-quoted string"))?;
        check_name(name)?;
        check_path(name, path)?;
        if self.programs.iter().any(|p| p.name == name) {
            return Err(format!("`{name}` is listed twice"));
        }
        self.programs.push(Program {
            name: name.to_string(),
            path: path.to_string(),
            span,
        });
        Ok(())
    }
}

/// A program's name becomes a file's: letters, digits, `_` and `-`, not
/// starting with `-`, so it is never read as an option.
fn check_name(name: &str) -> Result<(), String> {
    let plain = !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    match plain {
        true => Ok(()),
        false => Err(format!(
            "`{name}` is not a program name: use letters, digits, `_` and `-`"
        )),
    }
}

/// A program's file is a `.la` file inside the package: relative, `/`
/// between parts, none empty, `.` or `..`.
fn check_path(name: &str, path: &str) -> Result<(), String> {
    let inside = !path.contains('\\')
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..");
    if !inside {
        return Err(format!(
            "the path of `{name}` must be a file inside the package, such as `cmd/{name}.la`"
        ));
    }
    if !path.ends_with(".la") {
        return Err(format!("the path of `{name}` must be a `.la` file"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::ProgramTable;
    use crate::span::Span;

    fn table(lines: &[&str]) -> Result<ProgramTable, String> {
        let mut t = ProgramTable::default();
        for line in lines {
            t.line(line, Span::new(0, 0))?;
        }
        Ok(t)
    }

    #[test]
    fn lines_keep_their_order() {
        let t = table(&[
            "server = \"cmd/server.la\"",
            "admin-cli = \"tools/admin.la\"",
        ])
        .unwrap();
        let names: Vec<_> = t
            .programs
            .iter()
            .map(|p| (p.name.as_str(), p.path.as_str()))
            .collect();
        assert_eq!(
            names,
            [("server", "cmd/server.la"), ("admin-cli", "tools/admin.la")]
        );
    }

    #[test]
    fn bad_lines_say_why() {
        for bad in [
            "server",
            "server = cmd/server.la",
            "-x = \"cmd/x.la\"",
            "a.b = \"cmd/x.la\"",
            "x = \"/abs/x.la\"",
            "x = \"../x.la\"",
            "x = \"cmd/./x.la\"",
            "x = \"cmd\\\\x.la\"",
            "x = \"cmd/x\"",
            "x = \"\"",
        ] {
            assert!(table(&[bad]).is_err(), "{bad}");
        }
        let twice = table(&["x = \"a.la\"", "x = \"b.la\""]).unwrap_err();
        assert!(twice.contains("twice"), "{twice}");
    }
}
