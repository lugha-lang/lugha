## FEATURE: `--via=mir` compiles the runtime's value operations (hashing, slicing, bytes, parsing, format specifiers, casts to `char` and floats), upcasts, and an interface value's debug form.

This becomes milestone 376.

## OBJECTIVE
`--via=mir` builds 255 suite programs. TODO's next item, upcasts and an interface value's debug form, is the first gap in fewer than 7 programs on its own. Behind it, the MIR's rvalues for the runtime's value operations each stop a handful more:
- `HashKey` and `HashChunk` (15 programs): maps and sets hash through these;
- `FromBytes` (13), `Slice` (12), `ParseInt` (11);
- format specifiers (9), `FromUtf8` (7), `ToFloat` (7);
- `ParseFloat`, `Bytes`, `CharOf`.

Together, all of these are one slice of mostly small pieces, each already in codegen.

```lugha
interface Named { fun name(self): string; }
interface Pet: Named { fun sound(self): string; }

struct Dog { age: i64 }
impl Named for Dog { fun name(self): string = "dog"; }
impl Pet for Dog { fun sound(self): string = "woof"; }

fun main(console: Console) {
    let mut ages = Map { "ann": 31 };
    ages.insert("rex", 3);
    let p: Pet = Dog { age: ages.get("rex").unwrap_or(0) };
    let n: Named = p;
    console.println("{n.name()} {p.sound()} {p.debug()}");
    let line = "42,3.5,héllo";
    let parts = line.split(",");
    console.println("{parse_i64(parts[0]).debug()} {parse_f64(parts[1]).debug()} {parts[2].slice(0, 3)}");
    let bytes = parts[2].to_bytes();
    console.println("{bytes.len} {string_from_utf8(bytes).debug()} {(bytes[0] as char).debug()} {(7 as f64) / 2.0}");
    console.println("[{3.14159:>8.2}] [{255:x}] [{"ab":*^6}]");
    console.println(line.slice(5, 2));
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir text.la
dog woof Dog { age: 3 }
Some(42) Some(3.5) hé
6 Ok("héllo") 'h' 3.5
[    3.14] [ff] [**ab**]
panic: slice out of bounds: from 5 to 2 of a string of length 13 at text.la:1:1
rc: … 0 live
$ echo $?
101
```

The panic's place is `1:1`, as for every panic from the MIR's operations today (TODO's panic-place item).

**Measured before writing:** with all of these taken off the gap list, 82 more suite programs have no gap left, so about 337 in all. What's left after them: scopes (82), channels (33), the runtime's operations (14), `Weak` (5), and resources and preemption points (2 each).

## CONTEXT
- **Read first:**
  - `src/mir/rvalue.rs`: each rvalue named above, with what it gives and when it panics;
  - `src/mir/interp_eval.rs` and `interp_text.rs`: what each does;
  - `src/mir/lower_builtins.rs`: `parse_i64` and `string_from_utf8` become `ParseInt` and `FromUtf8`, while codegen calls their prelude helpers, `text_parse_i64` and `text_from_utf8`.
  - codegen's equivalents:
    - `hashing.rs` (`hash_call`), `format.rs` (`formatted`);
    - `input.rs` (`parse_f64`, `lugha_rt_str_slice`, `string_from_bytes`, `prelude_intrinsic`);
    - `methods.rs` (`to_bytes`), `cast.rs`;
    - `upcast.rs` (each table recorded, `lugha_up_<J>.<I>` built at the end);
    - `show_iface.rs` (an interface value's debug form, by its table's identity).
- **Changes:**
  - `src/codegen/from_mir/`: `gaps.rs`, `values.rs`, a new `text.rs` (the string, byte and number operations), `interfaces.rs` (upcasts), `debug.rs` (an interface value's form), `mod.rs`;
  - codegen's `hash_call`, slicing and upcast helpers split into halves taking values, as PRP-389 split the number methods;
  - the MIR: a program using `ParseInt` or `FromUtf8` also carries the prelude helper's body (see judgement call 2);
  - `src/codegen/from_mir/tests.rs` split (see judgement call 4); `tests/mir_build_counted.rs`.
- **Spec:** no language change. The spec gets a §11 row 376, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Hashing:** `HashKey(i)` loads word `i` of the runtime's key. `HashChunk(s, i)` reads up to eight bytes from `i` as codegen's does.
- **Strings and bytes:**
  - `Slice` is `lugha_rt_str_slice`, panicking as codegen's does on a bad range;
  - `Bytes` is `lugha_rt_str_to_bytes`;
  - `FromBytes` is `lugha_rt_str_from_bytes`.
- **Parsing:**
  - `ParseFloat` is the runtime's `parse_f64`, as codegen's;
  - `ParseInt` and `FromUtf8` call the prelude's `text_parse_i64` and `text_from_utf8`, compiled from the MIR like any body, so both routes run the same Lugha code.
- **Casts:** `CharOf` is a byte widened to a `char`. `ToFloat` is codegen's signed, unsigned or float widening.
- **Format specifiers:** `Format(value, ty, spec)` is codegen's `formatted(value, ty, spec)`.
- **Upcasts:** `Upcast(value, I)` keeps the box and swaps the table for the same concrete type's `I` table, through codegen's upcast machinery. The MIR path records each table it emits, so codegen's `lugha_up_<J>.<I>` functions and derived tables are built over them at the end.
- **An interface value's debug form:** for each interface whose debug form is asked for, a function compares the value's table identity with each MIR table of that interface and shows the box's value in that table's concrete type's debug form, from the table's shapes. A table without shapes shows as codegen's does.
- **Gaps stay gaps:** `Same` (channels), `Weak`, resources, scopes, tasks, channels, the runtime's operations and extern C.
- **The sweep** builds, runs and compares as now, with its counting and copy checks.

### Must NOT Do
- No change to codegen's output, the default build, or anything a program prints. A split codegen helper keeps its IR byte for byte, which codegen's unit tests show.
- No change to the MIR beyond judgement call 2. A difference is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code, no new runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Reuse codegen's helpers by splitting them into halves taking values.** That covers `hash_call`, slicing, `parse_f64`, `formatted` (which already takes values) and the upcast machinery, as PRP-389 did for the number methods.
  2. **`parse_i64` and `string_from_utf8` run the prelude's Lugha helpers in a MIR build too.** That's what codegen runs, so there's one implementation of each. The MIR keeps its `ParseInt` and `FromUtf8` rvalues, which its interpreter runs directly. The only MIR change: lowering lists the helper's body among the program's bodies when it emits one of them, so the MIR path has it to call. The other way, a new C function per rvalue, would be a second implementation to keep in step.
  3. **An interface value's debug form from the MIR's tables, not codegen's `show_iface`.** Codegen's calls the derived `Debug` methods it compiles from the syntax tree, which a MIR build doesn't have, the same reason PRP-388 built debug forms from the MIR's shapes.
  4. **Split `from_mir/tests.rs`** (497 lines) into a folder `from_mir/tests/`:
     - `mod.rs`: the helpers `compiled`, `ir`, `function`, `gap`, `shapes`, and the scalar, control-flow, call, struct and printing tests;
     - `heap.rs`: counting, unwinding, strings, arrays, boxes and boxed payloads;
     - `values.rs`: `mut`, debug forms, constants, numbers, closures and interfaces;
     - `runtime.rs`: this slice's new tests.
     
     Each file stays well under 500 lines, and nothing else changes.
- **Security:** none. No `unsafe`, no dependency, no new input. Parsing and UTF-8 checks run the existing prelude code.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - `HashKey` loads `lugha_rt_hash_key`;
  - `Slice`, `Bytes` and `FromBytes` call their runtime functions;
  - `ParseInt` calls `text_parse_i64`;
  - a format specifier calls the runtime as codegen's does;
  - an upcast calls a `lugha_up_` function;
  - an interface value's debug form compares identities.
- [x] Integration tests (`tests/mir_build_counted.rs`):
  - the OBJECTIVE's program at `-O0` and `-O2`: its stdout, exit 101, `0 live`;
  - a map of strings to arrays filled and read back: `0 live`, no use after free.
- [x] Codegen's own unit tests for the helpers that were split pass unchanged. `--lib mir::` passes with the helper bodies listed.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 337 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_counted --test mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 376, "Changes" line and `--via` row; CHANGELOG; TODO (this slice off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 337 programs build, as estimated, all matching at `-O0` and `-O2`. They allocate 5,435,610 objects against codegen's 5,443,378.
- **More array copies than codegen:** 382 against 303. Every extra one is the iterator copy already in TODO: a prelude function (`iter_sum`, `iter_collect_set` and kin) copies its borrowed `Iter` into a local before calling `next(mut self)` on it. The new programs reach it through maps' and sets' `collect`, as `maps.la` and `format.la` do.
- **Upcasts reuse codegen's up-functions:** `finish_upcasts` now takes the function that builds each derived table. Codegen passes its own, which is unchanged. The MIR path passes one taking each method's body by name from the MIR's root table, and registers its root tables with codegen's record.
- **An interface value's debug form** compares the table's identity with each concrete type any MIR table has (once each), and shows the value with that table's shapes. A table without shapes stays a gap, so a program reaching one is refused, not shown wrongly. No suite program does.
- **Unit tests:** `from_mir/tests/` as proposed (`mod.rs`, `heap.rs`, `values.rs`, `runtime.rs`). The old upcast gap test is now `an_upcast_finds_the_table_derived_from_the_values_own`.

## NEXT, NOT IN THIS PRP
1. Scopes, tasks and channels (82 and 33 programs), then the runtime's operations (14).
2. `Weak`, once the MIR counts it; resources.
3. The MIR hands a borrowed interface parameter it copies into a `mut` local over (iterators' extra box copies).
4. Extern C.
5. Panic places for the MIR's operations; then measure against codegen.
