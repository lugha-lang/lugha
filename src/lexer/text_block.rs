//! Multiline strings: `"""`, an optional tag, a line break, lines of
//! text, and a line holding only `"""`. That line's indentation, the
//! margin, is taken off every line of text.
//!
//! The margin is known only at the end, so each line's leading
//! whitespace is skipped while lexing and recorded; when the block
//! closes, what each line has beyond the margin is put back into the
//! token it belongs to. Whitespace an escape writes (`\t`) is text, never
//! margin, since only the source's own whitespace is recorded.

use super::{Lexer, Token, TokenKind};
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// The multiline string being lexed. At most one at a time: a `"""`
/// inside an interpolation is refused, so blocks never nest.
#[derive(Debug)]
pub(super) struct Block {
    /// The opening `"""`.
    open: Span,
    /// `sql` in `"""sql`, with where it is.
    tag: Option<(String, Span)>,
    /// The index of the block's first token.
    first_token: usize,
    lines: Vec<Line>,
    /// The closing line's whitespace; `None` when a `"""` closed the
    /// block in the middle of a line (an error).
    margin: Option<Span>,
    /// What closes it: `"""`, and a raw block's `#`s after it.
    pub(super) close: String,
}

/// One line of a block's text.
#[derive(Debug)]
struct Line {
    /// The token holding the line, and the byte in its text where the
    /// line starts.
    token: usize,
    offset: usize,
    /// The line's leading spaces and tabs.
    ws: Span,
    /// Only whitespace: an empty line, whatever its indentation.
    blank: bool,
}

/// What [`Lexer::block_step`] did with the next character.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Nothing special to a block: lex it as any string's character.
    Plain,
    /// Taken as text.
    Consumed,
    /// The block ended; the closing `"""` is consumed.
    Closed,
}

impl Lexer<'_> {
    /// Lexes a multiline string starting at `start`, its `"""` at
    /// `quotes`; `raw` is a raw block's count of `#`.
    pub(super) fn text_block(&mut self, start: usize, quotes: usize, raw: Option<usize>) {
        self.pos = quotes + 3;
        if !self.interp.is_empty() {
            let help = "an interpolation stays on one line; build the text in a `let` first";
            let message = "a multiline string can't go inside an interpolation";
            let span = Span::new(start, self.pos);
            self.error(Diagnostic::error("E0114", message, span).with_help(help));
            return self.string_text(start, start, true, false);
        }
        let template = raw.is_none() && self.after_format();
        let tag_start = self.pos;
        if self.byte_at(0).is_some_and(|b| b.is_ascii_alphabetic()) {
            self.skip_while(super::is_ident_byte);
        }
        let tag = (self.pos > tag_start).then(|| {
            let span = Span::new(tag_start, self.pos);
            (self.src[tag_start..self.pos].to_string(), span)
        });
        self.skip_while(|b| b == b' ' || b == b'\t');
        if self.line_break().is_none() && self.byte_at(0).is_some() {
            let rest = self.pos;
            let end = self.src[rest..]
                .find('\n')
                .map_or(self.src.len(), |i| rest + i);
            let end = if self.src[..end].ends_with('\r') {
                end - 1
            } else {
                end
            };
            let message = "only a tag may follow `\"\"\"` on its line";
            let help = "start the text on the next line; a tag is a name, such as `sql`";
            let span = Span::new(rest, end.max(rest + 1));
            self.error(Diagnostic::error("E0114", message, span).with_help(help));
            self.pos = end;
        }
        self.block = Some(Block {
            open: Span::new(start, quotes + 3),
            tag,
            first_token: self.tokens.len(),
            lines: Vec::new(),
            margin: None,
            close: format!("\"\"\"{}", "#".repeat(raw.unwrap_or(0))),
        });
        // The opening line's break is not part of the text.
        let Some(n) = self.line_break() else {
            return self.block_unclosed();
        };
        self.pos += n;
        if self.line_start(0) {
            self.push(TokenKind::Str(String::new()), start);
            return self.finish_block();
        }
        if raw.is_some() {
            self.raw_lines(start);
        } else if template {
            self.template(start, true);
        } else {
            self.string_text(start, start, true, true);
        }
    }

    /// The length of the line break at `pos`, if there is one.
    pub(super) fn line_break(&self) -> Option<usize> {
        match (self.byte_at(0), self.byte_at(1)) {
            (Some(b'\n'), _) => Some(1),
            (Some(b'\r'), Some(b'\n')) => Some(2),
            _ => None,
        }
    }

    /// Handles what is special inside a block at `pos`: a line break (a
    /// `\n` in `value`), `\` before one (joining the lines), and quotes.
    pub(super) fn block_step(&mut self, value: &mut String) -> Step {
        if let Some(n) = self.line_break() {
            value.push('\n');
            self.pos += n;
            return self.after_break(value.len());
        }
        if self.byte_at(0) == Some(b'\\') {
            let n = match (self.byte_at(1), self.byte_at(2)) {
                (Some(b'\n'), _) => 1,
                (Some(b'\r'), Some(b'\n')) => 2,
                _ => return Step::Plain,
            };
            self.pos += 1 + n;
            return self.after_break(value.len());
        }
        if self.src[self.pos..].starts_with("\"\"\"") {
            let span = Span::new(self.pos, self.pos + 3);
            let help =
                "put the closing `\"\"\"` on a line of its own: its indentation is the margin";
            let message = "the closing `\"\"\"` must be on its own line";
            self.error(Diagnostic::error("E0114", message, span).with_help(help));
            self.pos += 3;
            return Step::Closed;
        }
        if self.byte_at(0) == Some(b'"') {
            value.push('"');
            self.pos += 1;
            return Step::Consumed;
        }
        Step::Plain
    }

    pub(super) fn after_break(&mut self, offset: usize) -> Step {
        if self.line_start(offset) {
            Step::Closed
        } else {
            Step::Consumed
        }
    }

    /// At the start of a line of the block: skips and records its
    /// indentation, the line starting at byte `offset` of the text being
    /// built. True if it is the closing line, whose `"""` is consumed.
    fn line_start(&mut self, offset: usize) -> bool {
        let ws_start = self.pos;
        self.skip_while(|b| b == b' ' || b == b'\t');
        let ws = Span::new(ws_start, self.pos);
        let close = self.block.as_ref().map_or(3, |b| b.close.len());
        let closing = self
            .block
            .as_ref()
            .is_some_and(|b| self.src[self.pos..].starts_with(&b.close));
        let blank = self.byte_at(0).is_none() || self.line_break().is_some();
        // The part being built is the next token pushed: none comes
        // between a line's start and the end of its part.
        let token = self.tokens.len();
        let Some(block) = self.block.as_mut() else {
            return false;
        };
        if closing {
            block.margin = Some(ws);
            self.pos += close;
            return true;
        }
        block.lines.push(Line {
            token,
            offset,
            ws,
            blank,
        });
        false
    }

    /// The input ends inside a block.
    pub(super) fn block_unclosed(&mut self) {
        if let Some(block) = self.block.take() {
            let help = "a multiline string ends at a line holding only `\"\"\"`";
            let d = Diagnostic::error("E0102", "unterminated multiline string", block.open)
                .with_primary_label("this string is never closed")
                .with_help(help);
            self.error(d);
        }
    }

    /// The block's last token is pushed: takes the margin off its lines,
    /// and puts its tag before an interpolated block's first part.
    pub(super) fn finish_block(&mut self) {
        let Some(block) = self.block.take() else {
            return;
        };
        // A copy of the reference, so slices of it don't borrow `self`.
        let src = self.src;
        let margin = match block.margin {
            Some(span) => &src[span.start..span.end],
            None => common_indent(src, &block.lines),
        };
        let mut errors = Vec::new();
        for line in block.lines.iter().rev().filter(|l| !l.blank) {
            let ws = &src[line.ws.start..line.ws.end];
            let Some(extra) = ws.strip_prefix(margin) else {
                errors.push(self.bad_margin(line, ws, margin, block.margin));
                continue;
            };
            // Only after an earlier error can the token be missing or
            // another kind; the tokens are thrown away then.
            if let Some(Token {
                kind:
                    TokenKind::Str(text)
                    | TokenKind::StrStart(text)
                    | TokenKind::StrMid(text)
                    | TokenKind::StrEnd(text),
                ..
            }) = self.tokens.get_mut(line.token)
                && line.offset <= text.len()
            {
                text.insert_str(line.offset, extra);
            }
        }
        for d in errors.into_iter().rev() {
            self.error(d);
        }
        if let Some((name, span)) = block.tag
            && matches!(
                self.tokens.get(block.first_token).map(|t| &t.kind),
                Some(TokenKind::StrStart(_))
            )
        {
            let tag = Token {
                kind: TokenKind::TextTag(name),
                span,
            };
            self.tokens.insert(block.first_token, tag);
        }
    }

    fn bad_margin(&self, line: &Line, ws: &str, margin: &str, closing: Option<Span>) -> Diagnostic {
        let span = if ws.is_empty() {
            let c = self.src[line.ws.end..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            Span::new(line.ws.end, line.ws.end + c)
        } else {
            line.ws
        };
        let message = if ws.len() >= margin.len() {
            "this line's indentation mixes tabs and spaces unlike the closing `\"\"\"`'s"
        } else {
            "this line is indented less than the closing `\"\"\"`"
        };
        let mut d = Diagnostic::error("E0114", message, span)
            .with_help("start every line with the closing `\"\"\"`'s indentation, or more");
        if let Some(c) = closing {
            let at = Span::new(c.end, c.end + 3);
            d = d.with_label(at, "this line's indentation is the margin");
        }
        d
    }
}

/// The whitespace every line of text starts with: the margin of a block
/// whose closing `"""` was misplaced, so no line is wrong too.
fn common_indent<'s>(src: &'s str, lines: &[Line]) -> &'s str {
    let mut common: Option<&str> = None;
    for line in lines.iter().filter(|l| !l.blank) {
        let ws = &src[line.ws.start..line.ws.end];
        common = Some(match common {
            None => ws,
            Some(c) => {
                let n = c
                    .bytes()
                    .zip(ws.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                &c[..n]
            }
        });
    }
    common.unwrap_or("")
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
    fn the_closing_line_sets_the_margin() {
        let src = "\"\"\"\n        usage: tool\n          -v  verbose\n        \"\"\"";
        assert_eq!(one(src), "usage: tool\n  -v  verbose\n");
        assert_eq!(one("\"\"\"\n  a\n    b\n\"\"\""), "  a\n    b\n");
    }

    #[test]
    fn an_empty_block_is_the_empty_string() {
        assert_eq!(one("\"\"\"\n    \"\"\""), "");
        assert_eq!(one("\"\"\"\n\n  \"\"\""), "\n");
    }

    #[test]
    fn whitespace_only_lines_are_empty() {
        let src = "\"\"\"\n    a\n\n  \n          \n    b\n    \"\"\"";
        assert_eq!(one(src), "a\n\n\n\nb\n");
    }

    #[test]
    fn whitespace_after_the_margin_and_at_a_lines_end_is_kept() {
        assert_eq!(one("\"\"\"\n  \t a  \n  \"\"\""), "\t a  \n");
    }

    #[test]
    fn crlf_lines_are_newlines() {
        assert_eq!(one("\"\"\"\r\n  a\r\n  b\r\n  \"\"\""), "a\nb\n");
    }

    #[test]
    fn a_backslash_at_a_lines_end_joins_the_next_line() {
        assert_eq!(one("\"\"\"\n  a \\\n  b\\\n  \"\"\""), "a b");
        assert_eq!(one("\"\"\"\r\n  a\\\r\n  b\r\n  \"\"\""), "ab\n");
    }

    #[test]
    fn escapes_are_text_never_margin() {
        assert_eq!(one("\"\"\"\n  \\ta\n  \\u{20}b\n  \"\"\""), "\ta\n b\n");
    }

    #[test]
    fn quotes_inside_are_text() {
        let src = "\"\"\"\n  say \"hi\" and \"\" or \\\"\"\"\n  \"\"\"";
        assert_eq!(one(src), "say \"hi\" and \"\" or \"\"\"\n");
    }

    #[test]
    fn interpolation_works_across_lines() {
        let src = "\"\"\"\n    a {x}\n      b {f(\"s\")} c\n    \"\"\"";
        assert_eq!(
            kinds(src),
            [
                StrStart("a ".into()),
                Ident("x".into()),
                StrMid("\n  b ".into()),
                Ident("f".into()),
                LParen,
                Str("s".into()),
                RParen,
                StrEnd(" c\n".into()),
            ]
        );
    }

    #[test]
    fn a_tag_goes_before_an_interpolated_block_only() {
        assert_eq!(one("\"\"\"sql  \n  SELECT 1\n  \"\"\""), "SELECT 1\n");
        assert_eq!(
            kinds("\"\"\"sql\n  WHERE a = {x}\n  \"\"\""),
            [
                TextTag("sql".into()),
                StrStart("WHERE a = ".into()),
                Ident("x".into()),
                StrEnd("\n".into()),
            ]
        );
        let (tokens, _) = crate::lexer::lex("\"\"\"sql\n {x}\n \"\"\"").unwrap();
        assert_eq!((tokens[0].span.start, tokens[0].span.end), (3, 6));
    }

    #[test]
    fn two_quotes_are_still_the_empty_string() {
        assert_eq!(
            kinds("\"\" + x"),
            [Str(String::new()), Plus, Ident("x".into())]
        );
    }

    #[test]
    fn a_format_template_keeps_its_braces() {
        assert_eq!(
            kinds("format(\"\"\"\n  {} and {{x}}\n  \"\"\", 1)")[2],
            Str("{} and {{x}}\n".into())
        );
    }

    #[test]
    fn the_spans_cover_the_whole_block() {
        let src = "let s = \"\"\"\n  a\n  \"\"\";";
        let (tokens, _) = crate::lexer::lex(src).unwrap();
        let t = &tokens[3];
        assert_eq!(&src[t.span.start..t.span.end], "\"\"\"\n  a\n  \"\"\"");
        assert_eq!(tokens[4].kind, Semi);
    }

    #[test]
    fn mistakes_are_e0114() {
        assert_eq!(errors("\"\"\" text\n  a\n  \"\"\""), [("E0114", "text")]);
        assert_eq!(errors("\"\"\"\n  a\n  b\"\"\""), [("E0114", "\"\"\"")]);
        assert_eq!(
            errors("\"\"\"\n    a\n  b\n c\n    \"\"\""),
            [("E0114", "  "), ("E0114", " ")]
        );
        assert_eq!(errors("\"\"\"\nb\n  \"\"\""), [("E0114", "b")]);
        assert_eq!(errors("\"\"\"\n\t  a\n  \t\"\"\""), [("E0114", "\t  ")]);
        assert_eq!(errors("\"{\"\"\""), [("E0114", "\"\"\""), ("E0111", "{")]);
    }

    #[test]
    fn lexing_goes_on_after_an_error() {
        let codes: Vec<_> = errors("\"\"\"\n    a\n  b\n    \"\"\";\nlet x = `;")
            .into_iter()
            .map(|(c, _)| c)
            .collect();
        assert_eq!(codes, ["E0114", "E0101"]);
    }

    #[test]
    fn an_unclosed_block_is_e0102_once() {
        assert_eq!(errors("\"\"\"\n  a\n  b"), [("E0102", "\"\"\"")]);
        assert_eq!(errors("\"\"\""), [("E0102", "\"\"\"")]);
    }

    #[test]
    fn an_interpolation_closes_on_its_line() {
        assert_eq!(errors("\"\"\"\n  a {x\n  b\n  \"\"\";"), [("E0111", "{")]);
        assert_eq!(
            errors("\"\"\"\n  a {f(\"s)\n  b\n  \"\"\";"),
            [("E0111", "{")]
        );
    }
}
