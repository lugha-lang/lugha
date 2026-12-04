## FEATURE: Multiline strings: `"""` text over several lines, its indentation set by the closing `"""`, with an optional language tag (`"""sql`) that editors highlight; a milestone of v18 (309)

**Status:** approved 2026-12-04. Asked for by the user (2026-12-04): multiline strings, then SQL inside them highlighted. The text-on-the-next-line rule was asked about and kept (the user, 2026-12-04).

## OBJECTIVE
Text that spans lines is written as it reads, at the code's indentation:

```lugha
fun usage(name: string): string {
    return """
        usage: {name} [options]
          -v  verbose
          -h  help
        """;
}

fun main(console: Console) {
    console.print(usage("tool"));
    let q = """sql
        SELECT name, age
        FROM users
        WHERE age > ?\
        """;
    console.println(q);
}
```

prints

```text
usage: tool [options]
  -v  verbose
  -h  help
SELECT name, age
FROM users
WHERE age > ?
```

In VS Code the inside of `"""sql` is coloured as SQL, and `{…}` still as Lugha. `"""sql … WHERE name = '{name}' …"""` with `name` a parameter is warning W0110: interpolation is how SQL injection happens.

Today a string ends on its line (E0102, "strings end on the line they start; write `\n` for a line break"), so such text is `"…\n" + "…\n"` chains or a file read with `include_str`.

## CONTEXT
- **Read first:** the spec's section 2, "String details" and "String interpolation" (and `format` templates after them), section 5's `format`; `src/lexer/string.rs`, `src/lexer/interp.rs` (`Interp`, `string_text`), `src/lexer/token.rs` (`Str`, `StrStart`, `StrMid`, `StrEnd`), `src/lexer/mod.rs`; `src/parser/format.rs`, the parser's string and interpolation expressions; `src/formatter/` (literals copied from their spans; `verify.rs`); `editors/vscode/syntaxes/lugha.tmLanguage.json` (`#string`, `#interpolation`), `editors/vscode/package.json` (`grammars`), `editors/vscode/test/grammar/`; `skill/concepts/01-values-and-types.md`.
- **Creates:** `src/lexer/text_block.rs` (the `"""` form: opening line, lines, closing line, indentation), `src/formatter/block_tests.rs`, `docs/errors/E0114.md`, `docs/errors/W0110.md`, cases in `tests/programs/text/multiline/`, a grammar case `editors/vscode/test/grammar/multiline.la`.
- **Changes:** the lexer (`string.rs`, `interp.rs`: a string knows whether it is a block, so a line break inside it is text); the interpolated string in the AST (its tag); W0110 in `src/check/input.rs`, its builder in `check/errors/templates.rs`; the language server's semantic tokens (`driver/lsp/tokens.rs`), which leave a tagged block's text to the grammar (found during the build: a string token over it hides the SQL colours); the formatter (moves a block's lines with its first line); the VS Code grammar and its `embeddedLanguages`, the extension's version (minor); `src/explain.rs`; the spec (section 2, §11's row, the change list), the skill's values page, CHANGELOG.
- **Decisions:** none open applies. Core decision 6 (symbols), "no implicit conversions" and the formatter's decision (literals copied from spans) are followed; the formatter gains one rule for blocks, below.

## REQUIREMENTS

### Must Do
**The form**
- `"""` opens a multiline string. After it, on the same line, only an optional tag, then spaces or tabs, then the line break. The text starts on the next line.
- The closing `"""` stands on its own line, with only spaces or tabs before it. That whitespace is the string's **margin**.
- Every line of text starts with the margin, byte for byte, and loses it. A line holding only spaces and tabs (or nothing) is an empty line, whatever its whitespace. Whitespace after the margin is kept, as is whitespace at a line's end.
- Each line break in the source is `\n` in the value, the one before the closing line included; a source `\r\n` is `\n` too, so a Windows checkout gives the same string. The line break after the opening line is not in the value.
- `\` at the end of a line (before its break) joins the next line: the break isn't in the value, and the next line still loses its margin. This is how text ends without `\n`.
- Escapes are those of every string (`\n \t \r \\ \" \0 \u{…}`); `"` and `""` are plain text inside; `\"""` writes three quotes. Margins are taken from the source's whitespace only: `\t` or `\u{20}` at a line's start is text, never margin.
- Interpolation works as in `"…"`: `{expr}`, `{expr:spec}`, `{{` and `}}`, nested strings. An interpolation's `{…}` stays on one line.
- A `"""` string is a string literal everywhere one goes: a value, a `match` pattern, and `format`'s template (read raw, braces kept, as `"…"` there is).
- An empty block (`"""` then `"""` on the next line) is `""`.

**The tag**
- A tag is a name: a letter, then letters, digits and `_` (`sql`, `json`, `html`, `sh`, `regex`). Any name is allowed; the compiler doesn't change the value for it.
- **VS Code:** `sql`, `json`, `html`, `css`, `js`, `xml`, `yaml`, `sh` and `md` are coloured by the grammars VS Code ships (`source.sql`, `source.json`, `text.html.basic`, `source.css`, `source.js`, `text.xml`, `source.yaml`, `source.shell`, `text.html.markdown`), with `{…}` still Lugha's and escapes still marked. Any other tag, or none, is plain string colour.
- **W0110**, for a `sql` tag only: an interpolation whose expression isn't a constant (a `const`, by name or `m.NAME`). Message: "a value interpolated into SQL text"; help: "pass it as a query parameter (`?`, `$1`) instead; text from a `const` doesn't warn". Constants pass, so a trusted fragment (a table name) is written as one.

**The formatter**
- A block's text is copied from the source, as other literals are. When the formatter moves the line where a block starts left or right, it moves every line of the block (text and closing `"""`) by the same amount; blank lines stay empty. The value doesn't change, since the margin moves with the text; `verify.rs` checks it as it checks every literal.

### Must NOT Do
- **Text on the opening line** (`"""SELECT …`), or before the closing `"""`: it would leave no line to set the margin, and make a tag and a first word look the same.
- **Raw strings** (no escapes, for regexes and Windows paths): a form of their own, for a PRP of its own.
- **Formatting or checking what's inside a tag** (`lughac fmt` laying out SQL, the checker parsing JSON): the text is the program's value, and a formatter never changes values. A tag never changes the value or the type.
- **Other warnings per tag** (`sh` interpolation, `html` escaping): SQL's injection is the common, well-known one; others can follow on request.
- **A way to silence W0110** beyond writing the fragment as a constant: Lugha has no per-line warning switch, and this PRP doesn't add one.
- **Interpolations spanning lines** inside a block: the lexer's one-line rule for `{…}` stays, so an unclosed `{` can't swallow the text after it.

## DESIGN
- **Lexer.** `"` followed by `""` starts `text_block`: it reads the tag and the opening line, then the text with a flag saying "block", so `string_text` and `Interp` treat a line break as text, not an end. A raw line break records, in the part being built, where a line starts and the whitespace that started it; escapes add text but never margin. At the closing line the margin is known: each recorded line start is checked against it (E0114) and stripped, across all the string's parts (`Str`, or `StrStart` … `StrEnd`), before the tokens are pushed. Today's `""` (an empty string) is unchanged: `""` followed by anything but `"` is still the empty string.
- **AST.** An interpolated string carries its tag and the tag's span (`ExprKind::Interp(parts, tag)`), passed by the lexer as a `TextTag` token before its `StrStart`; W0110 reads it, codegen ignores it. A plain block's tag isn't kept: nothing reads it (the formatter copies source text, the grammar reads the file).
- **A word after `"""` is a tag.** `"""first` alone on its line is the tag `first`, as a Markdown fence's word is; `"""first line` is E0114.
- **Diagnostics.**
  - **E0114** "malformed multiline string", one code with the message saying which: text after the opening `"""` that isn't a tag ("only a tag may follow `\"\"\"`"); the closing `"""` with text before it on its line ("the closing `\"\"\"` must be on its own line"); a line not starting with the margin ("this line is indented less than the closing `\"\"\"`", the span on the line's whitespace, a note on the closing line; mixed tabs and spaces say so). Lexing goes on after each.
  - An unclosed block is **E0102** at the opening `"""`, with help "a multiline string ends at a line holding only `\"\"\"`". It runs to the end of the file, since a block's line breaks are text; the lexer reports it once and stops there.
  - An interpolation's `{` not closed on its line is **E0111**, as today.
  - **W0110** above, from the checker (it needs to know which names are constants), on the interpolation's span.
  - Pages `docs/errors/E0114.md` and `W0110.md`, entries in `src/explain.rs`.
- **VS Code grammar.** A `#text-block` rule before `#string`: `begin` `"""(sql)?` … one rule per known tag, each `contentName` `meta.embedded.block.<lang>` with `patterns` `#escape`, `#interpolation`, then `source.<lang>`; `end` `^\s*"""`. `package.json`'s grammar gets `embeddedLanguages` mapping each `meta.embedded.block.<lang>` to its language id, so comment toggling and brackets follow SQL inside the block. The extension's minor version goes up.
- **Runtime, codegen, ABI:** nothing new. The value is an ordinary string constant.
- **Security:** no external input beyond the source, no `unsafe`, no dependency. W0110 is a nudge against SQL injection, not a guarantee.
- **Decisions made in discovery (mine, for review):**
  1. **`"""`, the closing line sets the margin** (Swift's and Java's rule), over a first-line or least-indented margin: the margin is visible, so nothing decides it silently.
  2. **The value ends with `\n`** (Java's text blocks), over Swift's dropping the last break: the text is lines, and every line ends; `\` at the end drops it when wanted.
  3. **Margin compared byte for byte**, so tabs and spaces never mix silently; E0114 says when they do.
  4. **`\r\n` is `\n`**: a string mustn't change with git's line-ending setting.
  5. **The tag is free-form**, the compiler checking only that it's a name: editors may know more languages than lughac lists.
  6. **W0110 on `sql` only, constants exempt** (the user's choice of a warning, 2026-12-04): constants are the escape hatch, since there is no per-line switch.
  7. **`format` templates and patterns take `"""` too**: a string literal is one wherever it goes.
  8. **Interpolations stay on one line**, as today, so recovery after a missing `}` is unchanged.
  9. **The formatter moves a block with its first line**, never re-indenting its text on its own.
  10. **One error code (E0114)** for the block's shape, with messages saying which, as E0447 does for files.

## TESTS
- [ ] **Lexer units** (`src/lexer/text_block.rs`): the OBJECTIVE's two strings; an empty block; blank lines inside (shorter than the margin, and with stray whitespace); whitespace after the margin kept; `\r\n` lines; `\` at a line's end, also on the last line; `\t` and `\u{20}` at a line's start kept as text; `"`, `""` and `\"""` inside; interpolation on several lines of one block, nested `"…"` inside it; a tag read, with its span; `""` followed by other tokens still the empty string; `format("""` … `""", x)` keeping braces.
- [ ] **Each error:** text after `"""` (E0114), text before the closing `"""` (E0114), a line indented less (E0114, also tabs against spaces), unclosed at end of file (E0102, once), `{` unclosed on its line (E0111), lexing going on after E0114.
- [ ] **Checker** (`src/check/input.rs` units): W0110 for a local, a parameter and a call inside `"""sql`; none for a `const`, `m.CONST`, `{{`, a `"""json` block or a plain `"…"`.
- [ ] **Formatter** (`src/formatter/block_tests.rs`): a block inside a block that the formatter re-indents moves whole and keeps its value; an already formatted block is unchanged; blank lines stay empty.
- [ ] **Programs** (`tests/programs/text/multiline/`): `usage.la` (the OBJECTIVE, `.stdout`), `escapes.la`, `patterns_and_format.la` (a block as a pattern and as a template), `w0110.la` (W0110 in `.stderr`, still runs), `e0114.la` (each E0114, `.stderr`).
- [ ] **Language server** (`driver/lsp/tokens.rs` units): a tagged block's text gets no string token; an untagged one does.
- [ ] **VS Code** (`editors/vscode/test/grammar/multiline.la`): a plain block, a `sql` block with an interpolation and an escape, an unknown tag; `npm test`.
- [ ] Error pages' examples checked with `lughac check` by hand; `tests/explain.rs` on CI.

## ACCEPTANCE
- [ ] The OBJECTIVE program prints the text shown, and `"""sql` text is coloured as SQL in VS Code with `{…}` coloured as Lugha.
- [ ] Every existing program lexes as before (`""` included); the `programs`, `spec` and `fmt` suites pass on CI.
- [ ] `cargo test --lib lexer check::input formatter driver::lsp` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; `npm test` in `editors/vscode` passes.
- [ ] Every `pub` item documented; spec (section 2, §11 row 309, the change list), the skill's values page, CHANGELOG, E0114's and W0110's pages updated.
