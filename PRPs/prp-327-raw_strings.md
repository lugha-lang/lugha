## FEATURE: Raw strings: `r"…"`, `r"""…"""` and their `#` forms, text taken exactly as written, with no escapes and no interpolation; a milestone of v18 (311)

**Status:** approved 2026-12-04. Asked for by the user (2026-12-04), after multiline strings (PRP-325) and streamed HTTP (PRP-326) showed the cost of braces: JSON for a model API is written `{{"model": …}}` today.

## OBJECTIVE
Text full of braces or backslashes is written as it reads:

```lugha
fun main(console: Console) {
    let body = r"""json
        {"model": "a-model", "messages": [{"role": "user", "content": "Hi"}]}
        """;
    console.print(body);
    console.println(r"C:\Users\ann\notes.txt");
    console.println(r"\d+\.\d+ and {not an interpolation}");
    console.println(r#"she said "hi" \o/"#);
    console.println(format(r"{} matched \w+", 3));
}
```

prints

```text
{"model": "a-model", "messages": [{"role": "user", "content": "Hi"}]}
C:\Users\ann\notes.txt
\d+\.\d+ and {not an interpolation}
she said "hi" \o/
3 matched \w+
```

Today each `{` must be `{{`, each `\` must be `\\`, and the JSON line above is `{{"model": "a-model", "messages": [{{"role": "user", "content": "Hi"}}]}}`.

## CONTEXT
- **Read first:** the spec's section 2, "String details", "String interpolation", "Multiline strings" and "Tags", and `format` templates (section 5); `src/lexer/string.rs`, `src/lexer/text_block.rs` (`Block`, margins, `finish_block`), `src/lexer/mod.rs` (`identifier`); `src/formatter/leaves.rs` (`literal`); `src/driver/lsp/tokens.rs` (`is_tagged`); `editors/vscode/syntaxes/lugha.tmLanguage.json` (`#text-block`, `#format-block`, `#string`); PRP-325.
- **Creates:** `src/lexer/raw.rs` (the one-line forms and the opening of the multiline ones); cases in `tests/programs/text/raw/`; `editors/vscode/test/grammar/raw.la`.
- **Changes:** the lexer (`identifier` hands `r"` and `r#…"` to `raw.rs`; `text_block.rs` gains a raw mode: no escapes, no interpolation, no `\` joining, closed by `"""` and its hashes); the formatter's `literal` (a raw block moves as a block does); the language server's `is_tagged` (`r"""sql` too); the VS Code grammar and the extension's minor version; the spec (section 2, §11 row 311, the change list), E0102's and E0114's pages (raw forms named), the skill's values page, CHANGELOG.
- **Decisions:** none open. PRP-325's rules for blocks (margin, tags, `\r\n`) are reused unchanged; core decision 6 doesn't apply (no new symbols).

## REQUIREMENTS

### Must Do
**The forms**
- `r"…"`: one line. Every character between the quotes is the text: `\` is a backslash, `{` and `}` are braces. It ends at the first `"`.
- `r#"…"#`, `r##"…"##`, …: the same, ending at the first `"` followed by as many `#` as opened it, so the text may hold `"` (and `"#` with two). Up to 255 `#`.
- `r"""…"""` and `r#"""…"""#`: multiline, by PRP-325's rules: an optional tag on the opening line, the text from the next line, the closing line's indentation is the margin (E0114 for a line indented less), whitespace-only lines are empty, `\r\n` is `\n`, the value ends with `\n`. Inside, nothing is special: `\` and `{` are text, and `\` at a line's end stays a backslash (no joining). The closing line is whitespace, `"""`, and as many `#` as opened it, so `r#"""` text may hold a line that is only `"""`.
- `r` is a prefix only when it is a whole word directly followed by `"` or by `#`s and a `"`: `r"x"` is a raw string, `r "x"` is the name `r` and a string, `bar"x"` is the name `bar` and a string (all as today). A variable named `r` still works.
- A raw string is a string literal wherever one goes: a value, a `match` pattern, `include_str`'s and `include_bytes`' argument, and `format`'s template, whose `{}` and `{:spec}` are still holes (a template's braces are never interpolations; raw only means no escapes).
- A raw string is never interpolated, so its tag (`r"""sql`) is for editors only, and W0110 never applies to it.

**Errors**
- An unclosed `r"…"` (a line break or the end of the input before its `"`) is E0102, as a plain string, with the help naming its closing: "a raw string ends at `\"#`; it can't hold a line break: use `r\"\"\"` for several lines".
- An unclosed raw block is E0102 at its opening, as a block.
- More than 255 `#` is E0114 ("at most 255 `#` around a raw string").
- A raw block's margin, opening-line and closing-line errors are E0114, as a block's; inside an interpolation, `r"""` is E0114, as `"""` is.

**Editors and tools**
- **VS Code:** raw strings coloured as strings, with no escapes or interpolations marked inside; a tagged raw block coloured as its language (the nine of PRP-325), with nothing of Lugha's inside.
- **Language server:** a tagged raw block is left to the grammar, as a tagged block is.
- **Formatter:** a raw block moves with the line it starts on, as a block does; raw one-line strings are copied as written.

### Must NOT Do
- **Interpolating into a raw string** (`r"…{x}…"` as a value, or `f`-strings with another syntax): a raw string is the form where nothing is special; values go in by `+` or a `format` template.
- **`\` joining lines in a raw block**: a backslash at a line's end is common in raw text (shell, LaTeX, C macros); a raw block always ends with `\n`.
- **Byte strings** (`b"…"`), **C strings** (`c"…"`) or other prefixes: their own PRPs, if ever.
- **Changing `"…"` or `"""…"""`**: everything existing lexes as before.

## DESIGN
- **Lexer.** `identifier` lexes the word; when it is exactly `r` and the next bytes are `#`* then `"`, it calls `raw(start)` instead of pushing `Ident("r")`. `raw` counts the `#`s (E0114 past 255), then: `"""` starts `text_block` in raw mode with the count; else it reads to the first `"` followed by the count of `#`, giving one `Str` token whose span is the whole literal, or E0102 at a line break or the end. `text_block`'s raw mode skips `block_step`'s escape and continuation handling and `string_text`'s interpolation: one loop over lines, the closing line being `"""` plus the count of `#`. Margins, tags, `\r\n` and errors are the block's own code.
- **The `format` template.** After `format(`, a raw string's text is the template as written; the template's own reader finds the holes, so nothing changes there.
- **Formatter.** `literal` treats a span starting `r"""` or `r#…"""` as a block (its first line, then its lines moving together).
- **Language server.** `is_tagged` skips an `r` and `#`s before `"""`.
- **VS Code.** `#raw-block` (one rule per known tag, `contentName` `meta.embedded.block.<lang>`, patterns only the embedded grammar; then an untagged one) and `#raw-string` (`r(#*)"` … `"\1`, back-referenced) before `#text-block` and `#string`; `#format-block` and `#format-template` accept an `r` and `#`s before the quotes.
- **Diagnostics:** no new code; E0102 and E0114 gain raw forms, and their pages an example each.
- **Security:** none: the lexer reads the source; no runtime, codegen or dependency change.
- **Decisions made in discovery (mine, for review):**
  1. **`r` prefix and `#` delimiters** (Rust's spelling, Python's `r`): familiar, and `#` lets any text be held; Lugha has no other use for `r"`, which is a syntax error today.
  2. **Nothing special inside, braces included**: the point is text taken exactly; a raw form with interpolation would need a second escape for braces and give back the problem.
  3. **Raw blocks reuse PRP-325's margin and tag rules**: one way for multiline text to look; only what's inside differs.
  4. **No `\` joining in raw blocks**: a raw backslash is a backslash, everywhere.
  5. **Up to 255 `#`**, as Rust: enough for any text, and a bound on what the lexer counts.
  6. **`format(r"…")` allowed, holes still holes**: a template's braces were never interpolations, so raw changes only escapes there.
  7. **No new error code**: E0102 (unclosed) and E0114 (malformed block) already mean these mistakes.

## TESTS
- [ ] **Lexer units** (`src/lexer/raw.rs`): `r"a\nb{x}"` is the five-plus characters as written; `r#"say "hi""#`; `r##"a "# b"##`; `r""`; `r#""#`; `r` as a name before `=`, `(`, ` "x"`; `bar"x"` unchanged; `r"""` blocks: margin, tag, `\` kept at a line's end, `{` kept, `\r\n` lines, `r#"""` holding a `"""` line, an empty raw block; `format(r"{} \d", 1)` keeping holes; spans covering the whole literal.
- [ ] **Errors:** `r"abc` then a line break (E0102, its help), `r#"abc"` never closed by `"#` (E0102), 256 `#` (E0114), a raw block's line indented less (E0114), text after `r"""` that isn't a tag (E0114), `r"""` inside an interpolation (E0114), an unclosed raw block (E0102 once).
- [ ] **Formatter** (`src/formatter/block_tests.rs`): a raw block re-indented with its line, its value unchanged; idempotent.
- [ ] **Language server** (`driver/lsp/tokens.rs`): a tagged raw block gets no string token; an untagged one does.
- [ ] **Programs** (`tests/programs/text/raw/`): `raw.la` (the OBJECTIVE), `patterns.la` (a raw string as a `match` pattern, `include_str(r"data.txt")`), `e0102.la`, `e0114.la` (`.stderr`).
- [ ] **VS Code** (`editors/vscode/test/grammar/raw.la`): `r"…"` with `\` and `{` not marked, `r#"…"#` holding `"`, a `r"""sql` block, `format(r"{}")` holes; `npm test`.

## ACCEPTANCE
- [ ] The OBJECTIVE program prints the text shown; every existing program lexes as before (the `programs`, `spec`, `fmt` and `skill` suites pass on CI).
- [ ] `cargo test --lib lexer formatter driver::lsp` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; `npm test` in `editors/vscode` passes.
- [ ] Every `pub` item documented; spec (section 2, §11 row 311, the change list), E0102's and E0114's pages, the skill's values page and CHANGELOG updated.
