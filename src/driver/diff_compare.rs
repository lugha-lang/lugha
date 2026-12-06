//! Comparing two sides' definitions: what was added, removed, moved,
//! renamed or changed, and the effects each function gained or lost.

use std::collections::{BTreeMap, BTreeSet};

use super::diff_identity::Definition;
use crate::check::facts::{Facts, FunctionFacts};

/// What happened to one definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    Added,
    Removed,
    /// To another module, same name.
    Moved(String),
    /// Same module, another name.
    Renamed(String),
    /// Its signature changed (and maybe its body).
    Signature,
    /// Only its body changed.
    Body,
    /// Neither changed, but what it reaches through its calls did.
    Effects,
}

impl Kind {
    pub(super) fn word(&self) -> &'static str {
        match self {
            Kind::Added => "added",
            Kind::Removed => "removed",
            Kind::Moved(_) => "moved",
            Kind::Renamed(_) => "renamed",
            Kind::Signature | Kind::Body | Kind::Effects => "changed",
        }
    }
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub kind: Kind,
    /// The definition's key, on the old side for a move or rename.
    pub key: String,
    /// `fun`, `struct`, …
    pub what: &'static str,
    /// Effects gained (`true`) or lost, each as a sentence.
    pub effects: Vec<(bool, String)>,
    /// The definition on the side it is shown at: the new one, or the old
    /// one when removed.
    pub at_new: Option<usize>,
    pub at_old: Option<usize>,
}

/// The changes from `old` to `new`, in key order. Facts are by key.
pub(super) fn compare(
    old: &[Definition],
    new: &[Definition],
    old_facts: &BTreeMap<String, FunctionFacts>,
    new_facts: &BTreeMap<String, FunctionFacts>,
) -> Vec<Change> {
    let by_key = |defs: &[Definition]| -> BTreeMap<String, usize> {
        defs.iter()
            .enumerate()
            .map(|(i, d)| (d.key.clone(), i))
            .collect()
    };
    let (olds, news) = (by_key(old), by_key(new));
    let mut changes = Vec::new();
    let mut gone: Vec<usize> = Vec::new();
    let mut fresh: Vec<usize> = Vec::new();
    for (key, &i) in &olds {
        match news.get(key) {
            None => gone.push(i),
            Some(&j) => {
                let (a, b) = (&old[i], &new[j]);
                let effects = effects(key, old_facts, new_facts);
                let kind = if a.signature != b.signature || a.kind != b.kind {
                    Kind::Signature
                } else if a.body != b.body {
                    Kind::Body
                } else if !effects.is_empty() {
                    Kind::Effects
                } else {
                    continue;
                };
                changes.push(change(kind, key, b.kind, effects, Some(j), Some(i)));
            }
        }
    }
    fresh.extend(
        news.iter()
            .filter(|(k, _)| !olds.contains_key(*k))
            .map(|(_, &j)| j),
    );
    // A move or rename: one removed and one added definition with equal
    // texts, the only such pair.
    let same = |a: &Definition, b: &Definition| {
        a.kind == b.kind && a.signature == b.signature && a.body == b.body
    };
    let mut paired = BTreeSet::new();
    for &i in &gone {
        let matches: Vec<usize> = fresh
            .iter()
            .copied()
            .filter(|&j| same(&old[i], &new[j]))
            .collect();
        let rivals = gone.iter().filter(|&&k| same(&old[k], &old[i])).count();
        if let ([j], 1) = (matches.as_slice(), rivals) {
            let (from, to) = (&old[i].key, &new[*j].key);
            let kind = match module(from) == module(to) {
                true => Kind::Renamed(to.clone()),
                false => Kind::Moved(to.clone()),
            };
            changes.push(change(
                kind,
                from,
                new[*j].kind,
                Vec::new(),
                Some(*j),
                Some(i),
            ));
            paired.insert(i);
            fresh.retain(|f| f != j);
        }
    }
    for i in gone.into_iter().filter(|i| !paired.contains(i)) {
        changes.push(change(
            Kind::Removed,
            &old[i].key,
            old[i].kind,
            Vec::new(),
            None,
            Some(i),
        ));
    }
    for j in fresh {
        changes.push(change(
            Kind::Added,
            &new[j].key,
            new[j].kind,
            Vec::new(),
            Some(j),
            None,
        ));
    }
    changes.sort_by(|a, b| a.key.cmp(&b.key));
    changes
}

fn change(
    kind: Kind,
    key: &str,
    what: &'static str,
    effects: Vec<(bool, String)>,
    at_new: Option<usize>,
    at_old: Option<usize>,
) -> Change {
    Change {
        kind,
        key: key.to_string(),
        what,
        effects,
        at_new,
        at_old,
    }
}

/// The module part of `key`: everything before its last `.`, a method's
/// type included (`shop.Point.norm` → `shop.Point`).
fn module(key: &str) -> &str {
    let key = key.split(" (").next().unwrap_or(key);
    key.rsplit_once('.').map_or("", |(m, _)| m)
}

/// The effects of the function `key` gained and lost between the sides:
/// capabilities taken, effects done, effects reached through calls.
fn effects(
    key: &str,
    old: &BTreeMap<String, FunctionFacts>,
    new: &BTreeMap<String, FunctionFacts>,
) -> Vec<(bool, String)> {
    let plain = key.split(" (").next().unwrap_or(key);
    let (Some(a), Some(b)) = (old.get(plain), new.get(plain)) else {
        return Vec::new();
    };
    let sentences = |f: &FunctionFacts| -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for t in &f.takes {
            out.insert(format!("takes {t}"), format!("takes {t}"));
        }
        for d in &f.does {
            out.entry(d.what.clone()).or_insert_with(|| d.what.clone());
        }
        for r in &f.reaches {
            let path = super::facts::path_words(r);
            out.entry(r.what.clone())
                .or_insert_with(|| format!("{}: {path}", r.what));
        }
        out
    };
    let (before, after) = (sentences(a), sentences(b));
    let mut found = Vec::new();
    for (what, shown) in &after {
        if !before.contains_key(what) {
            found.push((true, format!("now {shown}")));
        }
    }
    for what in before.keys() {
        if !after.contains_key(what) {
            found.push((false, format!("no longer {what}")));
        }
    }
    found
}

/// `facts`' functions by key: names of the first unit's own items come
/// bare, so they get `first`'s path (`read_header` → `shop.parse.read_header`).
pub(super) fn facts_by_key(facts: Facts, first: &str) -> BTreeMap<String, FunctionFacts> {
    facts
        .functions
        .into_iter()
        .map(|f| {
            let full = match f.name.split('.').next() {
                Some(head) if first.split('.').next() == Some(head) => f.name.clone(),
                _ if first.is_empty() => f.name.clone(),
                _ => format!("{first}.{}", f.name),
            };
            (full, f)
        })
        .collect()
}

#[cfg(test)]
#[path = "diff_compare_tests.rs"]
mod tests;
