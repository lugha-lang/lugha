//! Handing arguments over to an owning instance, and bindings borrowing
//! from the matched local.

use crate::mir::test_util::{bodies, ran};
use crate::mir::{Program, print, verify};

/// `src` lowered, every body verified.
fn checked(src: &str) -> Program {
    let program = bodies(src);
    for body in program.iter() {
        assert_eq!(verify(body), Ok(()), "{}\n{}", body.name, print(&program));
    }
    program
}

/// Body `name` of `printed`, up to the next blank line.
fn body_of<'a>(printed: &'a str, name: &str) -> &'a str {
    let at = printed
        .find(&format!("fun {name}("))
        .unwrap_or_else(|| panic!("{name} in\n{printed}"));
    let rest = &printed[at..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

const BAG: &str = "struct Bag { items: i64[] }\n\
    fun insert(b: Bag, k: i64): Bag {\n\
        let mut out = b;\n\
        out.items.push(k);\n\
        out\n\
    }\n";

#[test]
fn a_caller_done_with_its_argument_hands_it_over_without_a_copy() {
    let src = format!(
        "{BAG}fun main(console: Console) {{\n\
            let mut bag = Bag {{ items: [] }};\n\
            for k in 0..1000 {{ bag = insert(bag, k); }}\n\
            console.println(bag.items.len);\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    assert!(printed.contains("call own insert.$own(move _"), "{printed}");
    let owning = body_of(&printed, "insert.$own");
    assert!(owning.contains("= move _1"), "{owning}");
    assert!(!owning.contains("retain"), "{owning}");
    assert_eq!(ran(&src), ("1000\n".into(), 0));
}

#[test]
fn a_caller_still_needing_its_argument_keeps_it_unchanged() {
    let src = format!(
        "{BAG}fun main(console: Console) {{\n\
            let mut a = Bag {{ items: [1, 2] }};\n\
            let b = insert(a, 3);\n\
            a.items[0] = 100;\n\
            console.println(\"{{a.items.debug()}} {{b.items.debug()}}\");\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    let main = body_of(&printed, "main");
    assert!(main.contains("retain _"), "{main}");
    assert_eq!(ran(&src), ("[100, 2] [1, 2, 3]\n".into(), 0));
}

#[test]
fn the_same_argument_twice_is_retained_first_and_moved_last() {
    let src = "fun push_all(xs: i64[], n: i64): i64[] {\n\
            if n == 0 { return xs; }\n\
            let mut ys = xs;\n\
            ys.push(n);\n\
            push_all(ys, n - 1)\n\
        }\n\
        fun main(console: Console) {\n\
            let xs = [1];\n\
            let pair = [push_all(xs, 2), push_all(xs, 1)];\n\
            console.println(\"{pair.debug()} {xs.debug()}\");\n\
        }\n";
    checked(src);
    assert_eq!(ran(src), ("[[1, 2, 1], [1, 1]] [1]\n".into(), 0));
}

#[test]
fn a_function_value_and_a_table_call_the_ordinary_body() {
    let src = format!(
        "{BAG}interface Grows {{ fun grown(self, k: i64): Bag; }}\n\
        impl Grows for Bag {{ fun grown(self, k: i64): Bag = insert(self, k); }}\n\
        fun main(console: Console) {{\n\
            let f = insert;\n\
            let c = Bag {{ items: [5] }};\n\
            let d = f(c, 6);\n\
            let g: Grows = c;\n\
            let e = g.grown(7);\n\
            console.println(\"{{c.items.debug()}} {{d.items.debug()}}\");\n\
        }}\n"
    );
    let program = checked(&src);
    let names: Vec<&str> = program.iter().map(|b| b.name.as_str()).collect();
    // Through the value: the ordinary body; inside `grown`, a direct call
    // of `insert` with `self`, which `grown` only borrows, so retained.
    assert!(names.contains(&"insert"), "{names:?}");
    let printed = print(&program);
    let grown = body_of(&printed, "Bag.grown@Grows");
    assert!(grown.contains("retain _1"), "{grown}");
    assert_eq!(ran(&src), ("[5] [5, 6]\n".into(), 0));
}

#[test]
fn an_arm_leaving_the_matched_local_alone_borrows_its_bindings() {
    let src = "fun main(console: Console) {\n\
            let o: Option<string> = Some(\"a\" + \"b\");\n\
            match o {\n\
                .Some(s) => console.println(s),\n\
                .None => {}\n\
            }\n\
            match o {\n\
                .Some(mut t) => { t = t + \"!\"; console.println(t); }\n\
                .None => {}\n\
            }\n\
        }\n";
    let program = checked(src);
    let main = program.iter().find(|b| b.name == "main").expect("main");
    let named = |n: &str| {
        (main.locals.iter())
            .find(|l| l.name.as_deref() == Some(n))
            .unwrap_or_else(|| panic!("{n}"))
    };
    let o = main
        .locals
        .iter()
        .position(|l| l.name.as_deref() == Some("o"));
    assert_eq!(named("s").borrows.map(|l| l.0 as usize), o);
    // `mut` makes the binding the arm's own.
    assert_eq!(named("t").borrows, None);
    assert_eq!(ran(src), ("ab\nab!\n".into(), 0));
}

#[test]
fn an_arm_mentioning_the_matched_local_holds_its_bindings() {
    let src = "fun main(console: Console) {\n\
            let mut o: Option<string> = Some(\"a\" + \"b\");\n\
            match o {\n\
                .Some(s) => { o = None; console.println(\"{s} {o.debug()}\"); }\n\
                .None => {}\n\
            }\n\
        }\n";
    let program = checked(src);
    let main = program.iter().find(|b| b.name == "main").expect("main");
    let s = (main.locals.iter())
        .find(|l| l.name.as_deref() == Some("s"))
        .expect("s");
    assert_eq!(s.borrows, None);
    assert_eq!(ran(src), ("ab None\n".into(), 0));
}

const WALK: &str = "enum List { Nil, Cons(i64, List) }\n\
    fun sum(list: List): i64 {\n\
        let mut total = 0;\n\
        let mut rest = list;\n\
        while let .Cons(head, next) = rest {\n\
            total += head;\n\
            rest = next;\n\
        }\n\
        total\n\
    }\n\
    fun build(n: i64): List {\n\
        let mut l = List.Nil;\n\
        for i in 0..n { l = List.Cons(i, l); }\n\
        l\n\
    }\n";

#[test]
fn a_list_a_caller_is_done_with_is_handed_over_whole() {
    let src = format!(
        "{WALK}fun main(console: Console) {{\n\
            let list = build(1000);\n\
            console.println(sum(list));\n\
        }}\n"
    );
    let program = checked(&src);
    let printed = print(&program);
    assert!(printed.contains("call own sum.$own(move _"), "{printed}");
    let owning = body_of(&printed, "sum.$own");
    assert!(!owning.contains("retain"), "{owning}");
    let tally = std::rc::Rc::new(std::cell::Cell::new(crate::mir::Counts::default()));
    let input = crate::mir::Input {
        tally: Some(tally.clone()),
        ..Default::default()
    };
    let mut out = Vec::new();
    assert_eq!(crate::mir::run(&program, &mut out, input), Ok(0));
    assert_eq!(out, b"499500\n");
    assert_eq!(tally.get().retains, 0, "{:?}", tally.get());
}

#[test]
fn a_list_a_caller_still_reads_is_retained_for_the_call() {
    let src = format!(
        "{WALK}fun main(console: Console) {{\n\
            let list = build(10);\n\
            console.println(sum(list));\n\
            console.println(sum(list) + 1);\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    let main = body_of(&printed, "main");
    assert!(main.contains("retain _"), "{main}");
    assert_eq!(ran(&src), ("45\n46\n".into(), 0));
}

const TOTAL: &str = "fun total(it: Iter<i64>): i64 {\n\
        let mut n = 0;\n\
        for x of it { n += x; }\n\
        n\n\
    }\n";

#[test]
fn an_iterator_a_caller_is_done_with_is_handed_to_the_loop() {
    let src = format!(
        "{TOTAL}fun main(console: Console) {{\n\
            let it = [1, 2, 3].iter();\n\
            console.println(total([4, 5].iter()) + total(it));\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    let main = body_of(&printed, "main");
    assert!(main.contains("call own total.$own(move _"), "{main}");
    // The loop steps the iterator it was handed, not a shared copy.
    let owning = body_of(&printed, "total.$own");
    assert!(owning.contains("= move _1"), "{owning}");
    assert!(!owning.contains("retain"), "{owning}");
    assert_eq!(ran(&src), ("15\n".into(), 0));
}

#[test]
fn an_iterator_a_caller_still_reads_is_shared_for_the_loop() {
    let src = format!(
        "{TOTAL}fun main(console: Console) {{\n\
            let it = [1, 2, 3].iter();\n\
            let a = total(it);\n\
            console.println(a + total(it));\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    let main = body_of(&printed, "main");
    assert!(main.contains("retain _"), "{main}");
    assert_eq!(ran(&src), ("12\n".into(), 0));
}
