//! `lughac facts`: what each function takes, does and reaches, in words for
//! people or as one JSON document for tools.

use super::json::string;
use super::source::{Source, line_col};
use crate::check::facts::{Facts, FunctionFacts, Reach};
use crate::span::Span;

/// The JSON shape's version: a reader checks it before reading the rest.
const VERSION: u32 = 1;

/// The longest path shown in full; a longer one keeps its first steps and
/// its last.
const SHOWN: usize = 6;

/// `facts` in words, or with `json` as one JSON document, ending in a
/// newline.
pub(super) fn render(facts: &Facts, source: &Source, json: bool) -> String {
    if json {
        let functions: Vec<String> = facts
            .functions
            .iter()
            .map(|f| function_json(f, source))
            .collect();
        format!(
            "{{\"facts\":{VERSION},\"functions\":[{}]}}\n",
            functions.join(",")
        )
    } else {
        let records: Vec<String> = facts
            .functions
            .iter()
            .map(|f| function_words(f, source))
            .collect();
        records.join("\n")
    }
}

/// Where `offset` is: the file's name as given, and its line and column.
fn place(source: &Source, offset: usize) -> (&str, usize, usize) {
    let file = source.file_at(offset);
    let (line, column) = line_col(&file.text, offset - file.base);
    (&file.name, line, column)
}

/// The text of `span`, a declaration up to its body, on one line, without
/// the `=` of a function whose body is an expression.
fn signature(source: &Source, span: Span) -> String {
    let file = source.file_at(span.start);
    let start = span.start - file.base;
    let end = (span.end - file.base).min(file.text.len());
    let text = file.text.get(start..end).unwrap_or_default();
    let text = text.trim_end().trim_end_matches('=');
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "`main` calls `load`, which uses Dir" without the quotes, shortened past
/// [`SHOWN`] functions.
pub(super) fn path_words(reach: &Reach) -> String {
    let mut names = reach.path.clone();
    if names.len() > SHOWN {
        let last = names.pop().unwrap_or_default();
        names.truncate(SHOWN - 1);
        names.push("…".to_string());
        names.push(last);
    }
    let Some((first, rest)) = names.split_first() else {
        return reach.what.clone();
    };
    let mut words = first.clone();
    for (i, name) in rest.iter().enumerate() {
        let joint = if i == 0 { " calls " } else { ", which calls " };
        words.push_str(joint);
        words.push_str(name);
    }
    format!("{words}, which {}", reach.what)
}

/// One function's record in words.
fn function_words(f: &FunctionFacts, source: &Source) -> String {
    let (file, line, _) = place(source, f.at.start);
    let mut out = format!(
        "{}   {file}:{line}   {}\n",
        f.name,
        signature(source, f.signature)
    );
    if !f.takes.is_empty() {
        out.push_str(&format!("  takes    {}\n", f.takes.join(", ")));
    }
    for (i, fact) in f.does.iter().enumerate() {
        let label = if i == 0 { "does" } else { "" };
        let (_, line, _) = place(source, fact.span.start);
        let detail = if fact.by.is_empty() {
            format!("line {line}")
        } else {
            format!("{}, line {line}", fact.by)
        };
        out.push_str(&format!("  {label:<8} {} ({detail})\n", fact.what));
    }
    for (i, reach) in f.reaches.iter().enumerate() {
        let label = if i == 0 { "reaches" } else { "" };
        out.push_str(&format!(
            "  {label:<8} {}: {}\n",
            reach.what,
            path_words(reach)
        ));
    }
    if f.does.is_empty() && f.reaches.is_empty() {
        out.push_str("  pure\n");
    }
    out
}

/// One function's record as a JSON object.
fn function_json(f: &FunctionFacts, source: &Source) -> String {
    let (file, line, column) = place(source, f.at.start);
    let strings = |items: &[String]| {
        let items: Vec<String> = items.iter().map(|s| string(s)).collect();
        format!("[{}]", items.join(","))
    };
    let does: Vec<String> = f
        .does
        .iter()
        .map(|fact| {
            let (_, line, _) = place(source, fact.span.start);
            format!(
                "{{\"what\":{},\"by\":{},\"line\":{line}}}",
                string(&fact.what),
                string(&fact.by)
            )
        })
        .collect();
    let reaches: Vec<String> = f
        .reaches
        .iter()
        .map(|r| {
            format!(
                "{{\"what\":{},\"path\":{}}}",
                string(&r.what),
                strings(&r.path)
            )
        })
        .collect();
    format!(
        "{{\"name\":{},\"kind\":{},\"file\":{},\"line\":{line},\"column\":{column},\
         \"signature\":{},\"takes\":{},\"does\":[{}],\"reaches\":[{}]}}",
        string(&f.name),
        string(f.kind.name()),
        string(file),
        string(&signature(source, f.signature)),
        strings(&f.takes),
        does.join(","),
        reaches.join(",")
    )
}
