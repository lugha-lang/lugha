//! Words, and the raw strings an `r` may start: `r"…"`, `r#"…"#` (as many `#` as the text needs, up to
//! 255) and the multiline `r"""` … `"""`. Nothing inside is special: a
//! backslash is a backslash and a brace a brace. A raw block follows the
//! margin and tag rules of `lexer::text_block`.

use super::text_block::Step;
use super::{Lexer, TokenKind, is_ident_byte, token};
use crate::diagnostic::Diagnostic;
use crate::span::Span;

impl Lexer<'_> {
    /// Lexes a word: a keyword, a name, or the `r` of a raw string.
    pub(super) fn identifier(&mut self, start: usize) {
        self.skip_while(is_ident_byte);
        // `r` is a prefix only right before its quotes: `r "x"` is a name and a string.
        if &self.src[start..self.pos] == "r" && self.at_raw() {
            return self.raw(start);
        }
        let word = &self.src[start..self.pos];
        let kind = token::keyword(word).unwrap_or_else(|| TokenKind::Ident(word.to_string()));
        self.push(kind, start);
    }

    /// Whether the `r` just lexed starts a raw string: `#`s, then `"`.
    pub(super) fn at_raw(&self) -> bool {
        let hashes = self.src[self.pos..]
            .bytes()
            .take_while(|&b| b == b'#')
            .count();
        self.byte_at(hashes) == Some(b'"')
    }

    /// Lexes a raw string whose `r` is at `start`, `pos` just after it.
    pub(super) fn raw(&mut self, start: usize) {
        let hashes = self.skip_while(|b| b == b'#');
        if hashes > 255 {
            let span = Span::new(start + 1, self.pos);
            let message = "at most 255 `#` around a raw string";
            let help = "one `#` more than the text's longest run of `\"#…` is enough";
            self.error(Diagnostic::error("E0114", message, span).with_help(help));
        }
        if self.src[self.pos..].starts_with("\"\"\"") {
            let quotes = self.pos;
            return self.text_block(start, quotes, Some(hashes));
        }
        self.pos += 1;
        let close = format!("\"{}", "#".repeat(hashes));
        let rest = &self.src[self.pos..];
        let line_end = rest.find('\n').unwrap_or(rest.len());
        if let Some(i) = rest[..line_end].find(close.as_str()) {
            let value = rest[..i].to_string();
            self.pos += i + close.len();
            return self.push(TokenKind::Str(value), start);
        }
        self.pos += line_end;
        if self.src[..self.pos].ends_with('\r') {
            self.pos -= 1;
        }
        let span = Span::new(start, self.pos);
        let help = format!(
            "a raw string ends at `{close}` on its line; use `r\"\"\"` for text over several lines"
        );
        self.error(Diagnostic::error("E0102", "unterminated raw string", span).with_help(help));
    }

    /// A raw block's text after its first line's start, as written, up to
    /// its closing line.
    pub(super) fn raw_lines(&mut self, start: usize) {
        let close = self
            .block
            .as_ref()
            .map_or_else(|| "\"\"\"".to_string(), |b| b.close.clone());
        let mut value = String::new();
        loop {
            let Some(c) = self.peek_char() else {
                return self.block_unclosed();
            };
            if let Some(n) = self.line_break() {
                value.push('\n');
                self.pos += n;
                if self.after_break(value.len()) == Step::Closed {
                    self.push(TokenKind::Str(value), start);
                    return self.finish_block();
                }
                continue;
            }
            if self.src[self.pos..].starts_with(close.as_str()) {
                let span = Span::new(self.pos, self.pos + close.len());
                let message = format!("the closing `{close}` must be on its own line");
                let help = format!(
                    "put the closing `{close}` on a line of its own: its indentation is the margin"
                );
                self.error(Diagnostic::error("E0114", message, span).with_help(help));
                self.pos += close.len();
                self.push(TokenKind::Str(value), start);
                return self.finish_block();
            }
            value.push(c);
            self.pos += c.len_utf8();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lexer::TokenKind::*;
    use crate::lexer::test_util::{errors, kinds};

    fn one(src: &str) -> String {
        match kinds(src).as_slice() {
            [Str(s)] => s.clone(),
            other => panic!("{src:?}: {other:?}"),
        }
    }

    #[test]
    fn nothing_inside_is_special() {
        assert_eq!(one(r#"r"a\nb{x}\""#), r"a\nb{x}\");
        assert_eq!(one(r#"r"C:\Users\ann""#), r"C:\Users\ann");
        assert_eq!(one(r#"r"""#), "");
    }

    #[test]
    fn hashes_let_the_text_hold_quotes() {
        assert_eq!(one(r##"r#"say "hi""#"##), r#"say "hi""#);
        assert_eq!(one(r###"r##"a "# b"##"###), r##"a "# b"##);
        assert_eq!(one(r##"r#""#"##), "");
    }

    #[test]
    fn r_is_a_prefix_only_right_before_its_quotes() {
        assert_eq!(
            kinds(r#"r = r "x""#),
            [Ident("r".into()), Eq, Ident("r".into()), Str("x".into())]
        );
        assert_eq!(
            kinds(r#"bar"x" r(1)"#),
            [
                Ident("bar".into()),
                Str("x".into()),
                Ident("r".into()),
                LParen,
                Int(1),
                RParen
            ]
        );
        assert_eq!(kinds("r #{1}")[1], HashBrace);
    }

    #[test]
    fn a_raw_block_keeps_backslashes_and_braces() {
        let src = "r\"\"\"json\n    {\"a\": \"\\n\"} \\\n      {x}\n    \"\"\"";
        assert_eq!(one(src), "{\"a\": \"\\n\"} \\\n  {x}\n");
        assert_eq!(one("r\"\"\"\r\n  a\r\n  \"\"\""), "a\n");
        assert_eq!(one("r\"\"\"\n  \"\"\""), "");
    }

    #[test]
    fn a_hashed_raw_block_holds_a_line_of_quotes() {
        let src = "r#\"\"\"\n  a\n  \"\"\"\n  b\n  \"\"\"#";
        assert_eq!(one(src), "a\n\"\"\"\nb\n");
    }

    #[test]
    fn format_keeps_its_holes() {
        assert_eq!(kinds(r#"format(r"{} \d", 1)"#)[2], Str(r"{} \d".into()));
    }

    #[test]
    fn the_span_covers_the_whole_literal() {
        let src = r##"let s = r#"a"#;"##;
        let (tokens, _) = crate::lexer::lex(src).unwrap();
        let t = &tokens[3];
        assert_eq!(&src[t.span.start..t.span.end], r##"r#"a"#"##);
    }

    #[test]
    fn mistakes() {
        assert_eq!(errors("r\"abc\nlet"), [("E0102", "r\"abc")]);
        assert_eq!(errors("r#\"abc\" x\n"), [("E0102", "r#\"abc\" x")]);
        let many = format!("r{}\"x\"{}", "#".repeat(256), "#".repeat(256));
        assert_eq!(errors(&many)[0].0, "E0114");
        assert_eq!(errors("r\"\"\"\n    a\n  b\n    \"\"\""), [("E0114", "  ")]);
        assert_eq!(errors("r\"\"\" x\n  a\n  \"\"\""), [("E0114", "x")]);
        assert_eq!(errors("r\"\"\"\n  a\"\"\""), [("E0114", "\"\"\"")]);
        assert_eq!(errors("r\"\"\"\n  a\n"), [("E0102", "r\"\"\"")]);
        assert_eq!(errors("\"{r\"\"\""), [("E0114", "r\"\"\""), ("E0111", "{")]);
    }
}
