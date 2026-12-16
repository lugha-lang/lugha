## FEATURE: The experimental MIR closes its last language gaps: a hand-written `impl Debug` inside another value, an interface's default associated functions and methods reached at a type, `for … of mut` over an iterator, and `|` between patterns that bind names.

This becomes milestone 361.

## OBJECTIVE
Once derive intrinsics were lowered, the gaps the MIR still had in the language itself (not the OS) were small and separate:
- a hand-written `impl Debug` inside another value (4 cases);
- `T.pair()`, an interface's default associated function called on a type parameter (3);
- `5.twice()`, an interface's default method on a built-in type (1);
- `for … of mut` over an iterator (4);
- `|` between patterns that bind names (1).

This program has each of them:

```lugha
struct Item { n: i64 }

impl Debug for Item {
    fun debug(self): string = "#{self.n}";
}

struct Box2 { items: Item[], top: Option<Item>, name: string }

enum Named { Pet(string), Plant(string), Rock }

interface Zero {
    fun zero(): Self;
    fun pair(): (Self, Self) = (Self.zero(), Self.zero());
}

struct P { n: i64 }
impl Zero for P { fun zero(): P = P { n: 7 }; }
struct Q { n: i64 }
impl Zero for Q { fun zero(): Q = Q { n: 1 }; fun pair(): (Q, Q) = (Q { n: 2 }, Q { n: 3 }); }

fun both<T: Zero>(x: T): (T, T) = T.pair();

interface Show {
    fun label(self): string;
    fun twice(self): string = self.label() + self.label();
}

impl Show for i64 { fun label(self): string = "<{self}>"; }

struct Count { n: i64 }

impl Iter<i64> for Count {
    fun next(mut self): Option<i64> {
        if self.n >= 5 {
            return None;
        }
        self.n += 1;
        Some(self.n)
    }
}

fun name_of(x: Named): string = match x {
    .Pet(s) | .Plant(s) => s + "!",
    .Rock => "rock",
};

fun main(console: Console) {
    let b = Box2 { items: [Item { n: 1 }, Item { n: 2 }], top: Some(Item { n: 3 }), name: "b" };
    console.println(b.debug());
    console.println([Some(Item { n: 4 }), None].debug());
    console.println("{both(P { n: 0 }).debug()} {both(Q { n: 0 }).debug()}");
    console.println(5.twice());
    let mut c = Count { n: 0 };
    for v of mut c {
        if v == 2 {
            break;
        }
    }
    console.println(c.n);
    let mut cs = [Count { n: 1 }];
    let mut held: Count[] = [];
    for v of mut cs[0] {
        held = cs;
        console.print("{v} ");
    }
    console.println("{cs[0].n} {held[0].n}");
    console.println("{name_of(Named.Pet("cat"))} {name_of(Named.Plant("fern"))} {name_of(Named.Rock)}");
}
```

Compiled and interpreted, it prints this and exits with 0, with nothing left alive:

```
Box2 { items: [#1, #2], top: Some(#3), name: "b" }
[Some(#4), None]
(P { n: 7 }, P { n: 7 }) (Q { n: 2 }, Q { n: 3 })
<5><5>
2
2 3 4 5 5 5
cat! fern! rock
```

## CONTEXT
- **Spec §4, Debug:**
  - Every type has a debug form, given by the prelude's blocks.
  - A type's own `impl Debug` replaces its form wherever it appears.
- **Spec §4, Interfaces:**
  - An interface's item may have a default body, used by a type whose `impl` leaves the item out.
  - This includes associated functions (`T.pair()`).
- **Spec §6, `for … of mut`:**
  - Over an iterator, the loop steps the iterator where it is, so it keeps its place after a `break`.
  - The body can't change what holds the iterator (E0507).
- **Spec §5, patterns:** the alternatives of `|` bind the same names at the same types.
- **Codegen:** it calls each of these through Lugha functions. The MIR's built-in debug form, computed by the interpreter, can't call Lugha partway through.

## REQUIREMENTS
1. **Debug:**
   - When a value's debug form reaches a hand-written `impl Debug` at any depth, `x.debug()` and `debug(x)` call the prelude's block for `x`'s type.
   - Inside that block, each part's `debug()` comes back to the same choice, so the hand-written impl runs where it sits.
   - A `Ref` holding one stays unsupported: its form is the runtime's, which cuts cycles short.
2. **Default associated functions:**
   - `T.f(…)`, where the checker found an interface's default, calls the item of the type `T` is at this instance.
   - That is the type's own item if its `impl` has one, else the default at that type.
3. **Default methods:** `x.f()` on a built-in type, reaching an interface's default, calls the default at that type.
4. **`for v of mut it` over an iterator:** `next` gets `it`'s own place, lent as a `mut` argument, so the iterator is stepped where it is.
5. **`|` between patterns that bind names:** each alternative copies what it binds into one local per name, which the arm reads.
6. **Out of scope:**
   - `for … of mut` over a map.
   - A `Ref`'s debug form around a hand-written `Debug`.
   - Rings, actors and closures as interface values, and the OS capabilities (`Fs`, `Net`, `Entropy`, `Clock`).

## DESIGN
- **`lower_text.rs`:** `debug_item`, the item giving a type's debug form in Lugha, and `reaches_own_debug`, which walks fields, payloads and elements.
- **`lower_builtins.rs`:** `debug_print` uses `debug_item`.
- **`lower_interfaces.rs`:** `default_call` handles an associated function through `associated_call`, using `item_of` at the concrete type.
- **`lower_calls.rs`:** `method_call` leaves an interface's default to `default_call` rather than calling it unsupported.
- **`lower_iterators.rs`:** `for_of_iterator` takes `(iterated, in_place)`; in place, the iterator is `place_of(iterated)` rather than a copy. `lower_mut_loop.rs` sends iterators there.
- **`lower_match.rs`:** the `Or` arm keeps a local per bound name, assigned in each alternative.

My calls, for review:
- **The prelude's own blocks give a debug form around a hand-written `Debug`,** instead of teaching the interpreter's built-in form to call Lugha partway through. The blocks already exist, and with derive intrinsics lowered the MIR can run them. The built-in form stays for every value that doesn't reach one, so nothing else changes.
- **A `Ref` stays unsupported:** its debug form is the runtime's, which cuts a cycle short after one level. A Lugha version would need the runtime's visit marks, and only one case (`ref_cycles.la`) reaches it.
- **The bound names of `|` are copies:** an alternative's values are read from its own place, then held in the shared local for the arm. A `mut` binding (`.A(mut n) | .B(mut n)`) is the arm's own copy in any pattern, so no writes need to go back.

## TESTS
- **Unit** (`gaps_tests.rs`):
  - the OBJECTIVE program, compared with compiled output;
  - a printer pin: `next` is called on `c` and on `cs[0]` where they are, `Count.next@Iter<i64>(mut _36[_39])`;
  - a printer pin: `both<P>` calls `Zero.pair<P>()`, and `both<Q>` calls `Q.pair@Zero()`.
- **`gaps_tests.rs`:** a `mut` binding in an `|` pattern changes only the arm's copy.
- **`methods_tests.rs`:** an array of a type with a hand-written `Debug` now prints `[p]`; a `Ref` of one stays unsupported.
- **The sweep:** every case that lowers matches. The count goes up from 428.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **Results:**
  - 440 of 507 cases lower, up from 428, and all 440 match.
  - What remains: the OS capabilities (`Fs` 14, `Net` 8, `Entropy` 4, `Clock` 2), rings (3), `c_malloc` (2), four kinds of value as interface values (one case each), and `Ref`'s debug form (1).
  - 168 MIR unit tests pass.
