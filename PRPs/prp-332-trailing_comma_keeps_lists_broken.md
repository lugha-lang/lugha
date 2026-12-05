## FEATURE: A trailing comma keeps a list one element per line in `lughac fmt`; a milestone of v18 (316)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review from a project written in Lugha: the formatter joins lists the writer broke on purpose, because they fit in 100 columns.

## OBJECTIVE
The writer decides when a short list stays broken, with a comma the source keeps:

```lugha
fun main(console: Console) {
    let t = total(1, 2, 3);
    let origin = Point {
        x: 0,
        y: 0,
    };
    let steps = [
        "fetch",
        "build",
        "test",
    ];
    console.println("{t} {origin.x} {steps.len}");
}
```

`lughac fmt` leaves this file as it is. Today it joins the last two into `Point { x: 0, y: 0 }` and `["fetch", "build", "test"]`. Taking the comma after `y: 0` away and formatting again joins that one.

## CONTEXT
- **Read first:** the spec's style paragraph under `lughac fmt` ("a call, array, tuple, struct literal, parameter list or `import { … }` stays on one line when it fits in 100 characters, else breaks one element per line with a trailing comma …"); `src/formatter/doc.rs` (`list`, `spaced`, `call_args`, `separated`, `force_broken`), `src/formatter/exprs.rs` (calls, arrays, tuples, `format`, `a[x, y]`, struct literals, closures' parameters), `src/formatter/leaves.rs` (`params`), `src/formatter/items.rs` (`import { … }`), `src/formatter/mod.rs` (`Printer.src`); `tests/fmt_corpus.rs` (every program formats, verifies and is idempotent).
- **Creates:** `src/formatter/commas.rs` (finding the comma in the source); `src/formatter/arms.rs` (the split below); `src/formatter/comma_tests.rs`.
- **Changes:** the formatter's list callers; the spec's style paragraph, §11 row 316 and the change list; the skill's tooling page; CHANGELOG.
- **Decisions:** none open.

## REQUIREMENTS

### Must Do
- **A comma after the last element keeps the list broken**, one element per line, even when it would fit on one line. This covers every list the formatter breaks: call arguments (and `format`'s), arrays, tuples, `a[x, y]`'s indexes, struct literals (fields, map entries, set items, `..base`), function and closure parameters, and `import m { … }`.
- **No comma after the last element: as today.** One line when it fits, else broken (writing the comma, as now).
- **"After the last element"** means the source's next token after the last element is `,`, with comments and white space between them allowed: `f(\n a,\n b, // last\n)` keeps its comma.
- **A broken list doesn't hug:** `column(\n [1, 2],\n)` stays one argument per line; hugging (`column([` … `])`) stays for a list without the comma.
- **Idempotent:** the formatter's own broken lists carry the comma, so formatting twice gives the same text, as `tests/fmt_corpus.rs` checks.

### Must NOT Do
- **Remembering line breaks without a comma** (gofmt's way): a break the source shows nowhere would be a mode nothing in the syntax names.
- **Chains** (`a.b().c()`) and operators (`&&`, `+`): no comma marks them; they stay width-based. Their own PRP if wanted.
- **Patterns, types and generic arguments:** the formatter prints them as one string and never breaks them today; unchanged.
- **Removing a trailing comma the formatter wrote:** a list broken for width keeps its comma after it is shortened, so it stays broken until the writer takes the comma away (Black's behaviour; see decision 2).

## DESIGN
- **Finding the comma.** `Printer::comma_after(end)` (`commas.rs`) reads `self.src` from the last element's end, skipping white space, `//` and `/* */` comments, and answers whether the next character is `,`. Each list's caller passes its last element's span end; a parameter's end is its type's.
- **Printing.** `list`, `spaced` and `call_args` take a `kept: bool`; when set, the list's group prints broken (`Doc::Broken`, as `force_broken` already builds for the hugged argument), and `call_args` doesn't offer the hug. A last element spanning lines (`f(a, fun(x) {` … `})`) still hugs when no comma follows it, as today; with the comma it goes on its own line.
- **Split (files at 500 lines).** `exprs.rs` is 502 lines today: `matching`, `arm`, `selecting` and `select_arm` (about 80 lines) move to `arms.rs`. `items.rs` (495) gets only the `import` change, kept within the limit by passing the flag in one line; the new tests go in `comma_tests.rs`, not `tests.rs` (480).
- **Diagnostics:** none.
- **Breaking:** files already formatted don't change: every list the formatter broke already ends in a comma and stays broken; every one it joined has none. A hand-written trailing comma inside a one-line list, `f(a, b,)`, now breaks the list (none exists in the repository's `.la` files). Listed under Breaking.
- **Security:** none: the formatter reads only the file it formats.
- **Decisions made in discovery (mine, for review):**
  1. **The comma, not the line breaks, carries the choice** (Black's "magic trailing comma", Prettier's and Dart's earlier style): explicit in the source, so the output never depends on how the file looked before.
  2. **Black's stickiness accepted:** a list the formatter broke for width keeps its comma and stays broken when it shrinks. The alternative, printing no comma when breaking for width, would make every broken list lose its comma and every diff that adds an element touch two lines.
  3. **Every comma list at once**, not calls only: one rule to learn.
  4. **A kept list doesn't hug:** the writer asked for one element per line.

## TESTS
- [ ] **Formatter units** (`src/formatter/comma_tests.rs`): each list kind (call, `format`, array, tuple, `a[x, y]`, struct literal with fields, shorthand, map entries and `..base`, parameters of a function and a closure, `import m { … }`) with the comma stays broken, without it joins; a comment between the last element and the comma; `f(a, b,)` on one line breaks; a kept last array argument doesn't hug, an unkept one still does; a closure last argument with and without the comma; formatting twice is idempotent.
- [ ] **Existing formatter tests** (`src/formatter/tests.rs`, `block_tests.rs`, `struct_tests.rs`, `tests/fmt.rs`) unchanged and passing; `tests/fmt_corpus.rs` on CI.
- [ ] **Language server:** none new; Format Document runs the same formatter (`tests/lsp_formatting.rs` on CI).

## ACCEPTANCE
- [ ] The OBJECTIVE file is left unchanged by `lughac fmt --check` (exit 0); without its two trailing commas it is joined.
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the formatter's unit tests and `tests/fmt.rs` pass; every touched file is at or under 500 lines.
- [ ] Spec (the style paragraph, §11 row 316, the change list), the skill's tooling page and CHANGELOG updated.

## BUILT
- **A kept list breaks what holds it,** as a closure's block does: `g([1, 2,], y)` puts both arguments on their own lines; a kept last argument of a call stays on the call's line, `f(x, [` … `])`, as a block-bodied closure does.
- **Comments inside a list:** the formatter already copies a statement holding a comment inside a list as written, so a comment before the trailing comma needs nothing more; `comma_after` skips comments anyway.
- **Split:** `match` and `select` printing moved to `src/formatter/arms.rs`; `exprs.rs` is 441 lines, `items.rs` 499.
- **The skill** has no tooling page; the rule is one line in `SKILL.md`'s formatting step.
