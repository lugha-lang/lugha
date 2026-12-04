//! String literals.
//!
//! A string may not contain a raw line break: an unclosed string ends at the
//! end of its line, so one missing `"` can't swallow the rest of the file.
//! Multiline strings, `"""`, are `lexer::text_block`'s.

use super::text_block::Step;
use super::{Lexer, TokenKind};
use crate::diagnostic::Diagnostic;
use crate::span::Span;

impl Lexer<'_> {
    /// Lexes a string literal starting at `start`, which holds `"`.
    /// Interpolations are lexed in `lexer::interp`.
    pub(super) fn string(&mut self, start: usize) {
        if self.src[start..].starts_with("\"\"\"") {
            return self.text_block(start, start, None);
        }
        self.pos += 1;
        if self.after_format() {
            return self.template(start, false);
        }
        self.string_text(start, start, true, false);
    }

    /// Whether the tokens so far end in `format (`, not after a `.`: the
    /// intrinsic's template comes next.
    pub(super) fn after_format(&self) -> bool {
        match self.tokens.as_slice() {
            [.., before, name, paren] => {
                paren.kind == TokenKind::LParen
                    && name.kind == TokenKind::Ident("format".to_string())
                    && before.kind != TokenKind::Dot
            }
            [name, paren] => {
                paren.kind == TokenKind::LParen
                    && name.kind == TokenKind::Ident("format".to_string())
            }
            _ => false,
        }
    }

    /// A `format` template after its `"` (or a block's first line):
    /// escapes decoded, braces kept as written for `template` to read, so
    /// nothing interpolates.
    pub(super) fn template(&mut self, start: usize, block: bool) {
        let mut value = String::new();
        loop {
            if block {
                match self.block_step(&mut value) {
                    Step::Plain => {}
                    Step::Consumed => continue,
                    Step::Closed => {
                        self.push(TokenKind::Str(value), start);
                        return self.finish_block();
                    }
                }
            }
            match self.peek_char() {
                None if block => return self.block_unclosed(),
                None | Some('\n') => return self.unterminated(start),
                Some('\r') if self.byte_at(1) == Some(b'\n') => return self.unterminated(start),
                Some('"') => {
                    self.pos += 1;
                    return self.push(TokenKind::Str(value), start);
                }
                Some('\\') => self.escape(&mut value),
                Some(c) => {
                    value.push(c);
                    self.pos += c.len_utf8();
                }
            }
        }
    }

    pub(super) fn escape(&mut self, value: &mut String) {
        let at = self.pos;
        let decoded = match self.src[at + 1..].chars().next() {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('\\') => '\\',
            Some('"') => '"',
            Some('0') => '\0',
            // `\u{1F600}`, as a char literal takes it.
            Some('u') => {
                self.pos = at + 2;
                match self.unicode_escape() {
                    Ok(code) => value.push(char::from_u32(code).expect("a scalar value")),
                    Err(message) => {
                        let span = Span::new(at, self.pos);
                        let help = r#"valid escapes are \n \t \r \\ \" \0 \u{1F600}"#;
                        self.error(Diagnostic::error("E0103", message, span).with_help(help));
                    }
                }
                return;
            }
            // `\` at end of input or line: leave the break for `string` to report.
            None | Some('\n' | '\r') => {
                self.pos += 1;
                return;
            }
            Some(other) => {
                self.pos += 1 + other.len_utf8();
                let span = Span::new(at, self.pos);
                let message = format!("unknown escape sequence `\\{other}`");
                let help = r#"valid escapes are \n \t \r \\ \" \0 \u{1F600}"#;
                return self.error(Diagnostic::error("E0103", message, span).with_help(help));
            }
        };
        value.push(decoded);
        self.pos += 2;
    }

    pub(super) fn unterminated(&mut self, start: usize) {
        let span = Span::new(start, self.pos);
        let help = "strings end on the line they start; write `\\n` for a line break";
        self.error(Diagnostic::error("E0102", "unterminated string", span).with_help(help));
    }
}

#[cfg(test)]
mod tests {
    use crate::lexer::TokenKind::*;
    use crate::lexer::lex;
    use crate::lexer::test_util::{errors, kinds};

    #[test]
    fn strings_decode_escapes() {
        assert_eq!(kinds(r#""""#), [Str(String::new())]);
        assert_eq!(kinds(r#""hello\n""#), [Str("hello\n".into())]);
        assert_eq!(kinds(r#""\n\t\r\\\"\0""#), [Str("\n\t\r\\\"\0".into())]);
        assert_eq!(kinds("\"héllo 👋\""), [Str("héllo 👋".into())]);
        assert_eq!(
            kinds(r#""a\u{41}\u{1F600}\u{7}""#),
            [Str("aA😀\u{7}".into())]
        );
    }

    #[test]
    fn a_bad_unicode_escape_in_a_string_is_e0103() {
        for src in [
            r#""\u41""#,
            r#""\u{}""#,
            r#""\u{D800}""#,
            r#""\u{1234567}""#,
        ] {
            assert_eq!(errors(src)[0].0, "E0103", "{src}");
        }
    }

    #[test]
    fn a_format_template_keeps_its_braces() {
        let template = |src: &str| kinds(src)[2].clone();
        assert_eq!(
            template(r#"format("{x} {{ \t{}")"#),
            Str("{x} {{ \t{}".into())
        );
        // A method named `format` still interpolates.
        assert_eq!(kinds(r#"p.format("{x}")"#)[4], StrStart(String::new()));
        // Inside an interpolation too.
        assert!(kinds(r#""{format("{}", x)}""#).contains(&Str("{}".into())));
        assert_eq!(errors("format(\"{}"), [("E0102", "\"{}")]);
    }

    #[test]
    fn unterminated_at_end_of_input_is_e0102() {
        assert_eq!(errors("\"abc"), [("E0102", "\"abc")]);
        assert_eq!(errors("\"ab\\"), [("E0102", "\"ab\\")]);
    }

    #[test]
    fn unterminated_at_end_of_line_resumes_on_next_line() {
        let src = "\"abc\nlet x `";
        // The span stops at the line break, and `` ` `` on line 2 is still found.
        assert_eq!(errors(src), [("E0102", "\"abc"), ("E0101", "`")]);
    }

    #[test]
    fn unknown_escape_is_e0103_and_lexing_continues() {
        assert_eq!(errors(r#""a\qb\x""#), [("E0103", r"\q"), ("E0103", r"\x")]);
        assert_eq!(errors("\"\\é\""), [("E0103", "\\é")]);
        let diags = lex(r#""\q""#).unwrap_err();
        assert!(diags[0].help.is_some());
    }
}
