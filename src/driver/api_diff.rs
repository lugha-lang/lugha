//! How two `lugha.api` files differ, item by item, and what a dependent
//! meets: each change is breaking (some dependent's code may stop
//! compiling) or minor (only something new), and the worst one is the
//! verdict, with the version it needs.

use std::collections::BTreeMap;

use crate::modules::version::Version;

/// How much a change matters to a dependent. Ordered: the worst is last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Impact {
    /// Nothing changed in the items.
    None,
    /// Only something new.
    Minor,
    /// Some dependent's code may stop compiling.
    Breaking,
}

impl Impact {
    /// The word for it: `none`, `minor`, `breaking`.
    pub(super) fn word(self) -> &'static str {
        match self {
            Impact::None => "none",
            Impact::Minor => "minor",
            Impact::Breaking => "breaking",
        }
    }
}

/// One change, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub impact: Impact,
    pub text: String,
}

/// A parsed `lugha.api`: its package line's version, and each item line by
/// module and key.
#[derive(Debug, Default)]
pub(super) struct Snapshot {
    pub version: Option<Version>,
    /// `(module, key)` → the line, without its indent; keys sorted.
    pub items: BTreeMap<(String, String), String>,
    /// The `abi c` section's lines, without indent.
    pub abi: Vec<String>,
}

/// The first line of every `lugha.api` this lughac reads and writes.
pub(super) const HEADER: &str = "lugha-api 1";

/// Reads `text` as a `lugha.api`. `None` when its first line isn't
/// [`HEADER`]. A line it doesn't understand is kept as an item of its own,
/// so a hand edit shows up as a change, never as an error.
pub(super) fn parse(text: &str) -> Option<Snapshot> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut snapshot = Snapshot::default();
    let mut module = String::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("package ") {
            let version = rest.rsplit(' ').next().unwrap_or("");
            snapshot.version = Version::parse(version).ok();
        } else if let Some(path) = line.strip_prefix("module ") {
            module = path.to_string();
        } else if line == super::api_abi::SECTION {
            module = line.to_string();
        } else if module == super::api_abi::SECTION {
            snapshot
                .abi
                .push(line.strip_prefix("  ").unwrap_or(line).to_string());
        } else {
            let item = line.strip_prefix("  ").unwrap_or(line);
            let key = (module.clone(), key_of(item));
            snapshot.items.insert(key, item.to_string());
        }
    }
    Some(snapshot)
}

/// What names an item line across versions: its kind and name (`fun
/// area`, `struct Point`), or the whole line for an `impl` or re-export.
fn key_of(line: &str) -> String {
    if line.starts_with("impl ") || line.starts_with("re-export ") {
        return line.to_string();
    }
    let end = line.find(['(', '<', '{', ':']).unwrap_or(line.len());
    line[..end].trim_end().to_string()
}

/// The item's kind and its name: `("fun", "area")`, `("extern fun", "f")`.
fn kind_and_name(key: &str) -> (&str, &str) {
    let words = if key.starts_with("extern ") { 2 } else { 1 };
    let mut at = 0;
    for _ in 0..words {
        match key[at..].find(' ') {
            Some(i) => at += i + 1,
            None => return (key, ""),
        }
    }
    (key[..at].trim_end(), &key[at..])
}

/// The item as a dependent names it: `geo.area`; an `impl` or a re-export
/// by its line.
fn named(module: &str, key: &str) -> String {
    let (kind, name) = kind_and_name(key);
    match kind {
        "impl" => key.to_string(),
        "re-export" => format!("{module}'s `{key}`"),
        _ if module.is_empty() => key.to_string(),
        _ => format!("{module}.{name}"),
    }
}

/// Every change from `old` to `new`, in module then key order, for
/// package `package`.
pub(super) fn changes(old: &Snapshot, new: &Snapshot, package: &str) -> Vec<Change> {
    let mut found = Vec::new();
    let keys: std::collections::BTreeSet<&(String, String)> =
        old.items.keys().chain(new.items.keys()).collect();
    for key @ (module, item) in keys {
        let name = named(module, item);
        match (old.items.get(key), new.items.get(key)) {
            (Some(_), None) => found.push(breaking(format!(
                "{name} was removed: code that uses it no longer compiles"
            ))),
            (None, Some(_)) => found.push(minor(format!("{name} was added"))),
            (Some(a), Some(b)) if a != b => {
                let (kind, _) = kind_and_name(item);
                found.extend(changed(kind, &name, (a, b), package));
            }
            _ => {}
        }
    }
    let (was, now) = (&old.abi, &new.abi);
    found.extend(super::api_abi::changes(
        &super::api_abi::parse(was),
        &super::api_abi::parse(now),
    ));
    found
}

/// A breaking change, in words.
pub(super) fn breaking(text: String) -> Change {
    Change {
        impact: Impact::Breaking,
        text,
    }
}

/// A minor change, in words.
pub(super) fn minor(text: String) -> Change {
    Change {
        impact: Impact::Minor,
        text,
    }
}

/// The changes inside one item whose line went from `a` to `b`.
fn changed(kind: &str, name: &str, (a, b): (&str, &str), package: &str) -> Vec<Change> {
    let whole = || {
        vec![breaking(format!(
            "{name} changed from `{a}` to `{b}`: code that uses it may no longer compile"
        ))]
    };
    let (Some((head_a, body_a)), Some((head_b, body_b))) = (body(a), body(b)) else {
        return whole();
    };
    if head_a != head_b {
        return whole();
    }
    match kind {
        "struct" => fields(name, (&body_a, &body_b), package),
        "enum" => variants(name, (&body_a, &body_b)),
        "interface" => interface_items(name, (&body_a, &body_b), package),
        _ => whole(),
    }
}

/// A line's text before its braces and the parts between them, split at
/// the top level: `struct P { x: f64, .. }` → `("struct P", ["x: f64", ".."])`.
fn body(line: &str) -> Option<(&str, Vec<String>)> {
    let open = line.find('{')?;
    let inner = line[open..].strip_prefix('{')?.strip_suffix('}')?.trim();
    let separator = if line.starts_with("interface ") {
        ';'
    } else {
        ','
    };
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, c) in inner.char_indices() {
        match c {
            '(' | '<' | '[' | '{' => depth += 1,
            ')' | '>' | ']' | '}' => depth -= 1,
            _ if c == separator && depth == 0 => {
                parts.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        parts.push(last.to_string());
    }
    Some((line[..open].trim_end(), parts))
}

/// The name a part goes by: a field's or variant's name, an interface
/// item's name.
fn part_name(part: &str) -> &str {
    let item = part.strip_prefix("default ").unwrap_or(part);
    let item = item.strip_prefix("fun ").unwrap_or(item);
    let end = item.find(['(', '<', ':']).unwrap_or(item.len());
    item[..end].trim_end()
}

/// The parts of `old` and `new` by name: those only in `old`, those only in
/// `new`, and those in both but different.
type Paired<'a> = (Vec<&'a str>, Vec<&'a str>, Vec<(&'a str, &'a str)>);

fn pair<'a>(old: &'a [String], new: &'a [String]) -> Paired<'a> {
    let find = |list: &'a [String], part: &str| {
        list.iter()
            .find(|p| part_name(p) == part_name(part))
            .map(String::as_str)
    };
    let gone = old.iter().filter(|p| find(new, p).is_none());
    let came = new.iter().filter(|p| find(old, p).is_none());
    let differ = old
        .iter()
        .filter_map(|p| find(new, p).filter(|q| q != p).map(|q| (p.as_str(), q)));
    (
        gone.map(String::as_str).collect(),
        came.map(String::as_str).collect(),
        differ.collect(),
    )
}

fn fields(name: &str, (old, new): (&[String], &[String]), package: &str) -> Vec<Change> {
    let dots = |list: &[String]| list.iter().any(|p| p == "..");
    let mut found = Vec::new();
    let (gone, came, differ) = pair(old, new);
    match (dots(old), dots(new)) {
        (false, true) => found.push(breaking(format!(
            "{name} gained fields that aren't public: its literals outside {package} no longer compile"
        ))),
        (true, false) => found.push(minor(format!("{name}'s fields are all public now"))),
        _ => {}
    }
    for f in gone.into_iter().filter(|f| *f != "..") {
        found.push(breaking(format!(
            "{name} lost public field {}: code that uses it no longer compiles",
            part_name(f)
        )));
    }
    for f in came.into_iter().filter(|f| *f != "..") {
        found.push(if dots(new) {
            minor(format!("{name} gained public field {f}"))
        } else {
            breaking(format!(
                "{name} gained field {f}: its literals outside {package} no longer compile"
            ))
        });
    }
    for (a, b) in differ {
        found.push(breaking(format!(
            "{name}'s field `{a}` is now `{b}`: code that uses it may no longer compile"
        )));
    }
    found
}

fn variants(name: &str, (old, new): (&[String], &[String])) -> Vec<Change> {
    let (gone, came, differ) = pair(old, new);
    let mut found = Vec::new();
    for v in gone {
        found.push(breaking(format!(
            "{name} lost variant {v}: code that names it no longer compiles"
        )));
    }
    for v in came {
        found.push(breaking(format!(
            "{name} gained variant {v}: an exhaustive `match` on it no longer compiles"
        )));
    }
    for (a, b) in differ {
        found.push(breaking(format!(
            "{name}'s variant {a} is now {b}: code that builds or matches it no longer compiles"
        )));
    }
    found
}

fn interface_items(name: &str, (old, new): (&[String], &[String]), package: &str) -> Vec<Change> {
    let defaulted = |p: &str| p.starts_with("default ");
    let (gone, came, differ) = pair(old, new);
    let mut found = Vec::new();
    for i in gone {
        found.push(breaking(format!(
            "{name} lost item {}: code that calls it no longer compiles",
            part_name(i)
        )));
    }
    for i in came {
        let item = part_name(i);
        found.push(if defaulted(i) {
            minor(format!("{name} gained item {item}, with a default"))
        } else {
            breaking(format!(
                "{name} gained item {item} without a default: its implementations outside {package} no longer compile"
            ))
        });
    }
    for (a, b) in differ {
        let item = part_name(a);
        let same =
            a.strip_prefix("default ").unwrap_or(a) == b.strip_prefix("default ").unwrap_or(b);
        found.push(match (same, defaulted(a), defaulted(b)) {
            (true, false, true) => minor(format!("{name}'s item {item} gained a default")),
            (true, true, false) => breaking(format!(
                "{name}'s item {item} lost its default: implementations outside {package} without it no longer compile"
            )),
            _ => breaking(format!(
                "{name}'s item `{a}` is now `{b}`: its callers and implementations may no longer compile"
            )),
        });
    }
    found
}

/// The version a change of `impact` from `from` needs: breaking, the next
/// major (the next minor below 1.0); minor, the next minor (the next patch
/// below 1.0); none, `from` itself.
pub(super) fn needed(from: Version, impact: Impact) -> Version {
    let Version {
        major,
        minor,
        patch,
    } = from;
    let (major, minor, patch) = match (impact, major) {
        (Impact::None, _) => (major, minor, patch),
        (Impact::Breaking, 0) | (Impact::Minor, 1..) => (major, minor + 1, 0),
        (Impact::Breaking, _) => (major + 1, 0, 0),
        (Impact::Minor, 0) => (0, minor, patch + 1),
    };
    Version {
        major,
        minor,
        patch,
    }
}

#[cfg(test)]
#[path = "api_diff_tests.rs"]
mod tests;
