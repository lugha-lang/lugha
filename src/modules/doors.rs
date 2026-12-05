//! A package's doors: the only modules another package may import are its
//! entry, `lib.la`, and the modules `lib.la` re-exports whole
//! (`public import m;`). Every other module is internal (E0342). The
//! package's own modules, and programs under its own manifest, import any.

use super::Read;
use super::packages::{ENTRY, Packages, STD};
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::{lexer, parser};

/// What a package's `lib.la` opens.
#[derive(Debug, Clone)]
pub(super) enum Doors {
    /// It has no `lib.la`, so nothing is open.
    NoEntry,
    /// Its `lib.la` doesn't lex or parse: its own errors are the ones to
    /// fix, so no import of the package is judged.
    Unreadable,
    /// The module paths, below the package, it re-exports whole, in order.
    Open(Vec<Vec<String>>),
}

/// The most doors a help lists before counting the rest.
const LISTED: usize = 8;

impl Packages {
    /// E0342 for an import of `written` (`N.x…`), written in a module of
    /// `package`, when that module isn't one of `N`'s doors.
    pub(super) fn closed(
        &mut self,
        read: &mut Read<'_>,
        package: &Option<String>,
        written: &[String],
        at: Span,
    ) -> Option<Diagnostic> {
        let owner = &written[0];
        // A program under the package's own manifest is still the root
        // here: it belongs to the package the manifest names.
        let from = package.as_ref().or(self.own.as_ref());
        if from == Some(owner) {
            return None;
        }
        let doors = self.doors_of(owner, read);
        let inner = &written[1..];
        let line = format!("`public import {};`", inner.join("."));
        let help = match &doors {
            Doors::Unreadable => return None,
            Doors::Open(open) if open.iter().any(|d| d == inner) => return None,
            Doors::Open(open) => {
                let mut names = vec![owner.clone()];
                names.extend(open.iter().map(|d| format!("{owner}.{}", d.join("."))));
                let mut shown = names[..names.len().min(LISTED)].join(", ");
                if names.len() > LISTED {
                    shown.push_str(&format!(", and {} more", names.len() - LISTED));
                }
                format!(
                    "{owner}'s doors: {shown}; to open `{}`, {owner}'s `{ENTRY}` needs {line}",
                    inner.join(".")
                )
            }
            Doors::NoEntry => format!(
                "`{owner}` has no `{ENTRY}`, so none of its modules is open: \
                 give it one in its source folder holding {line}"
            ),
        };
        let module = written.join(".");
        Some(
            Diagnostic::error(
                "E0342",
                format!("`{module}` is internal to package `{owner}`"),
                at,
            )
            .with_primary_label(format!("not one of {owner}'s doors"))
            .with_help(help),
        )
    }

    /// What `owner`'s `lib.la` opens, read once per build.
    fn doors_of(&mut self, owner: &str, read: &mut Read<'_>) -> Doors {
        if let Some(doors) = self.doors.get(owner) {
            return doors.clone();
        }
        let package = Some(owner.to_string());
        let entry = self.module_root(&package).join(ENTRY);
        // Any failure to read it (missing, a folder) means no entry, as
        // `import N;` already judges it.
        let doors = match read(&entry) {
            Err(_) => Doors::NoEntry,
            Ok(bytes) => {
                let listed = self.listed.get(&package).cloned().unwrap_or_default();
                opened(&String::from_utf8_lossy(&bytes), &listed)
            }
        };
        self.doors.insert(owner.to_string(), doors.clone());
        doors
    }
}

/// The package's own modules `text`, a `lib.la`, re-exports whole: not
/// another package's (a name its manifest lists, `listed`, or `std`).
fn opened(text: &str, listed: &[String]) -> Doors {
    match opened_by(text) {
        None => Doors::Unreadable,
        Some(open) => Doors::Open(
            open.into_iter()
                .filter(|p| p[0] != STD && !listed.contains(&p[0]))
                .collect(),
        ),
    }
}

/// The module paths a `lib.la` holding `text` re-exports whole
/// (`public import a.b;` gives `["a", "b"]`), in order: the package's doors
/// besides `lib.la` itself, with any other package's modules among them.
/// `None` when the text doesn't lex or parse.
pub fn opened_by(text: &str) -> Option<Vec<Vec<String>>> {
    let (tokens, _) = lexer::lex(text).ok()?;
    let (program, _) = parser::parse_from(&tokens, 0).ok()?;
    let open = program
        .imports
        .iter()
        .filter(|i| i.public.is_some() && i.items.is_empty() && i.glob.is_none())
        .map(|i| i.path.iter().map(|p| p.name.clone()).collect())
        .collect();
    Some(open)
}
