## FEATURE: Field shorthand (`Point { x, y }`) and struct patterns (`let Point { x, y } = p;`, `Event { name: "message", data } =>`); a milestone of v18 (312)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review of the quality-of-life syntax Lugha lacks.

## OBJECTIVE
A struct is built from names and taken apart by its fields, with the same braces:

```lugha
struct Point { x: i64, y: i64 }
struct Event { name: string, data: string, id: i64 }

fun at(x: i64, y: i64): Point = Point { x, y };

fun describe(ev: Event): string {
    match ev {
        Event { name: "message", data, .. } => "says {data}",
        Event { name: "ping", .. } => "ping",
        Event { name, id, .. } => "{name} #{id}",
    }
}

fun main(console: Console) {
    let p = at(3, 4);
    let Point { x, y } = p;
    console.println(x * x + y * y);
    let Point { x: px, .. } = p;
    console.println(px);
    let events = [
        Event { name: "message", data: "hi", id: 1 },
        Event { name: "ping", data: "", id: 2 },
        Event { name: "close", data: "", id: 3 },
    ];
    for ev of events {
        console.println(describe(ev));
    }
    for Point { x, y } of [p, Point { x: 1, y: 2 }] {
        console.println("{x},{y}");
    }
}
```

prints

```text
25
3
says hi
ping
close #3
3,4
1,2
```

Today `Point { x, y }` is E0470 and must be `Point { x: x, y: y }`, and a struct can't appear in a pattern at all: the match above is an `if` chain over `ev.name`, `ev.data` and `ev.id`.

## CONTEXT
- **Read first:** the spec's section 3 (the grammar: `alternative`, `primary`'s `struct_init`, `for_head`), section 4 ("Structs", struct update syntax, "`match`": exhaustiveness, bindings, or-patterns, `mut` bindings, type patterns; "Collection literals"), the error table (E0410, E0413, E0414, E0313, E0433, E0470, W0103, W0109); `src/ast/expr.rs` (`StructLiteral`), `src/ast/pattern.rs` (`PatternKind`), `src/parser/pattern.rs`, the struct-literal parser, `src/check/patterns.rs` (`tuple_pattern`), the exhaustiveness code (tuples as one constructor), `src/codegen/patterns.rs` (`test_tuple`), `src/codegen/hoist_scan.rs`, `src/formatter/` (struct literals, patterns), `src/driver/lsp/rename.rs`; PRP for tuples (milestone 47) and struct update syntax (milestone 93).
- **Creates:** cases in `tests/programs/types/field_shorthand/` and `tests/programs/patterns/structs/`; `docs/errors/E0518.md`; `editors/vscode/test/grammar/struct_patterns.la` if the grammar needs a rule (it may not: a struct pattern is a type name and braces).
- **Changes:** the parser (a struct literal's field may be a bare name; a pattern may be `T { … }`, `m.T { … }`, `T<A> { … }`; a `for` head may be one), the AST (`StructLiteral`'s field records its shorthand; `PatternKind::Struct`), the checker (shorthand resolution, struct patterns' types, fields, visibility, exhaustiveness, irrefutability, unused bindings), codegen (testing and binding a struct pattern's fields), the formatter, `--emit=ast`, the language server (rename, go-to-definition, hover, semantic tokens on shorthand names), the spec (sections 3 and 4, the error table, §11 row 312, the change list), the skill (values-and-types and patterns pages), CHANGELOG.
- **Decisions:** none open. Core decision 6 doesn't apply (no new symbols).

## REQUIREMENTS

### Must Do
**Field shorthand**
- In a struct literal, a field may be a bare name: `Point { x, y }` is `Point { x: x, y: y }`, the name an expression resolved as any name is (a local, a parameter, a constant, a `for` variable). It mixes with `field: value` and `..base` in any order the literal allows today: `Point { x, y: 0 }`, `Point { x, ..origin }`.
- Every literal rule holds: each field once (E0414), every field written or taken from `..base` (E0413), an unknown field (E0410), a field not visible (E0313). A bare name that names no value is the error for an unknown name (E0301), its help saying the shorthand needs a local of the field's name.
- Braces keep their one rule for what they hold: a bare name is a field where braces hold fields (a struct, or a `FromEntries`/`FromItems` type in its own module) and an item where they hold items (`Set { a, b }`, `Bag { a, b }` elsewhere), as today. Only the case that is E0470 today, items for a plain struct, changes meaning.

**Struct patterns**
- A pattern may be `T { f: p, g, mut h, .. }`, with `T` written as in a literal (`Point`, `geo.Point`, `Pair<i64>`; type arguments may be left out, the matched value giving them). Each field is `name: pattern`, a bare `name` (binding the field to that name), or `mut name` (a mutable copy, as `mut` bindings are). `..` last, once, skips the fields not written.
- Every field must be written unless the pattern ends with `..` (E0413, its help naming the missing fields and offering `..`); a field written twice is E0414, an unknown one E0410, one not visible here E0313. `T { .. }` matches any `T`.
- The pattern's type must be the matched value's struct type, type arguments included; anything else (another struct, an enum, an interface value, a union, an extern type, a type that implements `FromItems` or `FromEntries` outside its module) is the new E0518, whose help for an interface value points at a type pattern: `c: Circle =>`, then the fields of `c`.
- Struct patterns nest everywhere patterns do: inside variants (`.Some(Point { x, .. })`), tuples, or-patterns (each alternative binding the same names, E0428), and around other patterns (`Event { name: "message" | "chat", data, .. }`); guards apply as for any arm.
- A struct is one constructor: a struct pattern whose field patterns all match every value matches every value, so `let Point { x, y } = p;` and `for Point { x, y } of ps` need no `else` (E0433 when they could fail, `let Event { name: "a", .. } = ev;`), exhaustiveness (E0417) and unreachable arms (W0102) count its fields as a tuple's slots, and `if let` on an always-matching one is W0109.
- Bindings follow the `match` rules: immutable and borrowed in an arm, copied when stored; `let` and `for` destructuring copy as tuple destructuring does; an unused binding is W0103, its help suggesting `field: _` or `..`.
- A `for` head may be a struct pattern: `for Point { x, y } of points`.

**Tools**
- **Formatter:** shorthand fields and struct patterns printed as written (one line when they fit, one field per line otherwise, as literals); `x: x` is left as written, never rewritten to `x`.
- **Language server:** go-to-definition and hover on a shorthand name in a literal go to the value; on a pattern's field name, to the field. Rename keeps meaning: renaming a local `x` used as `Point { x }` writes `Point { x: new }`; renaming a binding made by `Point { x }` writes `Point { x: new }`.
- **`--emit=ast`** shows both forms.

### Must NOT Do
- **Named fields in enum variants** (`.Rect { w, h }`): a variant's payloads are positional; its own PRP if ever.
- **Patterns without the type's name** (`{ x, y } =>`): a struct pattern names its type, as a struct literal does; variants drop the enum's name because `.` marks them, and braces alone would read as a block.
- **Shorthand for a path or call** (`Point { p.x }`, `Point { f() }`): only a bare name is shorthand.
- **Struct patterns on an interface value** (`Circle { r } =>` testing the type): a type pattern does that; doing both in one pattern would be a second form of type pattern.
- **Rewriting `x: x` to `x`** in the formatter, or a warning for it: both forms are fine.
- **Range indexing and `is`**: separate PRPs, if wanted.

## DESIGN
- **Parser.** In a struct literal's braces, a field is `IDENT ":" expr` or a bare `IDENT` followed by `,`, `}` or `..`; the AST keeps `fields: Vec<(Ident, Expr)>` with a flag per field marking shorthand (the expression a path to the same name, spanned on it), so the checker and tools see an ordinary field and the formatter and the language server know how it was written. The collection reading is built as today; the checker picks the reading by the type, unchanged. In a pattern, `IDENT [ "." IDENT ] [ type_args ] "{"` starts `PatternKind::Struct { module, name, args, fields: Vec<FieldPattern>, rest: bool }`; `FieldPattern` holds the field's name and its pattern (a binding of the same name, or `mut name`, for the short forms, flagged as shorthand). A bare `IDENT` not followed by `{` stays a binding, so every existing pattern parses as before. In a `match` arm, `if let`, `while let`, `let` and `for` the pattern ends before `=`, `=>`, `if`, `of` or `in`, so braces there are never a block or a condition's struct literal (E0205 doesn't apply to patterns).
- **Grammar** (section 3): `alternative` gains `IDENT [ "." IDENT ] [ type_args ] "{" [ field_pat { "," field_pat } [ "," ".." ] | ".." ] [ "," ] "}"` with `field_pat = IDENT [ ":" pattern ] | "mut" IDENT`; `struct_init`'s field gains a bare `IDENT`; `for_head` gains a struct pattern.
- **Checker.** A struct pattern resolves its type as a literal does (visibility E0313), checks it against the matched type (E0518), then each field's pattern against the field's type (type arguments substituted). Exhaustiveness and irrefutability treat a struct as one constructor whose slots are its fields in declaration order, unwritten fields `_`, reusing the tuple path (`Pat::Ctor` with the struct's one variant).
- **Codegen.** A struct pattern loads each written field from the subject and tests it as a tuple slot is tested; bindings load the field. Nothing new at run time.
- **Diagnostics:** one new code, **E0518** "A struct pattern that can't apply" (`Point { x, .. }` on a `Line`, on an `Option<Point>` (with help `.Some(Point { … })`), on an interface value (help: `c: Circle`), on a union or extern type, on a collection type outside its module); a page in `docs/errors/` with examples. E0301, E0313, E0410, E0413, E0414, E0428, E0433 and W0103 gain pattern or shorthand examples in the table and their pages.
- **Security:** none: parser, checker and codegen of existing values; no runtime, dependency or OS change.
- **Decisions made in discovery (mine, for review):**
  1. **Both in one PRP:** the same braces build and take apart; shipping one without the other leaves half the symmetry, and the parser change is shared.
  2. **Rust's rule for unwritten fields: `..` required.** Explicit over implied: a pattern that silently ignores fields would keep compiling when a field is added; `..` says "the rest doesn't matter" where it's true.
  3. **The type's name is written** (`Point { … }`, not `{ … }` or `.{ … }`), as in literals, so a pattern reads like the literal that made the value, and braces alone never mean a block.
  4. **Type arguments may be left out** in a pattern (the matched value has them), as a closure's parameter types may; written ones must match (E0518).
  5. **Shorthand only for a bare name**, as Rust, JavaScript and Swift's memberwise use: a path or call has no single name to give the field.
  6. **No struct patterns on interface values:** the type pattern `c: Circle` already tests the type; mixing would be a second way to write it (E0518 points there).
  7. **Formatter keeps `x: x`:** the formatter changes layout, never what was written.
  8. **One new code (E0518)**; the rest reuse the literal's codes, whose meaning (missing, repeated, unknown, hidden field) is the same in a pattern.
  9. **`for` heads accept a struct pattern**, as they accept a tuple pattern: the same irrefutability rule.

## TESTS
- [ ] **Parser units** (`src/parser/`): shorthand fields alone, mixed with `f: e` and `..base`; `Set { a, b }` still parsing with its item reading; struct patterns with bare, `name: pat`, `mut name`, `..`, nested in variants and tuples, module-qualified and generic; a `for` head; a bare name in a pattern still a binding; `..` not last is E0201.
- [ ] **Checker units** (`src/check/`): shorthand resolving to a local, a parameter, a constant; E0301 for a bare name naming nothing; E0413/E0414/E0410/E0313 from both forms; E0518 for each kind of wrong type; exhaustiveness: `Point { x: 0, .. }` alone is E0417, with `Point { .. }` after it covered, W0102 for an arm after `Point { .. }`; E0433 for a refutable `let`; W0109 for `if let Point { x, y } = p`; W0103 for an unused shorthand binding; E0428 across or-pattern alternatives.
- [ ] **Programs:** `tests/programs/types/field_shorthand/` (`shorthand.la`: the literal forms, with `..base`, in a generic struct, through a module; `e0301.la`, `e0413.la` with `.stderr`); `tests/programs/patterns/structs/` (`structs.la`: the OBJECTIVE; `nested.la`: in variants, tuples, or-patterns, guards, `mut` fields, a generic struct, `geo.Point` from another module, `for` heads, a field holding an array and a string to exercise copies; `e0518.la`, `e0413.la`, `e0433.la`, `e0417.la` with `.stderr`). Run under `LUGHA_RC_REPORT=1` once by hand to see nothing leaks.
- [ ] **Formatter** (`src/formatter/`): both forms round-trip, long ones broken one field per line; idempotent; `x: x` kept.
- [ ] **Language server** (`src/driver/lsp/`): rename of a local used as shorthand, of a shorthand binding; definition and hover on both.
- [ ] **Spec acceptance** (`tests/spec.rs`) unchanged; `--test explain` covers E0518's page on CI.

## ACCEPTANCE
- [ ] The OBJECTIVE program prints the text shown; every existing program behaves as before (the `programs`, `spec`, `fmt` and `skill` suites pass on CI).
- [ ] `cargo test --lib parser check formatter driver::lsp` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; spec (sections 3 and 4, the error table, §11 row 312, the change list), E0518's page and the touched pages, the skill's values and patterns pages, and CHANGELOG updated.
