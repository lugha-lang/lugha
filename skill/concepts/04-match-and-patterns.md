---
title: Match and patterns
prerequisites: [values-and-types, functions, structs-and-enums]
summary: Taking values apart with match, if let, while let and let, struct fields included, with guards and wildcards.
---

# Match and patterns

## The idea

A pattern describes the shape of a value and names its parts. `match` tries
patterns in order and runs the first arm that fits; the compiler checks
that every possible value is covered. `if let` and `while let` try one
pattern, and `let` takes apart a value that always fits.

## Example

```lugha
enum Shape { Circle(f64), Rect(f64, f64), Empty }

fun describe(s: Option<Shape>): string = match s {
    .Some(.Circle(r)) if r > 1.0 => "big circle",
    .Some(.Circle(_)) => "small circle",
    .Some(.Rect(w, h)) if w == h => "square",
    .Some(.Rect(_, _)) => "rect",
    .Some(.Empty) => "empty",
    .None => "nothing",
};

fun grade(score: i64): char = match score {
    s if s > 100 || s < 0 => '?',
    s if s >= 90 => 'A',
    s if s >= 75 => 'B',
    _ => 'C',
};

fun main(console: Console) {
    console.println(describe(Some(Shape.Circle(2.0))));
    console.println(describe(Some(Shape.Rect(3.0, 3.0))));
    console.println(describe(None));
    console.println("{grade(95)} {grade(80)} {grade(120)}");

    let (q, r) = (17 / 5, 17 % 5);
    console.println("{q} {r}");

    let found: Option<i64> = Some(4);
    if let .Some(n) = found {
        console.println("found {n}");
    }

    let mut stack = [1, 2, 3];
    while let .Some(top) = stack.pop() {
        console.print("{top} ");
    }
    console.println("");
}
```
```output
big circle
square
nothing
A B ?
3 2
found 4
3 2 1 
```

## Rules

- **`match value { pattern => expr, … }`** is an expression. Its arms are
  tried top to bottom, and it must cover every value (E0417 names what is
  missing).
- **Patterns:**
  - a literal integer, character, string or `bool`: `0`, `'a'`, `"yes"`,
    `true`;
  - a range of integers or characters: `'0'..='9'` includes both ends,
    `0..10` stops before `10`;
  - a constant, after `==`: `== LIMIT` matches a value equal to it;
  - a name, which binds the value: `n` (`mut n` gives the arm its own copy
    to change);
  - `_`, which matches anything and binds nothing;
  - a variant with a leading dot: `.Circle(r)`, `.Some(x)`, `.None`,
    `.Ok(v)`, `.Err(e)`; its parts are patterns too, so they nest:
    `.Some(.Circle(r))`;
  - a tuple: `(a, b)`, `(0, _)`;
  - a struct's fields, with its name: `Point { x, y }` binds both,
    `Point { x: 0, .. }` tests one and skips the rest with `..`,
    `Event { name: "ping", .. }`; a field is `name: pattern`, a bare `name`
    or `mut name`;
  - alternatives: `.Rect(_, _) | .Empty`, `"q" | "quit"`.
- **A struct pattern names every field or ends with `..`** (E0413), and
  matches only its own struct (E0518): an `Option<Point>` is taken apart
  with `.Some(Point { x, .. })`.
- **Integers, characters and strings always need `_`** (or a binding),
  even when ranges cover every value.
- **A constant's name alone is a new binding,** so the compiler refuses it
  (E0468): write `== LIMIT`. Anything else compared, such as a local, goes
  in a guard: `c if c == stop =>`.
- **Guards:** `pattern if condition =>` fits only when the condition holds.
  A guarded arm doesn't count towards covering its pattern.
- **Every variant in a pattern takes the dot**, `.Some(x)` and `.None`
  included; building a value doesn't (`Some(x)`, `Shape.Circle(2.0)`).
- **`if let pattern = value { } else { }`** runs the block when the pattern
  fits. **`while let`** repeats while it fits. A pattern there that always
  fits, such as a plain name or a tuple of names, is warning W0109: write a
  plain `let` instead.
- **`let pattern = value;`** works when the pattern always fits, such as a
  tuple or a struct's fields: `let (a, b) = pair;`,
  `let Point { x, y } = p;`, and in loops: `for Point { x, y } of points`.
- **Arms give values of one type;** an arm may `return`, `break`,
  `continue` or `panic` instead, written in a block: `.None => { return 0; }`.

```lugha
fun where_is(p: (i64, i64)): string = match p {
    (0, 0) => "origin",
    (0, _) => "on the y axis",
    (_, 0) => "on the x axis",
    (x, y) => "at {x},{y}",
};

fun command(word: string): string = match word {
    "q" | "quit" => "leave",
    "h" | "help" => "show help",
    _ => "unknown",
};

const NEWLINE: char = '\n';

struct Event { name: string, data: string }

fun handle(ev: Event): string = match ev {
    Event { name: "ping", .. } => "pong",
    Event { name: "message", data } => "says {data}",
    Event { name, .. } => "unknown {name}",
};

fun kind(c: char): string = match c {
    'a'..='z' | 'A'..='Z' => "letter",
    '0'..='9' => "digit",
    == NEWLINE | ' ' => "space",
    _ => "other",
};

fun main(console: Console) {
    console.println(where_is((0, 5)));
    console.println(where_is((2, 3)));
    console.println("{command("quit")} {command("x")}");
    console.println("{kind('e')} {kind('7')} {kind(' ')} {kind('!')}");
    let name = "message";
    let data = "hi";
    console.println(handle(Event { name, data }));
    let Event { data: text, .. } = Event { name: "ping", data: "" };
    console.println("{handle(Event { name: "ping", data: text })} [{text}]");
}
```
```output
on the y axis
at 2,3
leave unknown
letter digit space other
says hi
pong []
```

## Mistakes

- **A match that misses a case** is E0417; add the arm, or `_ => …` when
  the rest share one answer.

```lugha error E0417
enum Shape { Circle(f64), Empty }

fun area(s: Shape): f64 = match s {
    .Circle(r) => r * r,
};

fun main() {}
```

- **A variant without its dot** in a pattern is E0212: write `.Some(x)`,
  not `Some(x)`.

```lugha error E0212
fun main() {
    let o: Option<i64> = Some(1);
    let n = match o {
        Some(x) => x,
        .None => 0,
    };
}
```

- **A constant's name without `==`** would bind a new name and match
  everything, so it is E0468.

```lugha error E0468
const LIMIT: i64 = 10;

fun main() {
    let n = 3;
    let big = match n {
        LIMIT => true,
        _ => false,
    };
}
```

## Exercises

1. Write `fun fizz(n: i64): string` with one `match` on `(n % 3, n % 5)`.
2. Given `enum Cmd { Move(i64, i64), Say(string), Quit }`, write a function
   that describes a command, with a guard for a `Move` of zero steps.
3. Use `while let` to pop and print every value of an array.
