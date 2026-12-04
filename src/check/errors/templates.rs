//! Diagnostics for format specifiers (E0431), `format` templates (E0432)
//! and values interpolated into SQL text (W0110).

use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// E0431: a format specifier that is malformed, or doesn't apply to its
/// value; `why` says which.
pub(in crate::check) fn bad_format(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0431", why, span)
        .with_help("a specifier is `[[fill]align][#][0][width][.precision][kind]`, e.g. `{x:>8.2}`")
}

/// E0432: a `format` template that isn't a literal, is malformed, or has
/// a different number of holes than values.
pub(in crate::check) fn bad_template(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0432", why, span)
        .with_help("write `format(\"{} and {:>5}\", a, b)`: one `{}` or `{:spec}` per value")
}

/// W0110: a value that isn't a constant interpolated into a `"""sql`
/// string.
pub(in crate::check) fn sql_value(span: Span) -> Diagnostic {
    Diagnostic::warning("W0110", "a value interpolated into SQL text", span)
        .with_primary_label("this text becomes part of the query")
        .with_help(
            "pass it as a query parameter (`?`, `$1`) instead; text from a `const` doesn't warn",
        )
}
