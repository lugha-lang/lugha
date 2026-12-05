//! `@json(…)`: options for the JSON a struct or an enum derives. Each
//! type's options are checked where written (E0210 for an option `@json`
//! doesn't have there, E0519 for one that can't apply) and resolved into
//! rows, `(field or variant, option, value)`, which std.json's derive
//! blocks read through `derive.options()`: `key` for every field or
//! variant (its name in JSON), `omit_none`, `default` and `skip` (valued
//! with the kind of the field's empty value), `other`, and
//! `("", "tag", key)`. A type without `@json` has no rows.

use std::collections::HashMap;

use super::maps::{MAP, SET};
use super::{Checker, Type, errors, json::BOUND};
use crate::ast::{Attribute, Ident, Item, Program};
use crate::span::Span;

/// A type's resolved options, as `derive.options()` gives them.
pub type Rows = Vec<(String, String, String)>;

/// Every type's options, and the tags still to check against their
/// payloads' keys.
#[derive(Default)]
pub(super) struct JsonOptions {
    /// Rows by type key, for types with `@json` anywhere.
    pub rows: HashMap<String, Rows>,
    /// `(tag, payload struct key, variant name, where)`, checked once every
    /// type's options are known.
    tags: Vec<(String, String, String, Span)>,
}

/// The cases `case` takes.
const CASES: [&str; 4] = ["camel", "snake", "kebab", "pascal"];

/// Where an attribute stands, and the options it takes there (and whether
/// each takes a value).
#[derive(Clone, Copy)]
enum Place {
    Struct,
    Enum,
    Field,
    Variant,
}

impl Place {
    fn options(self) -> &'static [(&'static str, bool)] {
        match self {
            Place::Struct => &[("case", true), ("omit_none", false)],
            Place::Enum => &[("tag", true), ("case", true)],
            Place::Field => &[
                ("rename", true),
                ("omit_none", false),
                ("default", false),
                ("skip", false),
            ],
            Place::Variant => &[("rename", true), ("other", false)],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Place::Struct => "a struct",
            Place::Enum => "an enum",
            Place::Field => "a field",
            Place::Variant => "a variant",
        }
    }
}

/// One written option: its name, value, and where.
type Written = HashMap<String, (Option<String>, Span)>;

impl Checker {
    /// After every type says what it derives: each struct's and enum's
    /// `@json` options in `program`, checked and resolved.
    pub(super) fn json_options(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    let members: Vec<&[Attribute]> =
                        s.fields.iter().map(|f| &f.attributes[..]).collect();
                    if s.attributes.is_empty() && members.iter().all(|a| a.is_empty()) {
                        continue;
                    }
                    let names: Vec<&Ident> = s.fields.iter().map(|f| &f.name).collect();
                    self.struct_options(&s.name, &s.attributes, &names, &members);
                }
                Item::Enum(e) => {
                    let members: Vec<&[Attribute]> =
                        e.variants.iter().map(|v| &v.attributes[..]).collect();
                    if e.attributes.is_empty() && members.iter().all(|a| a.is_empty()) {
                        continue;
                    }
                    let names: Vec<&Ident> = e.variants.iter().map(|v| &v.name).collect();
                    self.enum_options(&e.name, &e.attributes, &names, &members);
                }
                _ => {}
            }
        }
    }

    /// After every module's options: E0519 for a tag that a payload's
    /// struct also has as a key.
    pub(super) fn json_tags(&mut self) {
        for (tag, payload, variant, span) in std::mem::take(&mut self.json.tags) {
            let keys: Vec<String> = match self.json.rows.get(&payload) {
                Some(rows) => rows
                    .iter()
                    .filter(|(_, o, _)| o == "key")
                    .map(|(_, _, k)| k.clone())
                    .collect(),
                None => match self.structs.get(&payload) {
                    Some(info) => info.fields.iter().map(|(n, _)| n.clone()).collect(),
                    None => continue,
                },
            };
            if keys.contains(&tag) {
                self.report(errors::json_tag_clash(&tag, &variant, &payload, span));
            }
        }
    }

    /// Whether `owner` derives `json.Json`; E0519 at `span` if not.
    fn derives_json(&mut self, owner: &str, name: &str, span: Span) -> bool {
        let asked = self
            .asking
            .asked
            .contains_key(&(owner.to_string(), BOUND.to_string()));
        if !asked {
            self.report(errors::json_not_derived(name, span));
        }
        asked
    }

    /// The options of `attributes` at `place`: E0210 for one that isn't
    /// there, or with a value it doesn't take or without one it needs.
    fn json_written(&mut self, attributes: &[Attribute], place: Place) -> Written {
        let mut out = Written::new();
        for a in attributes {
            for arg in &a.args {
                let name = &arg.name.name;
                let value = arg.value.as_ref().map(|(v, _)| v.clone());
                let Some(&(_, valued)) = place.options().iter().find(|(o, _)| o == name) else {
                    let known: Vec<String> = place
                        .options()
                        .iter()
                        .map(|(o, _)| format!("`{o}`"))
                        .collect();
                    self.report(errors::json_unknown_option(
                        name,
                        place.name(),
                        &known,
                        arg.name.span,
                    ));
                    continue;
                };
                if valued != value.is_some() {
                    self.report(errors::json_option_value(name, valued, arg.name.span));
                    continue;
                }
                if name == "case"
                    && let Some(case) = &value
                    && !CASES.contains(&case.as_str())
                {
                    self.report(errors::json_unknown_case(case, arg.name.span));
                    continue;
                }
                if name == "rename" && value.as_deref() == Some("") {
                    self.report(errors::json_empty_rename(arg.name.span));
                    continue;
                }
                out.entry(name.clone()).or_insert((value, arg.name.span));
            }
        }
        out
    }

    fn struct_options(
        &mut self,
        name: &Ident,
        own: &[Attribute],
        fields: &[&Ident],
        members: &[&[Attribute]],
    ) {
        let owner = self.key(&name.name);
        let first = own
            .iter()
            .chain(members.iter().flat_map(|m| m.iter()))
            .next();
        let span = first.map_or(name.span, |a| a.span);
        if !self.derives_json(&owner, &name.name, span) {
            return;
        }
        let top = self.json_written(own, Place::Struct);
        let case = top.get("case").and_then(|(v, _)| v.clone());
        let types: Vec<Type> = match self.structs.get(&owner) {
            Some(info) => info.fields.iter().map(|(_, t)| t.clone()).collect(),
            None => return,
        };
        let mut rows = Rows::new();
        let mut seen: HashMap<String, String> = HashMap::new();
        for ((field, attributes), ty) in fields.iter().zip(members).zip(&types) {
            let mine = self.json_written(attributes, Place::Field);
            let key = key_of(&field.name, &mine, case.as_deref());
            if let Some(other) = seen.insert(key.clone(), field.name.clone()) {
                self.report(errors::json_key_clash(
                    &key,
                    "fields",
                    &other,
                    &field.name,
                    field.span,
                ));
            }
            rows.push((field.name.clone(), "key".into(), key));
            let is_option = matches!(ty, Type::Option(_));
            if let Some((_, at)) = mine.get("omit_none")
                && !is_option
            {
                self.report(errors::json_omit_not_option(&field.name, ty, *at));
            }
            if (mine.contains_key("omit_none") || top.contains_key("omit_none")) && is_option {
                rows.push((field.name.clone(), "omit_none".into(), String::new()));
            }
            for option in ["default", "skip"] {
                let Some((_, at)) = mine.get(option) else {
                    continue;
                };
                match empty_kind(ty) {
                    Some(kind) => rows.push((field.name.clone(), option.into(), kind.into())),
                    None => self.report(errors::json_no_empty(option, &field.name, ty, *at)),
                }
            }
        }
        self.json.rows.insert(owner, rows);
    }

    fn enum_options(
        &mut self,
        name: &Ident,
        own: &[Attribute],
        variants: &[&Ident],
        members: &[&[Attribute]],
    ) {
        let owner = self.key(&name.name);
        let first = own
            .iter()
            .chain(members.iter().flat_map(|m| m.iter()))
            .next();
        let span = first.map_or(name.span, |a| a.span);
        if !self.derives_json(&owner, &name.name, span) {
            return;
        }
        let top = self.json_written(own, Place::Enum);
        let case = top.get("case").and_then(|(v, _)| v.clone());
        let tag = top.get("tag").and_then(|(v, _)| v.clone());
        let payloads: Vec<Vec<Type>> = match self.enums.get(&owner) {
            Some(info) => info.variants.iter().map(|(_, p)| p.clone()).collect(),
            None => return,
        };
        let mut rows = Rows::new();
        if let Some(tag) = &tag {
            rows.push((String::new(), "tag".into(), tag.clone()));
        }
        let mut seen: HashMap<String, String> = HashMap::new();
        let mut other: Option<String> = None;
        for ((variant, attributes), parts) in variants.iter().zip(members).zip(&payloads) {
            let mine = self.json_written(attributes, Place::Variant);
            let key = key_of(&variant.name, &mine, case.as_deref());
            if let Some(first) = seen.insert(key.clone(), variant.name.clone()) {
                self.report(errors::json_key_clash(
                    &key,
                    "variants",
                    &first,
                    &variant.name,
                    variant.span,
                ));
            }
            rows.push((variant.name.clone(), "key".into(), key));
            if let Some((_, at)) = mine.get("other") {
                if !parts.is_empty() {
                    self.report(errors::json_other_payload(&variant.name, *at));
                } else if let Some(first) = &other {
                    self.report(errors::json_other_twice(first, &variant.name, *at));
                } else {
                    other = Some(variant.name.clone());
                    rows.push((variant.name.clone(), "other".into(), String::new()));
                }
            }
            let Some(tag) = &tag else { continue };
            match parts.as_slice() {
                [] => {}
                [Type::Struct(key, _)] if key != MAP && key != SET => {
                    self.json.tags.push((
                        tag.clone(),
                        key.clone(),
                        variant.name.clone(),
                        variant.span,
                    ));
                }
                _ => self.report(errors::json_tag_payload(&variant.name, variant.span)),
            }
        }
        self.json.rows.insert(owner, rows);
    }
}

/// A field's or variant's key: its `rename`, else its name in `case`.
fn key_of(name: &str, written: &Written, case: Option<&str>) -> String {
    if let Some((Some(k), _)) = written.get("rename") {
        return k.clone();
    }
    match case {
        Some(case) => in_case(name, case),
        None => name.to_string(),
    }
}

/// `name` in `case`: its words split at `_`, `-` and a lower-case letter or
/// digit before an upper-case one, so `max_tokens` and `ToolUse` both convert.
pub(super) fn in_case(name: &str, case: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' {
            words.push(std::mem::take(&mut word));
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower {
            words.push(std::mem::take(&mut word));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        word.extend(c.to_lowercase());
    }
    words.push(word);
    words.retain(|w| !w.is_empty());
    let capital = |w: &String| {
        let mut chars = w.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
            None => String::new(),
        }
    };
    match case {
        "snake" => words.join("_"),
        "kebab" => words.join("-"),
        "pascal" => words.iter().map(capital).collect(),
        _ => {
            let mut out = words.first().cloned().unwrap_or_default();
            out.extend(words.iter().skip(1).map(capital));
            out
        }
    }
}

/// The kind of `ty`'s empty value, as `std.$json_options` builds it; `None`
/// for a type without one.
fn empty_kind(ty: &Type) -> Option<&'static str> {
    Some(match ty {
        t if t.is_integer() => "integer",
        t if t.is_float() => "float",
        Type::Bool => "bool",
        Type::String => "string",
        Type::Array(_) => "array",
        Type::Struct(k, _) if k == SET => "array",
        Type::Struct(k, _) if k == MAP => "object",
        Type::Option(_) => "null",
        Type::Enum(k, _) if k == "std.$json_value.Value" => "null",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Type, Written, empty_kind, in_case, key_of};
    use crate::span::Span;

    #[test]
    fn a_rename_wins_over_the_case() {
        let mut written = Written::new();
        assert_eq!(key_of("max_tokens", &written, None), "max_tokens");
        assert_eq!(key_of("max_tokens", &written, Some("camel")), "maxTokens");
        written.insert("rename".into(), (Some("limit".into()), Span::new(0, 0)));
        assert_eq!(key_of("max_tokens", &written, Some("camel")), "limit");
    }

    #[test]
    fn empty_values_by_type() {
        assert_eq!(empty_kind(&Type::U8), Some("integer"));
        assert_eq!(empty_kind(&Type::F32), Some("float"));
        assert_eq!(empty_kind(&Type::String), Some("string"));
        assert_eq!(
            empty_kind(&Type::Array(Box::new(Type::Char))),
            Some("array")
        );
        assert_eq!(
            empty_kind(&Type::Struct(super::MAP.into(), vec![])),
            Some("object")
        );
        assert_eq!(
            empty_kind(&Type::Struct(super::SET.into(), vec![])),
            Some("array")
        );
        assert_eq!(
            empty_kind(&Type::Option(Box::new(Type::Char))),
            Some("null")
        );
        assert_eq!(empty_kind(&Type::Char), None);
        assert_eq!(empty_kind(&Type::Struct("P".into(), vec![])), None);
    }

    #[test]
    fn names_convert_between_cases() {
        assert_eq!(in_case("max_tokens", "camel"), "maxTokens");
        assert_eq!(in_case("max_tokens", "kebab"), "max-tokens");
        assert_eq!(in_case("max_tokens", "pascal"), "MaxTokens");
        assert_eq!(in_case("ToolUse", "snake"), "tool_use");
        assert_eq!(in_case("ToolUse", "camel"), "toolUse");
        assert_eq!(in_case("ToolUse", "kebab"), "tool-use");
        assert_eq!(in_case("Text", "snake"), "text");
        assert_eq!(in_case("v2_name", "camel"), "v2Name");
        assert_eq!(in_case("HTTPCode", "snake"), "httpcode");
    }
}
