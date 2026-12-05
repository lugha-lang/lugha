//! The `abi c` section of `lugha.api`: what C built against a library's
//! header depends on. Each export's C signature, the handles, structs and
//! unions they reach, and each of those laid out on every target, targets
//! with the same layout on one line; and how two such sections differ,
//! target by target.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::api_diff::{Change, breaking, minor};
use super::c_header::{declared, prototype, struct_line};
use crate::check::api::Api;
use crate::check::qualify;
use crate::codegen::{CLayout, Target, c_layout};
use crate::modules::Module;

/// The section's name in `lugha.api`.
pub(super) const SECTION: &str = "abi c";

/// The section's lines for `modules` (the package's own), without indent:
/// `targets …` first, then the rest by kind and name; empty when no
/// function there is called by C.
pub(super) fn section<'a>(modules: impl IntoIterator<Item = &'a Module>, api: &Api) -> Vec<String> {
    let found = declared(modules);
    if found.exports.is_empty() {
        return Vec::new();
    }
    // Sorted by kind and name, each struct's layouts after it, the common
    // one first.
    let mut lines: Vec<(String, u8, String)> = Vec::new();
    for (f, shadowed) in &found.exports {
        let line = format!(
            "export {}",
            prototype(f, &found.every_handle, shadowed, false)
        );
        lines.push((format!("export {}", symbol(&line)), 0, line));
    }
    for handle in &found.handles {
        lines.push((format!("handle {handle}"), 0, format!("handle {handle}")));
    }
    for (path, s) in &found.structs {
        let name = &s.name.name;
        let line = struct_line(s, &found.every_handle);
        lines.push((format!("struct {name}"), 0, line));
        let key = qualify(path, name);
        let each: Vec<(Target, CLayout)> = Target::ALL
            .iter()
            .filter_map(|&t| Some((t, c_layout(&key, &api.structs, &api.enums, t)?)))
            .collect();
        for line in layout_lines(name, &each) {
            let rank = if line.contains(" on ") { 2 } else { 1 };
            lines.push((format!("struct {name}"), rank, line));
        }
    }
    lines.sort();
    let mut triples: Vec<&str> = Target::ALL.iter().map(|t| t.triple()).collect();
    triples.sort_unstable();
    let mut out = vec![format!("targets {}", triples.join(" "))];
    out.extend(lines.into_iter().map(|(_, _, line)| line));
    out
}

/// An export line's C symbol: the word before its `(`.
fn symbol(line: &str) -> &str {
    let head = line.split('(').next().unwrap_or(line);
    let word = head.rsplit([' ', '*']).next().unwrap_or(head);
    word.trim()
}

/// `16 bytes, align 8; start at 0, end at 8`.
fn layout_text(layout: &CLayout) -> String {
    let fields: Vec<String> = layout
        .fields
        .iter()
        .map(|(name, at)| format!("{name} at {at}"))
        .collect();
    format!(
        "{} bytes, align {}; {}",
        layout.size,
        layout.align,
        fields.join(", ")
    )
}

/// One line per distinct layout of struct `name`: the most common one
/// (ties going to the one first in lughac's own list of targets) naming no
/// targets, each other one its targets, sorted.
fn layout_lines(name: &str, each: &[(Target, CLayout)]) -> Vec<String> {
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    for (target, layout) in each {
        let text = layout_text(layout);
        match groups.iter_mut().find(|(t, _)| *t == text) {
            Some((_, targets)) => targets.push(target.triple()),
            None => groups.push((text, vec![target.triple()])),
        }
    }
    let common = groups
        .iter()
        .enumerate()
        .max_by_key(|(i, (_, targets))| (targets.len(), std::cmp::Reverse(*i)))
        .map_or(0, |(i, _)| i);
    groups
        .into_iter()
        .enumerate()
        .map(|(i, (text, mut targets))| {
            if i == common {
                format!("layout {name}: {text}")
            } else {
                targets.sort_unstable();
                format!("layout {name} on {}: {text}", targets.join(", "))
            }
        })
        .collect()
}

/// A parsed `abi c` section.
#[derive(Debug, Default)]
pub(super) struct Abi {
    /// The targets its layouts were computed for.
    pub targets: BTreeSet<String>,
    /// Export, handle and struct lines by key: `export span_len`,
    /// `handle Db`, `struct Span`.
    pub items: BTreeMap<String, String>,
    /// Each struct's layout, by name and target.
    pub layouts: BTreeMap<(String, String), String>,
}

/// Reads the section's `lines` (indent removed). A line it doesn't know is
/// kept as an item of its own, so a hand edit shows as a change.
pub(super) fn parse(lines: &[String]) -> Abi {
    let mut abi = Abi::default();
    // `(name, named targets, layout)`: placed once every line is read.
    let mut layouts: Vec<(String, Option<Vec<String>>, String)> = Vec::new();
    for line in lines {
        if let Some(rest) = line.strip_prefix("targets ") {
            abi.targets = rest.split_whitespace().map(str::to_string).collect();
        } else if let Some(rest) = line.strip_prefix("layout ")
            && let Some((head, text)) = rest.split_once(": ")
        {
            let (name, on) = match head.split_once(" on ") {
                Some((name, on)) => (name, Some(on.split(", ").map(str::to_string).collect())),
                None => (head, None),
            };
            layouts.push((name.to_string(), on, text.to_string()));
        } else if line.starts_with("export ") {
            abi.items
                .insert(format!("export {}", symbol(line)), line.clone());
        } else {
            let key = line.split(" {").next().unwrap_or(line).to_string();
            abi.items.insert(key, line.clone());
        }
    }
    for (name, on, text) in &layouts {
        let targets: Vec<String> = match on {
            Some(on) => on.clone(),
            // Every listed target no other line of this struct names.
            None => {
                let named: HashSet<&String> = layouts
                    .iter()
                    .filter(|(n, on, _)| n == name && on.is_some())
                    .flat_map(|(_, on, _)| on.iter().flatten())
                    .collect();
                let rest = abi.targets.iter().filter(|t| !named.contains(t));
                rest.cloned().collect()
            }
        };
        for target in targets {
            abi.layouts.insert((name.clone(), target), text.clone());
        }
    }
    abi
}

/// Every change from `old` to `new`, each line starting `C:`.
pub(super) fn changes(old: &Abi, new: &Abi) -> Vec<Change> {
    let mut found = Vec::new();
    let keys: BTreeSet<&String> = old.items.keys().chain(new.items.keys()).collect();
    for key in keys {
        match (old.items.get(key), new.items.get(key)) {
            (Some(_), None) => found.push(breaking(format!(
                "C: {key} was removed: C built against the old header no longer links or compiles"
            ))),
            (None, Some(_)) => found.push(minor(format!("C: {key} was added"))),
            (Some(a), Some(b)) if a != b => found.extend(changed(key, a, b)),
            _ => {}
        }
    }
    found.extend(layout_changes(old, new));
    found
}

/// What changed in one export or struct line.
fn changed(key: &str, a: &str, b: &str) -> Vec<Change> {
    if !key.starts_with("struct ") && !key.starts_with("union ") {
        return vec![breaking(format!(
            "C: {key} changed from `{a}` to `{b}`: C built against the old header calls it wrongly"
        ))];
    }
    let fields = |line: &str| -> Vec<String> {
        let inner = line.split_once('{').map_or("", |(_, r)| r);
        let inner = inner.trim_end().trim_end_matches('}');
        inner
            .split(';')
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_string)
            .collect()
    };
    let name_of = |field: &str| field.rsplit([' ', '*']).next().unwrap_or(field).to_string();
    let (old, new) = (fields(a), fields(b));
    let mut found = Vec::new();
    let wrongly = "C built against the old header reads it wrongly";
    for f in &old {
        match new.iter().find(|g| name_of(g) == name_of(f)) {
            None => found.push(breaking(format!("C: {key} lost field `{f}`: {wrongly}"))),
            Some(g) if g != f => found.push(breaking(format!(
                "C: {key}'s field `{f}` is now `{g}`: {wrongly}"
            ))),
            Some(_) => {}
        }
    }
    for g in new
        .iter()
        .filter(|g| !old.iter().any(|f| name_of(f) == name_of(g)))
    {
        found.push(breaking(format!("C: {key} gained field `{g}`: {wrongly}")));
    }
    let order = |list: &[String]| list.iter().map(|f| name_of(f)).collect::<Vec<_>>();
    let kept: Vec<String> = order(&old)
        .into_iter()
        .filter(|n| order(&new).contains(n))
        .collect();
    let kept_new: Vec<String> = order(&new)
        .into_iter()
        .filter(|n| kept.contains(n))
        .collect();
    if found.is_empty() && kept != kept_new {
        found.push(breaking(format!(
            "C: {key}'s fields are in a new order: {wrongly}"
        )));
    }
    if found.is_empty() {
        found.push(breaking(format!(
            "C: {key} changed from `{a}` to `{b}`: {wrongly}"
        )));
    }
    found
}

/// Layouts that changed on targets both sections list, for structs both
/// have: one line per struct and change, naming its targets.
fn layout_changes(old: &Abi, new: &Abi) -> Vec<Change> {
    let both: Vec<&String> = old.targets.intersection(&new.targets).collect();
    // (struct, old layout, new layout) → targets.
    let mut moved: BTreeMap<(&str, &str, &str), Vec<&str>> = BTreeMap::new();
    for ((name, target), was) in &old.layouts {
        if !both.contains(&target) {
            continue;
        }
        if let Some(now) = new.layouts.get(&(name.clone(), target.clone()))
            && now != was
        {
            let key = (name.as_str(), was.as_str(), now.as_str());
            moved.entry(key).or_default().push(target);
        }
    }
    moved
        .into_iter()
        .map(|((name, was, now), targets)| {
            let size = |text: &str| -> (u64, u64) {
                let mut words = text.split([' ', ',', ';']).filter(|w| !w.is_empty());
                let bytes = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                let align = words.nth(2).and_then(|w| w.parse().ok()).unwrap_or(0);
                (bytes, align)
            };
            let ((s0, a0), (s1, a1)) = (size(was), size(now));
            let on = targets.join(", ");
            let there = "C built against the old header passes and reads it wrongly there";
            let what = if s0 == s1 {
                format!("{name}'s layout changed from `{was}` to `{now}`")
            } else {
                let grew = if s1 > s0 { "grew" } else { "shrank" };
                let align = if a0 == a1 {
                    String::new()
                } else {
                    format!(" (align {a0} to {a1})")
                };
                format!("{name} {grew} from {s0} to {s1} bytes{align}")
            };
            breaking(format!("C: {what} on {on}: {there}"))
        })
        .collect()
}

#[cfg(test)]
#[path = "api_abi_tests.rs"]
mod tests;
