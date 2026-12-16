## FEATURE: The experimental MIR lowers maps and sets, and indexing through a type's own methods.

- `Map { … }` and `Set { … }` literals.
- `m[k]`, `m[k] = v`, and writes inside an entry (`m[k] += 1`, `m[k].x = v`, `m[k].push(x)`).
- The prelude's hashing.
- A type's own hand-written `impl Debug`, called for its own values.
- `g[i]` and `g[i] = v` through a type's `index` and `set_index`.

This becomes milestone 354.

## OBJECTIVE
Maps and sets are Lugha in the prelude. What the MIR lacked was everything around them:
- The brace literals.
- The `m[k]` forms codegen turns into calls of the map's `$entry`, `$slot` and `insert`.
- The two `$hash` built-ins the prelude's `Hasher` reads.
- The map's own `impl Debug`.

About twenty-five cases stopped at one of these.

This program shows the whole of it:

```lugha
struct Point { x: i64, y: i64 }

struct Grid { w: i64, cells: f64[] }

impl Grid {
    fun index(self, at: i64): f64 = self.cells[at];
    fun set_index(mut self, at: i64, v: f64) {
        self.cells[at] = v;
    }
}

fun count(words: string[]): Map<string, i64> {
    let mut counts: Map<string, i64> = Map {};
    for w of words {
        if counts.has(w) {
            counts[w] += 1;
        } else {
            counts[w] = 1;
        }
    }
    counts
}

fun main(console: Console) {
    let mut ages = Map { "ann": 31, "bob": 27 };
    ages["cy"] = 40;
    ages["ann"] = 32;
    console.println(ages.debug());
    console.println("{ages["bob"]} {ages.len} {ages.get("zed").debug()}");
    let counts = count(["a", "b", "a", "c", "a"]);
    for (w, n) of counts.iter() {
        console.println("{w}={n}");
    }
    let mut lists: Map<string, i64[]> = Map { "xs": [1] };
    lists["xs"].push(2);
    lists["xs"][0] = 9;
    console.println(lists.debug());
    let mut points: Map<i64, Point> = Map { 1: Point { x: 0, y: 0 } };
    points[1].x = 5;
    console.println(points[1].x);
    let seen = Set { 3, 1, 3, 2 };
    console.println("{seen.debug()} {seen.has(2)} {seen.has(7)} {seen.len}");
    let mut s: Set<string> = Set {};
    console.println("{s.insert("x")} {s.insert("x")} {s.debug()}");
    console.println(ages.remove("bob").debug());
    console.println(ages.debug());
    let mut g = Grid { w: 2, cells: [0.0, 1.0] };
    g[1] = 4.5;
    console.println("{g[0]} {g[1]}");
    let empty: Map<string, i64> = Map {};
    console.println(empty.debug());
    console.println(ages["zed"]);
}
```

It prints this, then panics with `no key "zed" in the map at main.la:52:25` and exits with 101:

```
Map { "ann": 32, "bob": 27, "cy": 40 }
27 3 None
a=3
b=1
c=1
Map { "xs": [9, 2] }
5
Set { 3, 1, 2 } true false 3
true false Set { "x" }
Some(27)
Map { "ann": 32, "cy": 40 }
0.0 4.5
Map {}
```

## CONTEXT
- **Spec §3, Maps and sets:**
  - `Map<K, V>` and `Set<T>` are prelude structs, visited in insertion order.
  - Keys implement `Key`, hashed by the prelude's SipHash-1-3 `Hasher`, keyed by a secret the runtime draws per process.
- **Spec §4, Brace literals:** `Map { k: v }` calls `from_entries` with the keys and values in order. `Set { a, b }` calls `from_items`. The checker records which call it chose (`Checked.collections`).
- **Spec §4, Indexing:**
  - `m[k]` reads the key's value, panicking at the `[` with `no key … in the map` when it has none.
  - `m[k] = v` inserts.
  - A write inside `m[k]` finds the entry first, so a missing key panics before the value is computed.
  - `a[i]` on a struct, an enum or an interface value calls its `index`, and `a[i] = v` its `set_index`.
- **Codegen** (`codegen/maps.rs`, `places.rs`, `stmt.rs`, `hashing.rs`):
  - It calls the map's `$entry` at the read's id, `$slot` at the place's write id, and `insert` at the place's id.
  - `$hash.key(i)` loads word `i` of `lugha_rt_hash_key`.
  - `$hash.chunk(s, i)` loads up to eight of `s`'s bytes, little-endian.

## REQUIREMENTS
1. **Literals:** a brace literal the checker built as a collection lowers as its `from_entries` or `from_items` call.
2. **Reads:** `m[k]` calls `$entry` and switches on its `Result`. On `Err` it panics with the message and the `[`'s place, as `panic` places it.
3. **Writes:**
   - `m[k] = v` calls `insert`.
   - Any other write whose place goes through `m[k]` calls `$slot` first, then writes `m.$vals[slot]`, before the value is computed.
4. **Hashing:**
   - `$hash.key(i)` is `hash_key i`. The interpreter's key is fixed, since no order a program sees depends on it.
   - `$hash.chunk(s, i)` is `hash_chunk _s, _i`.
5. **Own `Debug`:** `x.debug()` and `debug(x)` of a struct or enum with a hand-written `impl Debug` call its `debug`.
6. **Own indexing:**
   - `a[i]` calls `index`, through the table for an interface value.
   - `a[i] = v` calls `set_index`.
7. **Out of scope,** each staying unsupported and named in the gap list:
   - A hand-written `Debug` reached inside another value's debug form, like a `Result` holding a json error. The MIR's debug form is one rvalue and can't call Lugha partway through.
   - A read-modify-write through `index` (`g[i] += v`, `r[0][1] = 20` through a type's methods).
   - `derive.fold` and the rest of the derive reflection, which tuple keys reach through the prelude's `Key` for tuples.
   - `for … of mut` over a map.

## DESIGN
- **New file** `lower_maps.rs`:
  - `is_map`, `map_read`, `map_insert`, `map_entry_place`.
  - `indexes_by_method` and `by_method`.
  - `found_or_panic`, which switches on the `Result`.
- **`Lowerer.returns`:** the type a call gives when it isn't its expression's, by call id. `$entry` at `m[k]` gives a `Result`; `insert` and `set_index` at a place give `()`. `finish_call` takes it, by id, so the key's own nested calls aren't touched.
- **New rvalues:** `Rvalue::HashKey(u8)` and `Rvalue::HashChunk(Operand, Operand)`.
- **`lower_text.rs`:** `own_debug` and `call_value_item`, sharing the call that `show` makes.

My calls, for review:
- **Calls of the prelude's methods, not new MIR operations.** The map is Lugha; the MIR runs the same `$entry`, `$slot` and `insert` that compiled code calls, so the interpreter checks the prelude's code too.
- **A fixed hash key in the interpreter.** A map's order is its insertion order, so no output depends on the key. A fixed one keeps runs repeatable.
- **Own `Debug` only for the value's own type.** Calling Lugha from inside the debug rvalue would need the interpreter to run a nested call in the middle of an rvalue. The nested case stays a named gap.
- **A write inside an entry finds the place first.** This matches compiled code, where a missing key panics before the value runs. Other writes keep the MIR's order, value first, as before.

## TESTS
- **Unit** (new `maps_tests.rs`):
  - The OBJECTIVE program: the same output, and exit 101.
  - A missing key in `m["b"] += loud()` panics before `loud` prints.
  - Printer pins: `$entry`, `$slot`, `switch variant`, `.$vals[_`, `hash_key 0`, `hash_chunk`.
- **`tests/mir.rs`:** every case that lowers still matches. The count goes up from 332.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **Indexing an interface value** (`t["b"]` on a `Table`) calls `index` through the table, found when the indexing case started to lower.
- **Results:** 349 of 498 cases lower, up from 332, and all 349 match. 144 MIR unit tests pass.
