//! The trailing comma that keeps a list broken: a list whose last element
//! is followed by `,` in the source prints one element per line even when
//! it would fit on one, so the writer chooses with the comma.

use super::Printer;

impl Printer<'_> {
    /// Whether the source's next token after byte `end` (a list's last
    /// element) is `,`, past white space and comments.
    pub(super) fn comma_after(&self, end: usize) -> bool {
        comma_at(self.src, end)
    }

    /// Whether a list ending at `last` (its last element's end; `None`
    /// when empty) is written with a trailing comma.
    pub(super) fn kept(&self, last: Option<usize>) -> bool {
        last.is_some_and(|end| self.comma_after(end))
    }

    /// [`Printer::kept`] for a list of expressions.
    pub(super) fn kept_exprs(&self, es: &[crate::ast::Expr]) -> bool {
        self.kept(es.last().map(|e| e.span.end))
    }
}

/// [`Printer::comma_after`] on a bare source, for the tests.
fn comma_at(src: &str, end: usize) -> bool {
    let mut rest = src.get(end..).unwrap_or("");
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, r)| r);
        } else {
            return rest.starts_with(',');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::comma_at;

    #[test]
    fn a_comma_is_found_past_space_and_comments() {
        assert!(comma_at("f(a, b,)", 6));
        assert!(comma_at("f(\n    b // last\n    ,\n)", 8));
        assert!(comma_at("[b /* x */ ,]", 2));
        assert!(!comma_at("f(a, b)", 6));
        assert!(!comma_at("f(a, b // , not this\n)", 6));
        assert!(!comma_at("b", 1));
    }
}
