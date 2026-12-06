//! `lughac diff`'s report: human text, one line per definition, or one
//! JSON document.

use super::api_diff::{self, Impact};
use super::diff::{Found, Side};
use super::diff_compare::{Change, Kind};
use super::source::{Source, line_col};

/// Where the definition at offset `at` of `source` is: file and line.
fn place(source: &Source, at: usize) -> (String, usize) {
    let file = source.file_at(at);
    let (line, _) = line_col(&file.text, at.saturating_sub(file.base));
    (file.name.clone(), line)
}

/// A change's name column: `key`, or `key → to` for a move or rename.
fn name(change: &Change) -> String {
    match &change.kind {
        Kind::Moved(to) | Kind::Renamed(to) => format!("{} → {to}", change.key),
        _ => change.key.clone(),
    }
}

/// Whether the API change `text` is about the definition `key`: it starts
/// with the key's name, then a space or a `:`.
fn about(text: &str, key: &str) -> bool {
    let key = key.split(" (").next().unwrap_or(key);
    text.strip_prefix(key)
        .is_some_and(|rest| rest.starts_with([' ', ':']))
}

/// The API changes about `change`'s definition, on either side's name.
fn attached<'a>(change: &Change, api: &'a [api_diff::Change]) -> Vec<&'a api_diff::Change> {
    let to = match &change.kind {
        Kind::Moved(to) | Kind::Renamed(to) => Some(to.as_str()),
        _ => None,
    };
    api.iter()
        .filter(|a| about(&a.text, &change.key) || to.is_some_and(|t| about(&a.text, t)))
        .collect()
}

/// The worst of `api`'s impacts.
fn worst(api: &[&api_diff::Change]) -> Impact {
    api.iter().map(|c| c.impact).max().unwrap_or(Impact::None)
}

/// What a change says after its name: what kind of change, and its API
/// verdict when `lughac api` lists the definition; a changed signature's
/// with the reason.
fn detail(change: &Change, api: &[&api_diff::Change]) -> String {
    let base = match &change.kind {
        Kind::Moved(_) | Kind::Renamed(_) => "body unchanged".to_string(),
        Kind::Signature => format!("{} signature", change.what),
        Kind::Body => format!("{} body", change.what),
        Kind::Effects => "what it reaches".to_string(),
        Kind::Added | Kind::Removed => change.what.to_string(),
    };
    let key = change.key.split(" (").next().unwrap_or(&change.key);
    match (&change.kind, api) {
        (_, []) => base,
        (Kind::Signature, [one]) => {
            let reason = one.text.strip_prefix(key).unwrap_or(&one.text).trim_start();
            format!("{base}: {}: {reason}", one.impact.word())
        }
        _ => match worst(api) {
            Impact::None => base,
            impact => format!("{base}; {}", impact.word()),
        },
    }
}

/// The side and offset a change is shown at.
fn located<'a>(change: &Change, found: &'a Found) -> Option<(&'a Side, usize)> {
    match (change.at_new, change.at_old) {
        (Some(j), _) => Some((&found.new, found.new.definitions[j].at.start)),
        (None, Some(i)) => Some((&found.old, found.old.definitions[i].at.start)),
        _ => None,
    }
}

/// The report in words.
pub(super) fn human(package: &str, found: &Found) -> String {
    let mut out = format!(
        "{package} {} ({}) → {} ({})\n",
        found.old.version, found.old.label, found.new.version, found.new.label
    );
    if found.changes.is_empty() && found.api.is_empty() {
        out.push_str("\nno definition changed\n");
        return out;
    }
    out.push('\n');
    let at = |c: &Change| {
        located(c, found)
            .map(|(side, offset)| {
                let (file, line) = place(&side.source, offset);
                format!("{file}:{line}")
            })
            .unwrap_or_default()
    };
    let width = |text: &dyn Fn(&Change) -> String| {
        let longest = found.changes.iter().map(|c| text(c).chars().count()).max();
        longest.unwrap_or(0)
    };
    let (names, places) = (width(&name), width(&at));
    for change in &found.changes {
        out.push_str(&format!(
            "{:<8}  {:<names$}  {:<places$}  {}\n",
            change.kind.word(),
            name(change),
            at(change),
            detail(change, &attached(change, &found.api))
        ));
        for (_, effect) in &change.effects {
            out.push_str(&format!("            {effect}\n"));
        }
    }
    // API changes no definition's line carries: impls, re-exports, a
    // signature's second reason.
    let shown: Vec<&api_diff::Change> = found
        .changes
        .iter()
        .flat_map(|c| {
            let api = attached(c, &found.api);
            match (&c.kind, api.as_slice()) {
                (Kind::Signature, [_]) | (_, []) => api,
                (Kind::Signature, _) => Vec::new(),
                _ => api,
            }
        })
        .collect();
    let rest: Vec<&api_diff::Change> = found
        .api
        .iter()
        .filter(|a| !shown.iter().any(|s| std::ptr::eq(*s, *a)))
        .collect();
    if !rest.is_empty() {
        out.push_str("\nalso in the API, as `lughac api --check` sees it:\n");
        for c in rest {
            out.push_str(&format!("  {}: {}\n", c.impact.word(), c.text));
        }
    }
    let parts: Vec<String> = counts(found)
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(w, n)| format!("{n} {w}"))
        .collect();
    let verdict = match found.verdict.word() {
        "none" => "no API change".to_string(),
        word => word.to_string(),
    };
    out.push_str(&format!(
        "\n{} definitions: {}; {verdict}\n",
        found.changes.len(),
        match parts.is_empty() {
            true => "none".to_string(),
            false => parts.join(", "),
        }
    ));
    out
}

/// How many changes of each kind, in the summary's order.
fn counts(found: &Found) -> Vec<(&'static str, usize)> {
    ["changed", "moved", "renamed", "added", "removed"]
        .into_iter()
        .map(|w| {
            (
                w,
                found.changes.iter().filter(|c| c.kind.word() == w).count(),
            )
        })
        .collect()
}

/// The summary line's facts, for JSON.
fn summary(found: &Found) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    out.insert("definitions".into(), found.changes.len().into());
    for (word, n) in counts(found) {
        out.insert(word.into(), n.into());
    }
    out.insert("verdict".into(), found.verdict.word().into());
    serde_json::Value::Object(out)
}

/// The report as one JSON document.
pub(super) fn json(package: &str, found: &Found) -> String {
    use serde_json::{Value, json};
    let side = |s: &Side| {
        json!({
            "rev": s.rev,
            "commit": s.commit,
            "label": s.label,
            "version": s.version.to_string(),
        })
    };
    let changes: Vec<Value> = found
        .changes
        .iter()
        .map(|c| {
            let to = match &c.kind {
                Kind::Moved(t) | Kind::Renamed(t) => Some(t.clone()),
                _ => None,
            };
            let (file, line) = located(c, found)
                .map(|(s, at)| place(&s.source, at))
                .map_or((None, None), |(f, l)| (Some(f), Some(l)));
            let effects: Vec<Value> = c
                .effects
                .iter()
                .map(|(gained, text)| {
                    let change = if *gained { "gained" } else { "lost" };
                    json!({"change": change, "text": text})
                })
                .collect();
            let api = attached(c, &found.api);
            json!({
                "kind": c.kind.word(),
                "change": detail(c, &[]),
                "verdict": worst(&api).word(),
                "api": api.iter().map(|a| a.text.clone()).collect::<Vec<_>>(),
                "name": c.key,
                "to": to,
                "what": c.what,
                "effects": effects,
                "file": file,
                "line": line,
            })
        })
        .collect();
    let api: Vec<Value> = found
        .api
        .iter()
        .map(|c| json!({"impact": c.impact.word(), "text": c.text}))
        .collect();
    let document = json!({
        "diff": 1,
        "package": package,
        "old": side(&found.old),
        "new": side(&found.new),
        "changes": changes,
        "api": api,
        "summary": summary(found),
    });
    format!("{document}\n")
}
