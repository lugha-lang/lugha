## FEATURE: String and array helpers: case, repeat, words, replace, search and trimming for strings; contains, search, reverse, first and last for arrays; a milestone of v18 (314)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review from a project written in Lugha: "There's no `to_lower` on strings, no `repeat`, no `split_whitespace`, and no array `contains`. Several modules carry their own small `lower`, `trimmed` and `tokens` helpers."

## OBJECTIVE
Text and lists handled with the methods every program writes for itself today:

```lugha
fun main(console: Console) {
    let line = "  GET /Users/ann   HTTP/1.1 ";
    let words = line.split_whitespace();
    console.println(words.join("|"));
    console.println(words[1].to_lower());
    console.println("-".repeat(10));
    console.println("a-b-c".replace("-", "+"));
    console.println("{"key=value".index_of("=").unwrap_or(-1)}");
    console.println("v1.2".strip_prefix("v").unwrap_or("?"));
    console.println("[{"  x ".trim_start()}][{"  x ".trim_end()}]");

    let tags = ["red", "green", "blue"];
    console.println("{tags.contains("green")} {tags.index_of("blue").unwrap_or(-1)}");
    console.println(tags.reverse().join(","));
    console.println("{tags.first().unwrap_or("none")} {tags.last().unwrap_or("none")}");
    console.println(tags.find(fun(t) = t.len > 3).unwrap_or("none"));
}
```

prints

```text
GET|/Users/ann|HTTP/1.1
/users/ann
----------
a+b+c
3
1.2
[x ][  x]
true 2
blue,green,red
red blue
green
```

## CONTEXT
- **Read first:** the spec's "String, `Option` and `Result` helpers" and "Array helpers" tables (section 4) and the Unicode text paragraph (`char`'s case methods); `src/prelude/core.la` (`impl string`, `impl<T> T[]`, `str_at`, `str_is_space`), `src/prelude/text.la` (`char.to_lower`, `to_upper`, `chars`), `src/lib.rs` (`PRELUDE`).
- **Creates:** `src/prelude/strings.la` (the new string methods) and `src/prelude/arrays.la` (the new array methods), so `core.la` (417 lines) stays under 500; cases in `tests/programs/text/helpers/` and `tests/programs/collections/array_helpers/`.
- **Changes:** `PRELUDE`'s file list; the spec's two tables, §11 row 314 and the change list; the skill's values and collections pages; CHANGELOG; the language server's completion lists them as it lists every prelude method (nothing to change if it reads the prelude).
- **Decisions:** none open. Core decision 6 doesn't apply (prelude methods, no new kind of symbol).

## REQUIREMENTS

### Must Do
**On `string`** (each takes `self`, never changes it, returns a new value; positions are byte offsets, as `slice`'s are)
- `s.to_lower()`, `s.to_upper()`: each character mapped as `char.to_lower`/`to_upper` maps it (ASCII and Latin-1), every other byte kept.
- `s.repeat(n)`: `s` written `n` times; `""` for `n == 0`; a negative `n` panics (`repeat with a negative count`).
- `s.split_whitespace()`: the runs of non-whitespace between ASCII whitespace (space, `\t`, `\n`, `\r`, as `trim`'s), no empty parts: `"  a  b "` gives `["a", "b"]`, `"   "` gives `[]`.
- `s.replace(from, to)`: every occurrence of `from`, left to right and not overlapping, replaced by `to`; an empty `from` panics (`replace with an empty pattern`), as `split` does.
- `s.index_of(sub)`: `Option<i64>`, the byte offset of the first occurrence; `Some(0)` for an empty `sub`.
- `s.trim_start()`, `s.trim_end()`: `trim` at one end only.
- `s.strip_prefix(p)`, `s.strip_suffix(p)`: `Option<string>`, `s` without `p` when it begins (ends) with it, else `None`.

**On arrays** (each takes `self`; every array returned is new)
- `xs.contains(x)` and `xs.index_of(x)` for `T: Eq`: whether `x` is an element, through `==`; its first position as `Option<i64>`. Without `Eq`, E0422 or E0451 as for `sort`.
- `xs.find(f)`: `Option<T>`, the first element for which `f` is true.
- `xs.reverse()`: the elements in the other order.
- `xs.first()`, `xs.last()`: `Option<T>`, `None` for `[]`.

### Must NOT Do
- **Full Unicode case mapping** (`ß` to `SS`, Greek final sigma, Turkish dotted i): its tables are large; the string methods map exactly what `char`'s do, and say so. Its own PRP if a program needs it.
- **Regular expressions, `split_once`, `chars().rev()`, slices of arrays (`xs[1..3]`)**: each larger, or a syntax question of its own.
- **Changing an existing method:** `trim`, `split`, `contains` and the rest are unchanged.
- **In-place versions (`mut self`)**: `xs.reverse()` returns a new array, as every array helper does; `push` and `pop` remain the only changers.

## DESIGN
- **Prelude.** The methods are Lugha: `impl string { … }` in `strings.la`, `impl<T> T[] { … }` (`find`, `reverse`, `first`, `last`) and `impl<T: Eq> T[] { … }` (`contains`, `index_of`) in `arrays.la`, using `core.la`'s `str_at` and `str_is_space`; `to_lower`/`to_upper` walk `chars()` and build the result with a byte array, so ASCII text costs one pass. `PRELUDE` concatenates the two new files after `text.la`.
- **Names** follow the existing ones: `index_of` on both (Kotlin's, JavaScript's), returning `Option<i64>` as `find` returns `Option<T>`; `strip_prefix` returns `Option` (Rust's) so the caller sees whether it matched; `split_whitespace` and `trim_start`/`trim_end` (Rust's), next to `trim`.
- **A program's own method of the same name** on a type it owns is unaffected; a program can't add methods to `string` or arrays, so nothing it declares clashes. A local helper named `contains` stays a function.
- **Diagnostics:** none new; the panics above, at the call as `split`'s and `slice`'s are.
- **Security:** none: prelude Lugha only, no runtime C, codegen or dependency change.
- **Decisions made in discovery (mine, for review):**
  1. **The set**: the four the review missed, plus what the same programs write next (`replace`, `index_of`, one-sided trims, prefix stripping, `find`, `reverse`, `first`, `last`), so one PRP closes the gap instead of four.
  2. **Case as `char` maps it**: one rule for a character and a string; ASCII and Latin-1 cover identifiers, headers and keys, where case-folding is used most.
  3. **Byte offsets** for `index_of`, matching `slice`, `len` and `s[i]`.
  4. **Panics for nonsense arguments** (`repeat(-1)`, `replace("", …)`), as `split("")` panics: a programming mistake, not input to handle.
  5. **New prelude files** `strings.la` and `arrays.la` rather than growing `core.la` past 500 lines.

## TESTS
- [ ] **Programs** (`tests/programs/text/helpers/`): `helpers.la` (the OBJECTIVE); `strings.la` (each string method's edge cases: empty strings, `repeat(0)`, overlapping `replace("aa", "b")` on `"aaa"`, `index_of("")`, `strip_prefix` of the whole string, Latin-1 `"ÉCOLE".to_lower()`, a multi-byte character left alone); `repeat_negative.la` and `replace_empty.la` (`.stderr` and `.exit` 101 or the panic exit, as `split`'s case).
- [ ] **Programs** (`tests/programs/collections/array_helpers/`): `arrays.la` (`contains` and `index_of` on integers, strings and a struct `with Eq`; `find` none and first; `reverse` of `[]` and one element; `first`/`last` of `[]`); `e0422.la` (`contains` on an array of a type without `Eq`, `.stderr`).
- [ ] **Language server:** completion after `s.` offers the new methods (one case in `tests/lsp_completion.rs`, if completion lists prelude methods by name).

## ACCEPTANCE
- [ ] The OBJECTIVE program prints the text shown; existing programs unchanged (`programs`, `spec` and `skill` suites on CI).
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the new cases pass when run directly.
- [ ] Every method has a `/** … */` comment; spec (the two tables, §11 row 314, the change list), the skill's pages and CHANGELOG updated.

## BUILT
- **Prelude order:** `strings.la` and `arrays.la` come last in `PRELUDE`, so the prelude line numbers in existing panic messages don't move.
- **Without `Eq`**, `contains` and `index_of` are E0419 (the bound `impl<T: Eq> T[]` isn't met), not E0422; the case is `tests/programs/collections/array_helpers/e0419.la`.
- **Case:** `to_lower`/`to_upper` work on the bytes: ASCII letters, and Latin-1 letters by the second byte after 0xC3, exactly the characters `char`'s methods change.
- The string cases live in the existing `tests/programs/text/helpers/` folder (`helpers.la`, `case_and_search.la`, `repeat_negative.la`, `replace_empty.la`).
