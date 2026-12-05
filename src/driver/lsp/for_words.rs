//! `in` and `of` are names everywhere but a `for` header, where the one
//! after the loop variable is the loop's word: which tokens those are.

use std::collections::HashSet;

use crate::lexer::{Token, TokenKind};

/// The positions in `tokens` of each `for` header's `in` or `of`: the first
/// of them after the `for` that doesn't follow a token making it a binding
/// or a member (`(`, `,`, `{`, `:`, `.`, `mut`, the `for` itself), so
/// `for (of, x) of xs` and `for of of ofs` find the last.
pub(super) fn for_words(tokens: &[Token]) -> HashSet<usize> {
    let mut found = HashSet::new();
    for (f, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::For {
            continue;
        }
        for i in f + 1..tokens.len() {
            match &tokens[i].kind {
                TokenKind::Semi | TokenKind::Eof => break,
                TokenKind::Ident(w) if w == "in" || w == "of" => {
                    let binding = matches!(
                        tokens[i - 1].kind,
                        TokenKind::LParen
                            | TokenKind::Comma
                            | TokenKind::LBrace
                            | TokenKind::Colon
                            | TokenKind::Dot
                            | TokenKind::Mut
                            | TokenKind::For
                    );
                    if !binding {
                        found.insert(i);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::for_words;
    use crate::lexer::lex;

    fn words(src: &str) -> Vec<String> {
        let (tokens, _) = lex(src).expect("lexes");
        let mut at: Vec<usize> = for_words(&tokens).into_iter().collect();
        at.sort_unstable();
        at.iter()
            .map(|&i| {
                src[tokens[i].span.start..tokens[i].span.end].to_string()
                    + &format!("@{}", tokens[i].span.start)
            })
            .collect()
    }

    #[test]
    fn the_word_after_the_loop_variable_is_found() {
        assert_eq!(words("for x of xs { }"), ["of@6"]);
        assert_eq!(words("for of of ofs { }"), ["of@7"]);
        assert_eq!(words("for (in, of) of xs { }"), ["of@13"]);
        assert_eq!(words("for (x in 0..n) { }"), ["in@7"]);
        assert_eq!(words("for P { x, of } of ps { }"), ["of@16"]);
        assert_eq!(words("for x of mut xs { }"), ["of@6"]);
        assert!(words("let of = a.of(1); let in = 2;").is_empty());
    }
}
