## FEATURE: JSON options: `@json(…)` before a struct, an enum, a field or a variant renames keys, leaves out `None`s, fills missing fields and writes enums as `{"type": "text", …}`; a milestone of v18 (313)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05: "okay" to JSON options next; `@json` attributes chosen over options passed to `encode` and Go-style tags). Takes up DEF-13 (per-field derive options), deferred in the v18 ledger, and TODO.md's "JSON, later" item except base64 bytes.

## OBJECTIVE
A model API's request and its streamed events, as Lugha types, with no hand-written JSON:

```lugha
import std.json;

@json(case = "camel")
struct Request {
    model: string,
    max_tokens: i64,
    @json(omit_none) temperature: Option<f64>,
    @json(default) stop: string[],
    messages: Message[],
} with json.Json

struct Message { role: string, content: Block[] } with json.Json

struct Text { text: string } with json.Json
struct ToolUse { id: string, name: string, input: json.Value } with json.Json

@json(tag = "type", case = "snake")
enum Block {
    Text(Text),
    ToolUse(ToolUse),
    @json(other) Unknown,
} with json.Json

fun main(console: Console) {
    let req = Request {
        model: "a-model", max_tokens: 64, temperature: None, stop: [],
        messages: [Message { role: "user", content: [Block.Text(Text { text: "Hi" })] }],
    };
    console.println(json.stringify(json.encode(req)).unwrap());

    let v = json.parse(r#"{"type": "tool_use", "id": "t1", "name": "now", "input": {}}"#).unwrap();
    let b: Block = json.decode(v).unwrap();
    match b {
        .ToolUse(ToolUse { name, .. }) => console.println("call {name}"),
        _ => console.println("other"),
    }
    let later: Block = json.decode(json.parse(r#"{"type": "thinking"}"#).unwrap()).unwrap();
    match later { .Unknown => console.println("skipped a new kind"), _ => {} }

    let short: Request = json.decode(json.parse(r#"{"model": "m", "maxTokens": 8, "messages": []}"#).unwrap()).unwrap();
    console.println("{short.stop.len} stops");
}
```

prints

```text
{"model":"a-model","maxTokens":64,"stop":[],"messages":[{"role":"user","content":[{"type":"text","text":"Hi"}]}]}
call now
skipped a new kind
0 stops
```

Today the request is written `{"max_tokens": …, "temperature": null, …}` (keys as the fields, `None` as `null`), the block as `{"Text": {"text": "Hi"}}`, a missing `stop` fails to decode, and a new kind of event fails to decode too.

## CONTEXT
- **Read first:** the spec's section 3 (`attribute` in the grammar, line ~318; E0210), section 4's "Derivable interfaces" (the field intrinsics), `std.json` and **`json.encode`** (section 9, lines ~1405–1409), section 8's JSON paragraph (~1766); `src/parser/attributes.rs`, `src/ast/header.rs` (`Field`), `src/ast/mod.rs` (`Variant`), `src/check/derive_intrinsics.rs`, `src/check/derive_with.rs`, `src/codegen/derive.rs`; `src/std/json_value.la` (the struct and enum blocks, `$dec_member`), `src/std/json_from.la`.
- **Creates:** `src/check/json_options.rs` (reading and checking `@json`, resolving each field's and variant's key); `src/parser/attribute_args.rs` if `attributes.rs` passes 500 lines; `docs/errors/E0519.md`; cases in `tests/programs/std/json_options/`.
- **Changes:** the attribute grammar (arguments `name` and `name = "text"`, before fields and variants too); the AST (`Field.attributes`, `Variant.attributes`, the struct's and enum's); the parser (`@test`, `@caller_location` unchanged); the checker (E0210 for unknown `@json` options, E0519); one intrinsic, `derive.options()`, for bundled sources' derive blocks; codegen (its lowering, a constant array per type); `std.$json_value`'s struct and enum blocks and `Json` (one item, `empty`); the formatter (attributes before fields and variants); `--emit=ast`; the VS Code grammar if `@json(…)`'s arguments don't colour already; the spec (sections 3, 4, 9, the error table, §11 row 313, the change list), E0210's page, the skill's JSON page, CHANGELOG; DEF-13 marked taken up in the ledger, TODO.md's item narrowed to base64 bytes.
- **Decisions:** none open. Core decision 6 (symbols) doesn't apply: no new kind of symbol.

## REQUIREMENTS

### Must Do
**Where `@json` goes**
- `@json(…)` before a struct or an enum (its options apply to the type), before a struct's field, or before an enum's variant, on the same line or the line above. Several options in one attribute, separated by commas: `@json(rename = "maxTokens", omit_none)`.
- A type with `@json` anywhere must derive `json.Json` (`with json.Json` or `impl json.Json for T = derive;`); on a type that doesn't, or one that writes `impl json.Json` by hand, it is E0519 ("these options are for derived JSON").
- The attribute grammar becomes `"@" IDENT [ "(" arg { "," arg } ")" ]`, `arg = IDENT [ "=" STRING ]`. `@test(integration)` and `@caller_location` are unchanged; `@json` before anything else (a function, a constant) is E0210, and so is any other attribute before a field or variant.

**Options on a struct**
- `case = "camel" | "snake" | "kebab" | "pascal"`: every field's key is its name in that case (`max_tokens` → `maxTokens`, `max-tokens`, `MaxTokens`); a field's own `rename` wins.
- `omit_none`: every `Option` field is left out when `None`, as each field's own `omit_none` does.

**Options on a field**
- `rename = "key"`: the field's key is `key`, written and read. Any non-empty text.
- `omit_none`: an `Option` field that is `None` is left out of the object instead of written `null`. Decoding is unchanged (a missing `Option` is `None` already).
- `default`: a missing key decodes to the field type's empty value instead of an error: `0` for numbers, `false`, `""`, empty arrays, maps and sets, `None`, `json.Value.Null` (`char`, structs, enums and tuples have none). Written as usual.
- `skip`: the field is never written and never read; decoding gives its empty value, as `default`.

**Options on an enum**
- `tag = "key"`: each variant is an object holding `"key": "name"`: a variant without payload is `{"type": "ping"}`; a variant whose one payload is a struct is that struct's members with the tag first, `{"type": "text", "text": "Hi"}`. Decoding reads the tag, then the payload's struct from the same object (the tag, unknown to it, ignored). Without `tag`, enums are written as today.
- `case = "camel" | "snake" | "kebab" | "pascal"`: every variant's name in that case (`ToolUse` → `toolUse`, `tool_use`, `tool-use`, `ToolUse`), with or without `tag`; a variant's own `rename` wins.

**Options on a variant**
- `rename = "name"`: the variant's name in JSON, written and read.
- `other`: a variant without payload that any unknown name decodes to, instead of an error; written under its own name. At most one per enum.

**Mistakes: E0519, "a JSON option that can't apply"** (one new code)
- `omit_none` on a field that isn't an `Option`; `default` or `skip` on a field whose type has no empty value (a struct, an enum, a tuple, `char`); `tag` on an enum with a variant whose payload isn't nothing or one struct; a tag key that a payload struct also has as a key; two fields, or two variants, with one key after `rename` and `case`; `other` on a variant with a payload, or twice; `rename = ""`; an option in the wrong place (`tag` on a struct, `rename` on a type, `case` on a field); `@json` on a type that doesn't derive `json.Json`. Each names the option and says what it needs; the help gives the fix (`write the field as `Option<f64>``, `give each variant one struct: `Text(Text)``).
- An option `@json` doesn't have (`@json(rnme = "x")`), or an option written with a value it doesn't take or without one it needs (`@json(omit_none = "yes")`, `@json(rename)`), or a `case` it doesn't know, is E0210 with the list of options for that place.

**Tools**
- **Formatter:** a field's or variant's attributes on its line, before it; a type's on the line above it, as `@test`'s.
- **`--emit=ast`:** attributes printed before the field, variant or type.
- **Language server:** renaming a field leaves its `rename` key alone (the JSON key is the point of `rename`); hover on a field shows its `@json` line as written.

### Must NOT Do
- **Base64 bytes, adjacent (`{"type": …, "content": …}`) and untagged enums, `flatten`, a whole-value `encode_with(options)`:** later, each if asked; `tag` and `other` cover the APIs in view.
- **`default = <value>`:** an expression inside an attribute is a new kind of syntax; `default` gives the empty value, and anything else is `Option` and `unwrap_or`.
- **Changing any type without `@json`:** every program's JSON reads and writes exactly as before.
- **User attributes for their own derivable interfaces:** `@json` is the only option attribute, and `derive.options()` only bundled sources' (std.json's) blocks may call (E0453 elsewhere), so a general mechanism stays possible without having been promised.

## DESIGN
- **Parser.** `attribute()` reads the arguments as `(name, Option<string>)` pairs with their spans. Struct fields and enum variants accept attributes before them (`Field.attributes`, `Variant.attributes`, both `Vec<Attribute>`); `StructDecl`/`EnumDecl` keep the type's `@json` attributes (other attributes there stay E0210). `@test` and `@caller_location` keep their current representation.
- **Checker** (`check/json_options.rs`). For each struct and enum with `@json`: checks each option's place and value (E0210 for unknown names and shapes, E0519 for what can't apply), resolves every field's and variant's JSON key (`rename`, else `case`, else the name), checks keys are distinct, and records per type a table in `Checked`: `JsonOptions { keys, omit_none, defaults, skipped, tag, other }`. `case` conversion splits a name at `_` and at lower-to-upper changes, so `maxTokens` and `max_tokens` both convert.
- **The intrinsic.** Inside std.json's derive blocks, `derive.options()` is the type's options as `(string, string, string)[]`, one `(field or variant, option, value)` per resolved fact (`("max_tokens", "key", "maxTokens")`, `("temperature", "omit_none", "")`, `("", "tag", "type")`), empty for a type without `@json`. Codegen makes it a constant array per instance. Bundled sources only (E0453 elsewhere), as the other `$derive` details are.
- **`std.json`.** `Json` gains `fun empty(): Option<Self> = None`, with `Some(…)` from the blocks for numbers, `bool`, `string`, arrays, maps, sets, `Option` and `Value`; the checker's table of types with an empty value matches it. The struct block writes `derive.fields` then renames keys and drops omitted `None`s from the options; decoding renames the object's keys back to field names before `derive.build`, and `$dec_member` uses `F.empty()` for a `default` or `skip` field that is missing. The enum block, for `tag`, encodes the payload and puts the tag first; decoding reads the tag, maps it back to a variant name (or `other`), and builds the variant from the whole object. A type without options takes the code paths of today, so its JSON is byte-for-byte unchanged.
- **Diagnostics:** E0519, new, with its page in `docs/errors/` (examples for `omit_none`, `tag` and a key clash) and its entry in `src/explain.rs`; E0210's page gains a `@json` example.
- **Security:** none: no runtime C, `unsafe`, dependency or input-reading change; decoding keeps `std.json`'s limits and never panics on any input.
- **Decisions made in discovery (mine, for review):**
  1. **`None` stays `null` unless asked**: serde, Go, Jackson, kotlinx and pydantic write `null` by default; changing it would change every program's JSON. `omit_none` on the type covers a whole request.
  2. **Option names**: `rename` (serde, kotlinx), `omit_none` (says what it does for Lugha's `Option`, unlike Go's `omitempty`), `default`, `skip`, `tag` (serde's, and what APIs call it), `case`, `other` (serde's).
  3. **Internally tagged enums take a struct per variant**: Lugha's variants have positional payloads, so the members come from one struct, as serde's newtype variants do; anything else is E0519 rather than a guessed shape.
  4. **`other` for unknown names**: streamed APIs add event kinds; a program should skip one it doesn't know instead of failing.
  5. **`default` means the empty value only**: no expressions in attributes; the empty values are the ones every JSON library agrees on.
  6. **Options resolved by the checker, applied by `std.json`**: errors (key clashes, wrong places) come at compile time, and the JSON shapes stay in Lugha, beside today's.
  7. **One new code, E0519**, for every option that can't apply; unknown options are E0210, as unknown attributes are.
  8. **Base64 bytes left out**: `std` has no base64 yet; it is its own small PRP.

## TESTS
- [ ] **Parser units** (`parser/attributes.rs` tests): `@json(rename = "k", omit_none)` before a field, a variant, a struct, an enum; `@test(integration)` unchanged; `@json` before a function (E0210); an unclosed argument list, `= 3` instead of a string (E0201).
- [ ] **Checker units** (`check/json_options.rs`): keys resolved by `rename` and each `case`; each E0519 case above; each E0210 case above; the recorded table.
- [ ] **Formatter** (`formatter/struct_tests.rs`): attributes on fields, variants and types kept and idempotent.
- [ ] **Programs** (`tests/programs/std/json_options/`): `options.la` (the OBJECTIVE); `round_trip.la` (each option encodes then decodes back equal, a struct without options unchanged); `tagged.la` (a tagged enum, a payload-less variant, `other`, `case` without `tag`); `e0519.la`, `e0210.la` (`.stderr`, `.exit`).
- [ ] **Existing suites:** `tests/programs/std/json_encode/`, `json_decode/`, `derive/` and the `spec` acceptance programs unchanged (CI).

## ACCEPTANCE
- [ ] The OBJECTIVE program prints the text shown; every program without `@json` writes and reads JSON as before.
- [ ] `cargo test --lib parser::attributes check::json_options formatter` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; E0519's page and entry; spec (sections 3, 4, 9, the error table, §11 row 313, the change list), E0210's page, the skill's JSON page, CHANGELOG, the ledger's DEF-13 and TODO.md updated.

## BUILT
- **Empty values without a new item.** `Json` gains no `empty`: the checker names the kind of a field's empty value in its `default` or `skip` row (`integer`, `float`, `bool`, `string`, `array`, `object`, `null`), and `std.$json_options` decodes that JSON value at the field's type. Same behaviour, and the 22 one-type blocks and `json_value.la` (near 500 lines) stay as they were.
- **The options' JSON code is `std.$json_options`**, a new bundled module the struct and enum blocks call; `Members` carries each field's key, so a decode error's path names the key (`Content-Type: expected a string`).
- **An option in the wrong place is E0210** (`@json` has no option `tag` before a struct), as an unknown option is; E0519 is kept for options that exist there but can't apply.
- **`omit_none` leaves out a field that would be written `null`**, so `Some(None)` and `Some(Value.Null)` are left out too.
- **`src/ast/mod.rs` split** (approved): `EnumDecl` and `Variant` moved to `ast/header.rs` beside `Field`, with `Attribute` and `AttributeArg`.
- **Hover** shows a field's `@json` line at its declaration.
