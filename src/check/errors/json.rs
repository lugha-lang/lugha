//! `@json(…)`'s diagnostics: E0210 for an option `@json` doesn't have in
//! its place, or written with the wrong shape; E0519 for one that can't
//! apply to what it stands before.

use crate::check::Type;
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// E0210: `@json` has no option `name` before `place`.
pub(in crate::check) fn json_unknown_option(
    name: &str,
    place: &str,
    known: &[String],
    span: Span,
) -> Diagnostic {
    Diagnostic::error(
        "E0210",
        format!("`@json` has no option `{name}` before {place}"),
        span,
    )
    .with_help(format!("before {place} it takes {}", known.join(", ")))
}

/// E0210: option `name` written without the value it needs, or with one it
/// doesn't take.
pub(in crate::check) fn json_option_value(name: &str, valued: bool, span: Span) -> Diagnostic {
    if valued {
        Diagnostic::error("E0210", format!("`{name}` needs a value"), span)
            .with_help(format!("write `{name} = \"…\"`"))
    } else {
        Diagnostic::error("E0210", format!("`{name}` takes no value"), span)
            .with_help(format!("write `{name}` alone"))
    }
}

/// E0210: a `case` that isn't one of the four.
pub(in crate::check) fn json_unknown_case(case: &str, span: Span) -> Diagnostic {
    Diagnostic::error("E0210", format!("`@json` has no case \"{case}\""), span)
        .with_help("`case` is \"camel\", \"snake\", \"kebab\" or \"pascal\"")
}

fn e0519(message: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0519", message, span)
}

/// E0519: `rename = ""`.
pub(in crate::check) fn json_empty_rename(span: Span) -> Diagnostic {
    e0519("a JSON key can't be empty".into(), span).with_help("write the key: `rename = \"name\"`")
}

/// E0519: `@json` on a type that doesn't derive `json.Json`.
pub(in crate::check) fn json_not_derived(name: &str, span: Span) -> Diagnostic {
    e0519(format!("`@json` options are for derived JSON, and `{name}` doesn't derive `json.Json`"), span)
        .with_help(format!(
            "add `with json.Json` after `{name}`'s closing brace; a type writing `impl json.Json` by hand shapes its own JSON"
        ))
}

/// E0519: two fields or variants with one key in JSON.
pub(in crate::check) fn json_key_clash(
    key: &str,
    what: &str,
    first: &str,
    second: &str,
    span: Span,
) -> Diagnostic {
    e0519(
        format!("two {what} are \"{key}\" in JSON: `{first}` and `{second}`"),
        span,
    )
    .with_help(format!(
        "give one of them another key: `@json(rename = \"…\") {second}`"
    ))
}

/// E0519: `omit_none` on a field that isn't an `Option`.
pub(in crate::check) fn json_omit_not_option(field: &str, ty: &Type, span: Span) -> Diagnostic {
    e0519(
        format!("`omit_none` needs an `Option`, and `{field}` is `{ty}`"),
        span,
    )
    .with_help(format!(
        "declare the field `{field}: Option<{ty}>`, or take `omit_none` away"
    ))
}

/// E0519: `default` or `skip` on a field whose type has no empty value.
pub(in crate::check) fn json_no_empty(
    option: &str,
    field: &str,
    ty: &Type,
    span: Span,
) -> Diagnostic {
    e0519(format!("`{option}` needs a type with an empty value, and `{field}` is `{ty}`"), span).with_help(
        "numbers, `bool`, `string`, arrays, maps, sets, `Option` and `json.Value` have one (0, false, \"\", empty, `None`, null); make the field an `Option` instead",
    )
}

/// E0519: `other` on a variant with a payload.
pub(in crate::check) fn json_other_payload(variant: &str, span: Span) -> Diagnostic {
    e0519(
        format!("`other` needs a variant without a payload, and `{variant}` has one"),
        span,
    )
    .with_help("add a variant for unknown names: `@json(other) Unknown`")
}

/// E0519: a second `other`.
pub(in crate::check) fn json_other_twice(first: &str, second: &str, span: Span) -> Diagnostic {
    e0519(format!("`{first}` and `{second}` are both `other`"), span)
        .with_help("an unknown name goes to one variant: keep `other` on one of them")
}

/// E0519: a tagged enum's variant whose payload isn't one struct.
pub(in crate::check) fn json_tag_payload(variant: &str, span: Span) -> Diagnostic {
    e0519(format!("with `tag`, `{variant}` needs no payload or one struct"), span).with_help(format!(
        "a tagged variant's members come from a struct: declare one and write `{variant}({variant})`"
    ))
}

/// E0519: a tag that a payload's struct also has as a key.
pub(in crate::check) fn json_tag_clash(
    tag: &str,
    variant: &str,
    payload: &str,
    span: Span,
) -> Diagnostic {
    let short = payload.rsplit('.').next().unwrap_or(payload);
    e0519(
        format!("`{variant}`'s `{short}` has a key \"{tag}\", which is the tag"),
        span,
    )
    .with_help("rename that field with `@json(rename = \"…\")`, or choose another tag")
}
