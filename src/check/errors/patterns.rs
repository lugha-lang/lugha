//! Diagnostics for patterns: or-patterns and `mut` (E0428, E0429), refutable
//! patterns where every value must match (E0433), conditional patterns that
//! always match (W0109), ranges (E0516), constants (E0468, E0517) and
//! struct patterns (E0413, E0518).

use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// E0428: an or-pattern's alternatives bind differently, or `mut` is on
/// something that isn't a binding; `why` says which.
pub(in crate::check) fn or_bindings(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0428", why, span)
        .with_help("every alternative of `p | q` must bind the same names, each at one type")
}

/// E0429: a `let … else` block that can finish normally.
pub(in crate::check) fn let_else_finishes(span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0429",
        "the `else` of a `let … else` must not finish",
        span,
    )
    .with_help("end it with `return`, `break`, `continue` or `panic(…)`")
}

/// E0433: a pattern in `let` without `else`, or in a `for` destructuring,
/// that some value wouldn't match.
pub(in crate::check) fn refutable(span: Span) -> Diagnostic {
    Diagnostic::error("E0433", "this pattern doesn't match every value", span)
        .with_help("use `let … else { … };`, or `match`, for a pattern that can fail")
}

/// W0109: the pattern of an `if let`, a `while let` or a `let … else`
/// matches every value, so testing it decides nothing.
pub(in crate::check) fn always_matches(form: &str, span: Span) -> Diagnostic {
    let (label, help) = match form {
        "if let" => (
            "always matches, so the `if` is always taken",
            "a plain `let p = e;` binds the same names; drop the `if` and any `else`",
        ),
        "while let" => (
            "always matches, so only a `break` ends the loop",
            "write `loop { let p = e; … }`",
        ),
        _ => (
            "always matches, so the `else` never runs",
            "drop the `else`: `let p = e;`",
        ),
    };
    Diagnostic::warning("W0109", "this pattern always matches", span)
        .with_primary_label(label)
        .with_help(help)
}

/// E0516: a range pattern no value is in: `9..=0`, `5..5`.
pub(in crate::check) fn empty_range(lo: &str, hi: &str, inclusive: bool, span: Span) -> Diagnostic {
    let (why, help) = match inclusive {
        true => (
            format!("{lo} is above {hi}"),
            "write the smaller end first: `lo..=hi`",
        ),
        false => (
            format!("`..` stops before {hi}, and {lo} isn't below it"),
            "write the smaller end first; `lo..=hi` includes `hi`",
        ),
    };
    Diagnostic::error("E0516", "this range matches nothing", span)
        .with_label(span, why)
        .with_help(help)
}

/// E0517: `==` in a pattern followed by something other than a constant.
pub(in crate::check) fn not_a_constant(name: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0517",
        format!("only a constant may follow `==` in a pattern, and `{name}` isn't one"),
        span,
    )
    .with_help(format!(
        "compare with anything in a guard: `x if x == {name} =>`"
    ))
}

/// E0468: a bare name in a testing pattern that names a constant, which
/// would bind instead of testing.
pub(in crate::check) fn constant_binding(name: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0468",
        format!("`{name}` is a constant, so this pattern would match anything"),
        span,
    )
    .with_help(format!(
        "to test against it, write `== {name}`; to bind a new name, rename it"
    ))
}

/// E0518: a struct pattern naming `written` can't match a value of type
/// `ty`; the help says what would.
pub(in crate::check) fn struct_pattern_mismatch(
    written: &str,
    ty: &crate::check::Type,
    span: Span,
    help: String,
) -> Diagnostic {
    let message = format!("a `{written}` pattern can't match a value of type `{ty}`");
    Diagnostic::error("E0518", message, span).with_help(help)
}

/// E0413: a struct pattern without `..` leaves out fields of `name`.
pub(in crate::check) fn pattern_missing_fields(
    missing: &[&str],
    name: &str,
    span: Span,
) -> Diagnostic {
    let s = if missing.len() == 1 { "" } else { "s" };
    let list: Vec<String> = missing.iter().map(|f| format!("`{f}`")).collect();
    let message = format!(
        "missing field{s} {} in this `{name}` pattern",
        list.join(", ")
    );
    let help = match missing {
        [one] => format!("write `{one}` (or `{one}: _`), or end the pattern with `..` to skip it"),
        _ => "write them (`field` or `field: _`), or end the pattern with `..` to skip them"
            .to_string(),
    };
    Diagnostic::error("E0413", message, span).with_help(help)
}
