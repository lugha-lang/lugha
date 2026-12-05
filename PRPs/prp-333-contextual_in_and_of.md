## FEATURE: `in` and `of` are words only in a `for` header, names everywhere else; a milestone of v18 (317)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review from a project written in Lugha: "`of` is a keyword, so neither `Authority.of` nor a parameter named `of` works."

## OBJECTIVE
The natural name is allowed, and loops read as before:

```lugha
struct Authority { name: string }

impl Authority {
    fun of(name: string): Authority = Authority { name: name };
}

fun main(console: Console) {
    let of = Authority.of("registry");
    let in = [1, 2, 3];
    for x of in {
        console.println("{of.name} {x}");
    }
    for i in 0..2 {
        console.println(i);
    }
}
```

prints `registry 1`, `registry 2`, `registry 3`, `0`, `1`. Today `fun of` is E0201 ("expected function name, found `of`"), and so are `let of` and `let in`.

## CONTEXT
- **Read first:** the spec's "Identifiers" (the list of words with a meaning in one place only) and "Keywords" (section 2), the `for_stmt` grammar rule; `src/lexer/token.rs` (`keyword`, `TokenKind::In`/`Of`), `src/parser/stmt.rs` (`for_stmt`), `src/parser/tuples.rs` (`header_paren`, `loop_var`), `src/parser/describe.rs`; `src/driver/lsp/tokens.rs` (how `direct`, `spawned`, `scope` and kin are coloured as keywords in their place only); `editors/vscode/syntaxes/lugha.tmLanguage.json`.
- **Creates:** cases in `tests/programs/basics/contextual_words/`; `editors/vscode/test/grammar/for_words.la`.
- **Changes:** the lexer's keyword table (two fewer), the `for` parser, the language server's token colouring, the VS Code grammar (extension 0.43.0), the spec (both lists, the grammar's comment, §11 row 317, the change list), CHANGELOG.
- **Decisions:** none open. It follows the existing rule for words with one meaning in one place (`scope`, `after`, `default`, `with`, `derive`).

## REQUIREMENTS

### Must Do
- **`in` and `of` lex as names.** Anywhere a name goes, they are names: functions and methods (`Authority.of`), locals, parameters, fields, variants and module items.
- **In a `for` header**, right after the loop variable (a name, a tuple pattern or a struct pattern), the name `in` begins a range and `of` (then `of mut`) a collection, exactly as today, with and without the header's parentheses: `for x of xs`, `for (i, w) of pairs`, `for (x in 0..n)`, `for Point { x, y } of points`.
- **`for of of ofs`** and `for in in 0..n` work: the first word is the variable, the second the loop's word.
- **The errors stay:** `for x xs { }` is still E0201 "expected `in` or `of`", and the range help (`for x in xs`) still applies.
- **Colouring:** the language server marks `in` and `of` as keywords only in that place, as it does `direct` and `scope`; the VS Code grammar colours them only inside a `for` header.

### Must NOT Do
- **Other keywords** (`match`, `loop`, `select`, `actor`, `defer`, …): each starts a statement or item where a name could also stand; a change for them is its own PRP.
- **A warning** for a name like `of`: it is the point of the change.

## DESIGN
- **Lexer:** `"in"` and `"of"` leave `keyword`; `TokenKind::In` and `TokenKind::Of` go away.
- **Parser:** after `loop_var`, `for_stmt` reads `Ident("in")` or `Ident("of")` (a helper `at_word(word)`, beside `at`); `header_paren` looks for `(` name, then a name `in` or `of`. A pattern can't be followed by a name, so the header is never ambiguous.
- **Language server:** in `tokens.rs`, an `Ident` `in` or `of` is a keyword when the tokens before it are a `for`'s loop variable: the previous token is not `for` or `(` right after `for` (those make it the variable), and walking back reaches `for` before any `{`, `}` or `;`.
- **VS Code grammar:** `in` and `of` leave the keyword pattern; a `for` header rule (from `for` to its `{`) colours `\b(in|of)\b` there. The extension's version goes to 0.43.0.
- **Diagnostics:** none new.
- **Breaking:** none: every program that compiled still does, with the same meaning; these names were E0201 before.
- **Security:** none.
- **Decisions made in discovery (mine, for review):**
  1. **`in` too, not only `of`:** they share the one place they mean something, and `in` is as natural a name (an input, as `in` and `out`); one rule for both.
  2. **Contextual, as the existing list does:** the spec already names a dozen words that are names everywhere but one place; `in` and `of` join it.
  3. **Completion still offers them** as keywords after `for x `: they are what a writer types there.

## TESTS
- [ ] **Lexer** (`src/lexer/`): `in` and `of` lex as `Ident`.
- [ ] **Parser** (`src/parser/stmt.rs`): every `for` form above parses to the same tree as before; `for of of ofs` and `for in in 0..n`; `fun of`, `let in`, `x.of(1)` parse; `for x xs {}` is E0201 "expected `in` or `of`".
- [ ] **Programs** (`tests/programs/basics/contextual_words/`): `names.la` (the OBJECTIVE); `loops.la` (every `for` header form, with parentheses, patterns, `of mut`, labels, and `for of of ofs`).
- [ ] **Language server** (`src/driver/lsp/tokens.rs`): `of` in `for x of xs` is a keyword, `of` in `Authority.of(…)` and `let of` is not.
- [ ] **VS Code grammar** (`editors/vscode/test/grammar/for_words.la`): `of` keyword in a `for` header, not in `Authority.of`.

## ACCEPTANCE
- [ ] The OBJECTIVE program prints what it shows; existing programs unchanged (CI's suites).
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the touched unit tests, the new cases and the extension's tests pass.
- [ ] Spec (section 2's lists, the `for_stmt` comment, §11 row 317, the change list) and CHANGELOG updated.

## BUILT
- **Completion doesn't offer `in` and `of`** (decision 3 reversed): its keyword list is, by its own test, exactly the lexer's keywords, and no other contextual word (`scope`, `after`) is offered either.
- **Finding the loop's word** for colouring is its own file, `src/driver/lsp/for_words.rs` (`tokens.rs` was at 455 lines): the first `in` or `of` after `for` not following `(`, `,`, `{`, `:`, `.`, `mut` or `for`.
- **The VS Code grammar** colours `in`/`of` after `for` and a name (`for x of`, `for (x in`, `for mut x of`) or after a pattern's closing `)` or `}`.
- **Program cases** in `tests/programs/basics/contextual_words/`: `names.la` (the OBJECTIVE), `loops.la` (every header form, `for of of ofs`, labels, `of mut`).
