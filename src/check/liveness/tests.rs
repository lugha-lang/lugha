//! Which parameters a function keeps, and which arms can borrow.

use crate::check::test_util::ok;

const BAG: &str = "struct Bag { items: i64[] }\n\
    fun insert(b: Bag, k: i64): Bag { let mut out = b; out.items.push(k); out }\n\
    fun total(b: Bag): i64 = b.items.len;\n";

#[test]
fn a_stored_parameter_is_kept_and_a_read_one_is_not() {
    let checked = ok(&format!("{BAG}fun main() {{}}"));
    // `k` is pushed, but holds nothing counted: not kept.
    assert_eq!(checked.keeps.get("insert"), Some(&vec![true, false]));
    assert_eq!(checked.keeps.get("total"), None);
    // Stored but read afterwards: not its last use, not kept.
    let checked = ok(&format!(
        "{BAG}fun twice(b: Bag): Bag {{ let mut c = b; c.items.push(total(b)); c }}\nfun main() {{}}"
    ));
    assert_eq!(checked.keeps.get("twice"), None);
    // Returned as is: kept.
    let checked = ok(&format!("{BAG}fun same(b: Bag): Bag = b;\nfun main() {{}}"));
    assert_eq!(checked.keeps.get("same"), Some(&vec![true]));
}

#[test]
fn keeping_spreads_through_parameters_handed_on() {
    let checked = ok(&format!(
        "{BAG}fun via(b: Bag): Bag = insert(b, 1);\n\
         fun even(b: Bag, n: i64): Bag = if n == 0 {{ b }} else {{ odd(b, n - 1) }};\n\
         fun odd(b: Bag, n: i64): Bag = even(insert(b, n), n - 1);\n\
         fun main() {{}}"
    ));
    assert_eq!(checked.keeps.get("via"), Some(&vec![true]));
    assert_eq!(checked.keeps.get("odd"), Some(&vec![true, false]));
}

#[test]
fn a_parameter_an_earlier_argument_holds_is_not_kept_by_a_later_one() {
    let checked = ok(&format!(
        "{BAG}fun pair(a: Bag, n: i64): i64 = total(insert(a, n));\n\
         fun held(bag: Bag): i64 = pair(bag, total(insert(bag, 1)));\n\
         fun grow(a: i64[]): i64[] {{ let mut b = a; b.push(1); b }}\n\
         fun operand(xs: i64[]): i64[] = xs + grow(xs);\n\
         fun alone(xs: i64[]): i64[] = grow(xs);\n\
         fun main() {{}}"
    ));
    assert_eq!(checked.keeps.get("pair"), Some(&vec![true, false]));
    // The first `bag` is held until `pair` runs, so the second isn't its
    // last use.
    assert_eq!(checked.keeps.get("held"), None);
    // A left operand holds it the same way.
    assert_eq!(checked.keeps.get("operand"), None);
    assert_eq!(checked.keeps.get("alone"), Some(&vec![true]));
}

#[test]
fn receivers_are_slot_zero_and_methods_are_walked() {
    let src = "struct Bag { items: i64[] }\n\
        impl Bag {\n\
            fun with(self, k: i64): Bag { let mut b = self; b.items.push(k); b }\n\
            fun grow(mut self, k: i64) { let xs = [k]; let ys = xs; self.items.push(ys[0]); }\n\
        }\n\
        fun main() { let mut bag = Bag { items: [] }; bag = bag.with(1); bag.grow(2); }";
    let checked = ok(src);
    assert_eq!(checked.keeps.get("Bag.with"), Some(&vec![true, false]));
    assert_eq!(checked.keeps.get("Bag.grow"), None);
}

#[test]
fn a_deferred_mention_counts_at_the_end_of_its_block() {
    // The `defer` runs after `let ys = xs;`, so `xs` is still read then.
    let checked = ok(
        "fun late(console: Console, xs: i64[]) { defer console.println(xs[0]); let ys = xs; }\n\
         fun inner(console: Console, xs: i64[]) { { defer console.println(xs[0]); } let ys = xs; }\n\
         fun main() {}",
    );
    assert_eq!(checked.keeps.get("late"), None);
    // Below its block, the deferred statement has already run.
    assert_eq!(checked.keeps.get("inner"), Some(&vec![false, true]));
}

#[test]
fn a_parameter_a_closure_captures_is_not_kept() {
    let checked = ok(&format!(
        "{BAG}fun captured(b: Bag): Bag {{ let f = fun(): Bag = insert(b, 2); f() }}\nfun main() {{}}"
    ));
    assert_eq!(checked.keeps.get("captured"), None);
}

#[test]
fn an_arm_borrows_only_when_it_leaves_the_matched_local_alone() {
    let src = "enum B { Full(i64[]), Empty }\n\
               fun f(b: B): i64 = match b { .Full(xs) => xs.len, .Empty => 0 };\n\
               fun g(): i64 { let mut b = B.Full([1]); match b { .Full(xs) => { b = B.Empty; xs.len } .Empty => 0 } }\n\
               fun main() {}";
    let checked = ok(src);
    let bodies: Vec<&str> = {
        let mut spans: Vec<_> = checked
            .borrowing_arms
            .iter()
            .filter(|s| s.end <= src.len())
            .collect();
        spans.sort_by_key(|s| s.start);
        spans.iter().map(|s| &src[s.start..s.end]).collect()
    };
    // `f`'s arms leave `b` alone; `g`'s first arm reassigns it.
    assert_eq!(bodies, vec!["xs.len", "0", "0"]);
}

#[test]
fn any_value_holding_counts_can_be_kept() {
    let checked = ok(&format!(
        "{BAG}enum List {{ Nil, Cons(i64, List) }}\n\
         fun walk(l: List): i64 {{ let mut rest = l; let mut n = 0; while let .Cons(_, next) = rest {{ n += 1; rest = next; }} n }}\n\
         fun via(l: List): i64 = walk(l);\n\
         fun main() {{}}"
    ));
    // A list holds no array but holds counts: kept, also through a
    // hand-on.
    assert_eq!(checked.keeps.get("walk"), Some(&vec![true]));
    assert_eq!(checked.keeps.get("via"), Some(&vec![true]));
}

#[test]
fn a_loop_over_a_parameter_on_its_last_use_keeps_it() {
    let checked = ok(
        "fun sum(it: Iter<i64>): i64 { let mut n = 0; for x of it { n += x; } n }\n\
         fun all(xs: string[]): i64 { let mut n = 0; for x of xs { n += x.len; } n }\n\
         fun twice(it: Iter<i64>): i64 { let mut n = 0; for x of it { n += x; } for x of it { n += x; } n }\n\
         fun again(xs: string[]): i64 { let mut n = 0; for x of xs { n += x.len; } n + xs.len }\n\
         fun nested(it: Iter<i64>): i64 { let mut n = 0; while n < 1 { for x of it { n += x; } } n }\n\
         fun stepped(mut it: Iter<i64>): i64 { let mut n = 0; for x of mut it { n += x; } n }\n\
         fun main() {}",
    );
    // Stored in the loop's own local, once, before the loop: a last use
    // keeps the parameter, whether an iterator or an array.
    assert_eq!(checked.keeps.get("sum"), Some(&vec![true]));
    assert_eq!(checked.keeps.get("all"), Some(&vec![true]));
    // Looped over twice: the second loop is the last use.
    assert_eq!(checked.keeps.get("twice"), Some(&vec![true]));
    // Read after the loop, inside another loop, or stepped in place: not
    // kept.
    assert_eq!(checked.keeps.get("again"), None);
    assert_eq!(checked.keeps.get("nested"), None);
    assert_eq!(checked.keeps.get("stepped"), None);
}
