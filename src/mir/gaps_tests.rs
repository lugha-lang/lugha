//! The gaps closed together: a hand-written `impl Debug` inside another
//! value, an interface's default associated function and default method
//! reached at a type, `for … of mut` stepping an iterator in place, and
//! `|` between patterns that bind names; each checked against what
//! compiled lughac prints running the same program.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const GAPS: &str = r##"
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
"##;

#[test]
fn the_closed_gaps_run_as_compiled() {
    let printed = "Box2 { items: [#1, #2], top: Some(#3), name: \"b\" }\n[Some(#4), None]\n\
                   (P { n: 7 }, P { n: 7 }) (Q { n: 2 }, Q { n: 3 })\n<5><5>\n2\n\
                   2 3 4 5 5 5\ncat! fern! rock\n";
    assert_eq!(ran(GAPS), (printed.into(), 0));
}

#[test]
fn a_mut_loop_lends_the_iterator_where_it_is_to_next() {
    let printed = print(&bodies(GAPS));
    // `c` itself, and `cs[0]` where it is: no copy stepped instead.
    assert!(
        printed.contains("call Count.next@Iter<i64>(mut _37)"),
        "{printed}"
    );
    assert!(
        printed.contains("call Count.next@Iter<i64>(mut _45[_48])"),
        "{printed}"
    );
}

#[test]
fn a_default_is_called_at_the_type_and_an_own_item_wins() {
    let printed = print(&bodies(GAPS));
    assert!(printed.contains("fun both<P>"), "{printed}");
    assert!(printed.contains("call Zero.pair<P>()"), "{printed}");
    assert!(printed.contains("call Q.pair@Zero()"), "{printed}");
}

#[test]
fn a_mut_binding_in_an_or_pattern_changes_only_the_arms_copy() {
    let src = "enum N { A(i64), B(i64) }\n\
               fun main(console: Console) {\n\
               let x = N.B(1);\n\
               match x { .A(mut n) | .B(mut n) => { n += 1; console.println(n); } }\n\
               console.println(x.debug());\n}\n";
    assert_eq!(ran(src), ("2\nB(1)\n".into(), 0));
}
