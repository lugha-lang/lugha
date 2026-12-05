---
title: Common mistakes
summary: The mistakes people and assistants make most in Lugha, each with the error it gives, the wrong code and the fix.
---

# Common mistakes

Contents: [The table](#reference) · [Printing](#printing-needs-a-console) ·
[Patterns](#a-variant-in-a-pattern-has-a-dot) ·
[Arms](#an-arm-that-leaves-is-a-block) · [Loops](#in-takes-a-range-of-a-collection) ·
[`as`](#as-never-loses-information) · [Results](#a-result-is-never-dropped-silently) ·
[`?`](#-on-an-option-inside-a-result-function) · [`mut`](#changing-a-value-needs-mut) ·
[Copies](#a-copy-made-by-every-write)

## Overview

Most first errors in Lugha come from habits other languages teach: a global
`println`, `null`, a variant without its dot, `for x in xs`. Each gives an
error with a code and a `help:` line saying the fix; `lughac explain CODE`
prints the code's whole page. Look the code up in the table, then the
example below it.

## Reference

| Code | The mistake | The fix |
| --- | --- | --- |
| E0471 | `println("hi")` with no `Console` | take `console: Console` in `main`; `console.println("hi")` |
| E0212 | `Circle(r) =>`, `if let Some(n) = v` | a variant in a pattern has a dot: `.Circle(r)`, `.Some(n)` |
| E0201 | `.None => return 0,` | an arm that leaves is a block: `.None => { return 0; }` |
| E0201 | `for n in names` over an array | `in` takes a range; a collection is walked with `of`: `for n of names` |
| E0469 | `n as u8` for an `i64` | say how to narrow: `truncate<u8>()`, `saturate<u8>()`, `try_into<u8>()` |
| E0401 | `x + 2.5` with an `i64` `x` | convert first: `x.to_f64() + 2.5`, or write `2` |
| E0404 | `"n = " + n` | interpolate: `"n = {n}"` |
| E0467 | `parse("1");` as a statement | handle the `Result` with `?` or `match`, or `let _ = parse("1");` |
| E0424 | `?` on an `Option` in a function returning `Result` | give the error: `opt.ok_or("why")?` |
| E0422 | `==` on a struct, or printing it | `struct P { … } with Eq`; `impl Display for P`, or `p.debug()` |
| E0501 | `total += 1` or `xs.push(1)` on a `let` | `let mut total`, `let mut xs` |
| E0301 | `null` | there is none: an `Option`, `None` |
| E0415 | `s.parse<i64>()` | `parse_i64(s)`, an `Option<i64>` |
| W0106 | `let label = if c { "big" };` | an `if` giving a value needs its `else` |
| none | a loop slowing as data grows | a value still shared when written is copied whole: `LUGHA_COPY_REPORT=1` shows where |

## Examples

### Printing needs a `Console`

```lugha error E0471
fun main() {
    println("hi");
}
```

```lugha
fun main(console: Console) {
    console.println("hi");
}
```
```output
hi
```

### A variant in a pattern has a dot

`Some`, `None`, `Ok` and `Err` are built without one, but matched with it.

```lugha error E0212
fun main(console: Console) {
    let v: Option<i64> = Some(3);
    if let Some(n) = v {
        console.println(n);
    }
}
```

```lugha
fun main(console: Console) {
    let v: Option<i64> = Some(3);
    if let .Some(n) = v {
        console.println(n);
    }
}
```
```output
3
```

### An arm that leaves is a block

`return`, `break` and `continue` are statements, so an arm using one is a
block.

```lugha error E0201
fun first(xs: i64[]): i64 {
    let x = match xs.first() {
        .Some(v) => v,
        .None => return 0,
    };
    x
}

fun main() {}
```

```lugha
fun first(xs: i64[]): i64 {
    let x = match xs.first() {
        .Some(v) => v,
        .None => { return 0; }
    };
    x
}

fun main(console: Console) {
    console.println(first([]));
    console.println(first([7, 8]));
}
```
```output
0
7
```

### `in` takes a range, `of` a collection

```lugha error E0201
fun main(console: Console) {
    for n in ["a", "b"] {
        console.println(n);
    }
}
```

```lugha
fun main(console: Console) {
    for n of ["a", "b"] {
        console.println(n);
    }
    for i in 0..2 {
        console.println(i);
    }
}
```
```output
a
b
0
1
```

### `as` never loses information

```lugha error E0469
fun main() {
    let n: i64 = 300;
    let b = n as u8;
}
```

```lugha
fun main(console: Console) {
    let n: i64 = 300;
    console.println(n.truncate<u8>());
    console.println(n.saturate<u8>());
    console.println(n.try_into<u8>().is_none());
}
```
```output
44
255
true
```

### Text is built by interpolation

```lugha error E0404
fun main(console: Console) {
    let n = 3;
    console.println("n = " + n);
}
```

```lugha
fun main(console: Console) {
    let n = 3;
    console.println("n = {n}");
}
```
```output
n = 3
```

### A `Result` is never dropped silently

```lugha error E0467
fun parse(s: string): Result<i64, string> = Err("no");

fun main() {
    parse("1");
}
```

```lugha
fun parse(s: string): Result<i64, string> = Err("no");

fun main(console: Console) {
    match parse("1") {
        .Ok(n) => console.println(n),
        .Err(why) => console.println("failed: {why}"),
    }
    let _ = parse("2");
}
```
```output
failed: no
```

### `?` on an `Option` inside a `Result` function

`?` passes up the function's own kind of failure; an `Option`'s `None`
has no error to pass, so give it one.

```lugha error E0424
fun read(s: string): Result<i64, string> {
    let n = parse_i64(s)?;
    Ok(n)
}

fun main() {}
```

```lugha
fun read(s: string): Result<i64, string> {
    let n = parse_i64(s).ok_or("not a number: {s}")?;
    Ok(n * 2)
}

fun main(console: Console) {
    console.println(read("21").unwrap());
}
```
```output
42
```

### `==` and printing come from `with` and `impl`

```lugha error E0422
struct Point { x: i64, y: i64 }

fun main() {
    let same = Point { x: 1, y: 2 } == Point { x: 1, y: 2 };
}
```

```lugha
struct Point { x: i64, y: i64 } with Eq

impl Display for Point {
    fun show(self): string = "({self.x}, {self.y})";
}

fun main(console: Console) {
    let p = Point { x: 1, y: 2 };
    console.println(p == Point { x: 1, y: 2 });
    console.println(p);
}
```
```output
true
(1, 2)
```

### Changing a value needs `mut`

```lugha error E0501
fun main() {
    let xs: i64[] = [];
    xs.push(1);
}
```

```lugha
fun main(console: Console) {
    let mut xs: i64[] = [];
    xs.push(1);
    console.println(xs.len);
}
```
```output
1
```

### No `null`

```lugha error E0301
fun main() {
    let x: Option<i64> = null;
}
```

```lugha
fun main(console: Console) {
    let x: Option<i64> = None;
    console.println(x.unwrap_or(0));
}
```
```output
0
```

### A copy made by every write

Nothing is wrong to the checker, but each pass of this loop copies the
whole array: `view` still shares `books.records` when `add` writes to it.
`LUGHA_COPY_REPORT=1 lughac run main.la` lists the write's place and how
many items it copied. Ending the share before the write copies nothing:

```lugha
struct Ledger { records: i64[] }

impl Ledger {
    fun records(self): i64[] = self.records;
    fun add(mut self, x: i64) { self.records.push(x); }
}

fun main(console: Console) {
    let mut books = Ledger { records: [] };
    let mut seen = 0;
    for tick in 0..3 {
        let n = books.records().len;     // not `let view = books.records();`
        books.add(tick);
        seen += n;
    }
    console.println(seen);
}
```
```output
3
```
